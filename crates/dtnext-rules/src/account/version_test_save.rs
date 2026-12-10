//! 由当前内容表构造独立测试服的初始存档；不借用玩家数据或发放真实购买凭证。

use std::collections::BTreeSet;

use dtnext_data::{Package, Record};
use dtnext_state::{DungeonStageEntry, DungeonStageField, PlayerState};
use serde_json::{json, Map, Value};

use crate::battle::{
    GAME_DATA_CLASS, GAME_DATA_TABLE, PLAYER_AP_MAP, STAGES_CONTAINER,
    STAGE_TABLE,
};
use crate::char_ops::{
    patch_default_skin, CHARACTER_TABLE, CHARS_CONTAINER, CHAR_PATCH_TABLE, PATCH_INFOS_CONTAINER,
};
use crate::{load_max_favor, RuleError};

const MATERIAL_STOCK: i64 = 9_999;

fn highest_phase(def: &Record<'_>) -> Option<(i64, i64)> {
    let phases = def.list("Phases")?;
    (0..phases.len()).rev().find_map(|index| {
        let max = phases.table(index)?.i64("MaxLevel")?;
        (max > 0).then_some((index as i64, max))
    })
}

fn grade_need(entry: &Record<'_>, field: &str) -> (i64, i64) {
    let cond = entry.table(field);
    (
        cond.as_ref().and_then(|row| row.i64("Phase")).unwrap_or(0),
        cond.and_then(|row| row.i64("Level")).unwrap_or(1),
    )
}

fn profile(
    package: &Package,
    def: &Record<'_>,
    grade: (i64, i64),
    skin: &str,
    module_ids: &[String],
) -> Value {
    let mut skills = Vec::new();
    if let Some(list) = def.list("Skills") {
        for index in 0..list.len() {
            let Some(skill) = list.table(index) else {
                continue;
            };
            let Some(id) = skill.str("SkillId").filter(|id| !id.is_empty()) else {
                continue;
            };
            let field = if skill.table("InitialUnlockCond").is_some() {
                "InitialUnlockCond"
            } else {
                "UnlockCond"
            };
            let unlocked = grade >= grade_need(&skill, field);
            let mut mastery = 0;
            if unlocked {
                if let Some(levels) = skill.list("SpecializeLevelUpData") {
                    for i in 0..levels.len() {
                        if !levels
                            .table(i)
                            .is_some_and(|entry| grade >= grade_need(&entry, "UnlockCond"))
                        {
                            break;
                        }
                        mastery += 1;
                    }
                }
            }
            skills.push(json!({"skillId":id,"unlock":i64::from(unlocked),"state":0,
                "specializeLevel":mastery,"completeUpgradeTime":-1}));
        }
    }
    let default = skills
        .iter()
        .position(|skill| skill["unlock"] == 1)
        .map_or(-1, |index| index as i64);

    let mut equip = Map::new();
    let mut current_equip = None;
    for id in module_ids {
        let Some(row) = package.record("uniequip_table", "EquipDict", id) else {
            continue;
        };
        let visible = grade.0 >= row.i64("ShowEvolvePhase").unwrap_or(2);
        let unlocked = visible
            && grade
                >= (
                    row.i64("UnlockEvolvePhase").unwrap_or(0),
                    row.i64("UnlockLevel").unwrap_or(0),
                );
        let level = if unlocked {
            row.list("ItemCost")
                .and_then(|list| {
                    (0..list.len())
                        .filter_map(|i| list.table(i)?.i64("Key"))
                        .max()
                })
                .unwrap_or(1)
                .max(1)
        } else {
            1
        };
        if unlocked
            && (current_equip.is_none()
                || level > 1
                    && equip
                        .get(current_equip.unwrap_or(id))
                        .and_then(|entry: &Value| entry["level"].as_i64())
                        == Some(1))
        {
            current_equip = Some(id);
        }
        equip.insert(
            id.clone(),
            json!({"hide":i64::from(!visible),"locked":i64::from(!unlocked),"level":level}),
        );
    }
    json!({"skinId":skin,"defaultSkillIndex":default,"skills":skills,"equip":equip,"currentEquip":current_equip})
}

fn starter_progress(package: &Package) -> Result<(Map<String, Value>, String), RuleError> {
    let keys = package
        .keys(STAGE_TABLE, STAGES_CONTAINER)
        .ok_or_else(|| RuleError::internal("测试账号缺少关卡表索引"))?;
    let mut passed = BTreeSet::new();
    let mut progress = None;
    for id in keys {
        let starter = id.starts_with("main_00-")
            || id
                .strip_prefix("main_01-")
                .and_then(|part| part.parse::<u32>().ok())
                .is_some_and(|number| number <= 10);
        if starter {
            if id == "main_01-10" {
                progress = Some(id.clone());
            }
            passed.insert(id);
        }
    }
    // 只预置模式入口和升变门槛，不伪造任何回放或把活动关卡判为通关。
    for id in package
        .keys(CHAR_PATCH_TABLE, "UnlockConds")
        .unwrap_or_default()
    {
        let Some(conditions) = package
            .record(CHAR_PATCH_TABLE, "UnlockConds", &id)
            .and_then(|record| record.list("Conds"))
        else {
            continue;
        };
        for index in 0..conditions.len() {
            let Some(cond) = conditions.table(index) else {
                continue;
            };
            let Some(stage) = cond.str("StageId") else {
                continue;
            };
            if package
                .record(STAGE_TABLE, STAGES_CONTAINER, stage)
                .is_some()
            {
                passed.insert(stage.to_owned());
            }
        }
    }
    let progress = progress.ok_or_else(|| RuleError::internal("测试账号内容包缺少主线 1-10"))?;
    let stages = passed
        .into_iter()
        .map(|id| {
            let mut entry = DungeonStageEntry::new(&id);
            entry.set(DungeonStageField::State, 3);
            entry.set(DungeonStageField::CompleteTimes, 1);
            entry.set(DungeonStageField::StartTimes, 1);
            entry.set(DungeonStageField::NoCostCount, 0);
            let wire = entry.into_wire();
            (id, wire)
        })
        .collect();
    Ok((stages, progress))
}

/// 只在测试服启动时调用一次。返回导入专用的玩家对象，存档由所属分片负责创建。
pub fn version_test_save(package: &Package, now: i64) -> Result<Value, RuleError> {
    let mut keys = package
        .keys(CHARACTER_TABLE, CHARS_CONTAINER)
        .ok_or_else(|| RuleError::internal("测试账号缺少干员表索引"))?;
    keys.sort();
    let mut modules = std::collections::BTreeMap::<String, Vec<String>>::new();
    let mut module_ids = package
        .keys("uniequip_table", "EquipDict")
        .unwrap_or_default();
    module_ids.sort();
    for id in module_ids {
        let Some(row) = package.record("uniequip_table", "EquipDict", &id) else {
            continue;
        };
        let Some(base) = row.str("CharId").filter(|base| !base.is_empty()) else {
            continue;
        };
        let template = row
            .str("TmplId")
            .filter(|id| !id.is_empty())
            .unwrap_or(base);
        modules.entry(template.to_owned()).or_default().push(id);
    }

    let mut chars = Map::new();
    let mut dex = Map::new();
    let favor = load_max_favor(package);
    for id in keys.into_iter().filter(|id| id.starts_with("char_")) {
        let Some(def) = package.record(CHARACTER_TABLE, CHARS_CONTAINER, &id) else {
            continue;
        };
        if def.bool("IsNotObtainable") == Some(true) {
            continue;
        }
        let Some(grade) = highest_phase(&def) else {
            continue;
        };
        let mut skill_level = 1;
        if let Some(levels) = def.list("AllSkillLvlup") {
            for index in 0..levels.len() {
                if !levels
                    .table(index)
                    .is_some_and(|entry| grade >= grade_need(&entry, "UnlockCond"))
                {
                    break;
                }
                skill_level += 1;
            }
        }
        let instance = chars.len() + 1;
        let skin = format!("{id}#1");
        let mut base = profile(
            package,
            &def,
            grade,
            &skin,
            modules.get(&id).map(Vec::as_slice).unwrap_or_default(),
        );
        let mut templates = Map::new();
        if let Some(list) = package
            .record(CHAR_PATCH_TABLE, PATCH_INFOS_CONTAINER, &id)
            .and_then(|patch| patch.list("TmplIds"))
        {
            for template in (0..list.len())
                .filter_map(|index| list.str(index))
                .filter(|key| *key != id)
            {
                let def = package
                    .record(CHAR_PATCH_TABLE, "PatchChars", template)
                    .ok_or_else(|| RuleError::internal(format!("缺少升变模板 {template}")))?;
                let skin = patch_default_skin(package, &id, template)
                    .ok_or_else(|| RuleError::internal(format!("缺少升变默认立绘 {template}")))?;
                templates.insert(
                    template.to_owned(),
                    profile(
                        package,
                        &def,
                        grade,
                        &skin,
                        modules.get(template).map(Vec::as_slice).unwrap_or_default(),
                    ),
                );
            }
        }
        if !templates.is_empty() {
            templates.insert(id.clone(), base.clone());
        }

        let mut operator = json!({
            "instId":instance,"charId":id,"favorPoint":favor,
            "potentialRank":def.i64("MaxPotentialLevel").unwrap_or(5).clamp(0,5),
            "mainSkillLvl":skill_level,"level":grade.1,"exp":0,"evolvePhase":grade.0,
            "gainTime":now,"skin":skin,"voiceLan":"CN_MANDARIN",
            "defaultSkillIndex":base["defaultSkillIndex"].take(),"skills":base["skills"].take(),
            "equip":base["equip"].take(),"currentEquip":base["currentEquip"].take()
        });
        if !templates.is_empty() {
            operator["currentTmpl"] = json!(id);
            operator["tmpl"] = Value::Object(templates);
        }
        dex.insert(id, json!({"charInstId":instance,"count":1}));
        chars.insert(instance.to_string(), operator);
    }
    let secretary = if dex.contains_key("char_002_amiya") {
        "char_002_amiya"
    } else {
        dex.keys()
            .next()
            .ok_or_else(|| RuleError::internal("测试账号没有可获取干员"))?
    };
    let mut inventory = Map::new();
    let keys = package
        .keys("item_table", "Items")
        .ok_or_else(|| RuleError::internal("测试账号缺少道具表索引"))?;
    for id in keys {
        if matches!(
            crate::item::item_type_name(package, &id).as_deref(),
            Some("MATERIAL" | "CARD_EXP" | "SO_CHAR_EXP")
        ) {
            inventory.insert(id, json!(MATERIAL_STOCK));
        }
    }
    let (stages, progress) = starter_progress(package)?;
    let (doctor_level, max_ap) = package
        .root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)
        .and_then(|record| record.list(PLAYER_AP_MAP))
        .and_then(|map| Some((map.len(), map.i64(map.len().checked_sub(1)?)?)))
        .filter(|(_, ap)| *ap > 0)
        .unwrap_or((120, 135));
    let mut seed = PlayerState::default_minimal();
    let mut save: Value = dtnext_json::from_slice(&seed.to_bytes())
        .map_err(|err| RuleError::internal(err.to_string()))?;
    save["status"].as_object_mut().expect("minimal seed status").extend(
        json!({"nickName":"版本测试博士","level":doctor_level,"exp":0,"maxAp":max_ap,"ap":max_ap,
            "registerTs":now,"lastRefreshTs":now,"lastApAddTime":now,"currentTs":now,
            "mainStageProgress":progress,"secretary":secretary,"secretarySkinId":format!("{secretary}#1"),
            "gold":100_000_000,"diamondShard":1_000_000,"androidDiamond":10_000,"iosDiamond":10_000,
            "gachaTicket":1000,"tenGachaTicket":1000,"recruitLicense":9999,"instantFinishTicket":9999,
            "hggShard":9999,"lggShard":9999,"classicShard":9999,"socialPoint":9999})
        .as_object().expect("generated status").clone()
    );
    save["troop"]["curCharInstId"] = json!(chars.len() + 1);
    save["troop"]["chars"] = Value::Object(chars);
    save["dexNav"]["character"] = Value::Object(dex);
    save["inventory"] = Value::Object(inventory);
    save["dungeon"]["stages"] = Value::Object(stages);
    Ok(save)
}
