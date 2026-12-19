//! 由当前内容表构造独立测试服的初始存档；不借用玩家数据或发放真实购买凭证。

use dtnext_data::{Package, Record};
use dtnext_rules_core::character::{
    GAME_DATA_CLASS, GAME_DATA_TABLE, PLAYER_AP_MAP, patch_default_skin, CHARACTER_TABLE,
    CHARS_CONTAINER, CHAR_PATCH_TABLE, PATCH_INFOS_CONTAINER, load_max_favor,
};
use dtnext_rules_core::tables::{ITEMS_CONTAINER, ITEM_TABLE, UNIEQUIP_TABLE};
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::RuleError;

mod base;
mod collections;
mod modes;
mod progress;
mod standard_completion;
mod rogue;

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
        let Some(row) = package.record(UNIEQUIP_TABLE, "EquipDict", id) else {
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
        // The shared test roster is mode-neutral. Keep special modules unlocked in
        // its catalogue, but let the mode choose whether to use them.
        if unlocked
            && row.bool("IsSpecialEquip") != Some(true)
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

pub(crate) const MANAGED_ROSTER: &[&str] = &["dnExt", "versionTest", "rosterPackage"];
const LOCAL_SANDBOX: &[&str] = &["dnExt", "versionTest", "localSandbox"];

/// Only a generated roster or an explicit desktop maintenance enrollment
/// qualifies; character level, nickname and the UI catalog alone do not.
pub fn is_managed_maxed_sandbox(state: &mut PlayerState) -> bool {
    state.get(LOCAL_SANDBOX) == Some(json!(true))
        || state.get_str(MANAGED_ROSTER).is_some_and(|hash| {
            hash.len() == 64
                && hash.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        })
}

/// For an already verified, user-authorized local desktop snapshot only. Do
/// not add a roster-upgrade marker to a pre-marker legacy save.
pub fn mark_verified_local_sandbox(state: &mut PlayerState) -> Result<bool, RuleError> {
    Ok(state.set_value(LOCAL_SANDBOX, json!(true))?)
}

fn maxed_roster(package: &Package, now: i64) -> Result<Vec<(String, Value)>, RuleError> {
    let mut keys = package
        .keys(CHARACTER_TABLE, CHARS_CONTAINER)
        .ok_or_else(|| RuleError::internal("测试账号缺少干员表索引"))?;
    keys.sort();
    let mut modules = std::collections::BTreeMap::<String, Vec<String>>::new();
    let mut module_ids = package
        .keys(UNIEQUIP_TABLE, "EquipDict")
        .unwrap_or_default();
    module_ids.sort();
    for id in module_ids {
        let Some(row) = package.record(UNIEQUIP_TABLE, "EquipDict", &id) else {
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

    let mut roster = Vec::new();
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
            "charId":id,"favorPoint":favor,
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
        roster.push((id, operator));
    }
    if roster.is_empty() {
        return Err(RuleError::internal("测试账号没有可获取干员"));
    }
    Ok(roster)
}

/// 构造满配档的基础资产，再补齐当前内容包的解锁进度。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveTemplate {
    NewPlayer,
    Maxed,
}

/// Generates a fresh standard player snapshot. This is not an update operation.
pub fn save_template(
    kind: SaveTemplate, package: Option<&Package>, now: i64,
) -> Result<PlayerState, RuleError> {
    match kind {
        SaveTemplate::NewPlayer => {
            let mut state = PlayerState::default_minimal();
            crate::gacha::initialize_fresh_gacha_pity(&mut state)?;
            crate::onboarding::mark_new(&mut state)?;
            Ok(state)
        }
        SaveTemplate::Maxed => maxed_seed(package
            .ok_or_else(|| RuleError::bad_request("Maxed template requires a content package"))?, now),
    }
}

pub fn version_test_save(package: &Package, now: i64) -> Result<PlayerState, RuleError> {
    save_template(SaveTemplate::Maxed, Some(package), now)
}

fn maxed_seed(package: &Package, now: i64) -> Result<PlayerState, RuleError> {
    let mut chars = Map::new();
    let mut dex = Map::new();
    for (id, mut operator) in maxed_roster(package, now)? {
        let instance = chars.len() + 1;
        operator["instId"] = json!(instance);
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
        .keys(ITEM_TABLE, ITEMS_CONTAINER)
        .ok_or_else(|| RuleError::internal("测试账号缺少道具表索引"))?;
    for id in keys {
        if matches!(
            dtnext_rules_core::item::item_type_name(package, &id).as_deref(),
            Some("MATERIAL" | "CARD_EXP" | "SO_CHAR_EXP")
        ) {
            inventory.insert(id, json!(MATERIAL_STOCK));
        }
    }
    let (doctor_level, max_ap) = package
        .root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)
        .and_then(|record| record.list(PLAYER_AP_MAP))
        .and_then(|map| Some((map.len(), map.i64(map.len().checked_sub(1)?)?)))
        .filter(|(_, ap)| *ap > 0)
        .ok_or_else(|| RuleError::internal("Content does not define the maximum level and AP"))?;
    let mut seed = PlayerState::default_minimal();
    let mut save: Value = dtnext_json::from_slice(&seed.to_bytes())
        .map_err(|err| RuleError::internal(err.to_string()))?;
    save["status"].as_object_mut().expect("minimal seed status").extend(
        json!({"nickName":"版本测试博士","level":doctor_level,"exp":0,"maxAp":max_ap,"ap":max_ap,
            "registerTs":now,"lastRefreshTs":now,"lastApAddTime":now,"currentTs":now,
            "secretary":secretary,"secretarySkinId":format!("{secretary}#1"),
            "gold":100_000_000,"diamondShard":1_000_000,"androidDiamond":10_000,"iosDiamond":10_000,
            "gachaTicket":1000,"tenGachaTicket":1000,"recruitLicense":9999,"instantFinishTicket":9999,
            "hggShard":9999,"lggShard":9999,"classicShard":9999,"socialPoint":9999})
        .as_object().expect("generated status").clone()
    );
    save["troop"]["curCharInstId"] = json!(chars.len() + 1);
    save["troop"]["chars"] = Value::Object(chars);
    for (id, name) in [("0", "编队 1"), ("1", "编队 2"), ("2", "编队 3"), ("3", "编队 4")] {
        if let Some(squad) = save["troop"]["squads"].get_mut(id).filter(|row| row.is_object()) {
            squad["name"] = json!(name);
        }
    }
    save["dexNav"]["character"] = Value::Object(dex);
    save["inventory"] = Value::Object(inventory);
    let mut state = PlayerState::from_save_json(
        &serde_json::to_vec(&save).map_err(|err| RuleError::internal(err.to_string()))?,
    )?;
    progress::seed_stage_access(&mut state, package, now)?;
    base::seed(&mut state, package, now)?;
    modes::seed_standard_access(&mut state, package, now)?;
    collections::seed_standard_entitlements(&mut state, package, now)?;
    standard_completion::seed(&mut state, package, now)?;
    Ok(state)
}

fn add_modules(existing: &mut Value, full: &Value) {
    let Some(modules) = full["equip"].as_object().filter(|map| !map.is_empty()) else {
        return;
    };
    if existing["equip"].is_null() {
        existing["equip"] = json!({});
    }
    if let Some(equip) = existing["equip"].as_object_mut() {
        for (id, module) in modules {
            equip.entry(id).or_insert_with(|| module.clone());
        }
    }
}

fn add_profiles(existing: &mut Value, id: &str, full: &Value) -> Result<(), RuleError> {
    add_modules(existing, full);
    let Some(templates) = full["tmpl"].as_object() else {
        return Ok(());
    };
    // 旧版只有本体时，首次升变应继承玩家选定的外观、技能、专精和模组。
    if existing["tmpl"].is_null() {
        existing["tmpl"] = json!({});
    }
    let base = existing["tmpl"].get(id).is_none().then(|| json!({
        "skinId":existing["skin"],"skills":existing["skills"],
        "defaultSkillIndex":existing["defaultSkillIndex"],
        "equip":existing["equip"],"currentEquip":existing["currentEquip"]
    }));
    if existing["currentTmpl"].is_null() {
        existing["currentTmpl"] = json!(id);
    }
    let profiles = existing["tmpl"].as_object_mut()
        .ok_or_else(|| RuleError::internal("满配档职业模板记录损坏"))?;
    if let Some(base) = base {
        profiles.insert(id.to_owned(), base);
    }
    for (key, profile) in templates {
        if let Some(old) = profiles.get_mut(key) {
            if !old.is_object() {
                return Err(RuleError::internal("满配档职业模板节点损坏"));
            }
            add_modules(old, profile);
        } else {
            profiles.insert(key.clone(), profile.clone());
        }
    }
    Ok(())
}

fn update_roster(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    let Some(Value::Object(mut chars)) = state.get(&["troop", "chars"]) else {
        return Err(RuleError::internal("满配档干员列表损坏"));
    };
    let mut owned = std::collections::BTreeMap::new();
    let mut next = state.get_i64(&["troop", "curCharInstId"]).unwrap_or(1).max(1);
    let overflow = || RuleError::internal("满配档干员实例编号超限");
    for (key, character) in &chars {
        let inst = key.parse::<i64>().ok().filter(|inst| *inst > 0)
            .ok_or_else(|| RuleError::internal("满配档干员实例编号无效"))?;
        next = next.max(inst.checked_add(1).ok_or_else(overflow)?);
        if let Some(id) = character["charId"].as_str() {
            owned.insert(id.to_owned(), key.clone());
        }
    }
    for (id, mut full) in maxed_roster(package, now)? {
        if let Some(key) = owned.get(&id) {
            add_profiles(&mut chars[key], &id, &full)?;
            continue;
        }
        let inst = next;
        next = next.checked_add(1).ok_or_else(overflow)?;
        full["instId"] = json!(inst);
        chars.insert(inst.to_string(), full);
        state.set_i64(&["dexNav", "character", &id, "charInstId"], inst)?;
        state.set_if_missing(&["dexNav", "character", &id, "count"], || json!(1))?;
    }
    state.set_i64(&["troop", "curCharInstId"], next)?;
    state.set_value(&["troop", "chars"], Value::Object(chars))?;
    Ok(())
}

/// 只在满配测试档启动时调用。调用方准备候选态并提交变更。
pub fn complete_version_test_save(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    // 普通导入会剥离 dnExt；未标记的存档只沿用原有解锁规则，不托管干员。
    if state.get_str(MANAGED_ROSTER)
        .is_some_and(|hash| !hash.is_empty() && hash != package.content_hash)
    {
        update_roster(state, package, now)?;
        state.set_value(MANAGED_ROSTER, json!(package.content_hash))?;
    }
    progress::complete_stages(state, package, now)?;
    modes::complete_modes(state, package, now)?;
    rogue::complete_roguelike(state, package, now)?;
    collections::complete_collections(state, package, now)?;
    progress::complete_stories(state, package, now)?;
    crate::construction::repair_empty_training_room(state)?;
    Ok(())
}

#[cfg(test)]
mod ordinary_default_equip_tests {
    use super::*;

    #[test]
    #[ignore = "requires DTNEXT_REGRESSION_PACKAGE with real CN 2.7.91 or 2.8.01 data"]
    fn maxed_test_roster_keeps_special_records_without_equipping_them() -> Result<(), RuleError> {
        use dtnext_rules_core::character::SKIN_TABLE;

        let path = std::env::var_os("DTNEXT_REGRESSION_PACKAGE")
            .expect("set DTNEXT_REGRESSION_PACKAGE to the known official resource package");
        let package = Package::open_tables(
            path,
            &[CHARACTER_TABLE, CHAR_PATCH_TABLE, UNIEQUIP_TABLE, SKIN_TABLE, "favor_table"],
        )?;
        let roster = maxed_roster(&package, 0)?;
        let operator = |id: &str| &roster.iter().find(|(key, _)| key == id)
            .expect("fixture must contain the operator").1;
        for (id, special) in [
            ("char_4195_radian", "uniequip_002_radian"),
            ("char_4230_mcnist", "uniequip_002_mcnist"),
        ] {
            let profile = operator(id);
            let row = package.record(UNIEQUIP_TABLE, "EquipDict", special).unwrap();
            assert_eq!(row.bool("IsSpecialEquip"), Some(true));
            assert_eq!(profile["equip"][special]["locked"], 0);
            assert_ne!(profile["currentEquip"].as_str(), Some(special));
        }
        let normal = operator("char_010_chen")["currentEquip"].as_str().expect("ordinary default");
        let row = package.record(UNIEQUIP_TABLE, "EquipDict", normal).unwrap();
        assert_eq!(package.enum_name("enum__Torappu_UniEquipType", row.i64("Type").unwrap()), Some("ADVANCED"));
        assert_ne!(row.bool("IsSpecialEquip"), Some(true));
        Ok(())
    }

    #[test]
    fn version_update_retains_equipped_module_of_an_existing_test_operator() -> Result<(), RuleError> {
        let id = "synthetic_base";
        let mut existing = json!({"currentEquip":"previous",
            "equip":{"previous":{"locked":0,"level":3}}});
        let full = json!({"currentEquip":null,"equip":{"new_special":{"locked":0,"level":3}},
            "tmpl":{"synthetic_base":{"currentEquip":null},"synthetic_next":{"currentEquip":null}}});
        add_profiles(&mut existing, id, &full)?;
        assert_eq!(existing["currentEquip"], "previous");
        assert_eq!(existing["tmpl"][id]["currentEquip"], "previous");
        assert_eq!(existing["equip"]["new_special"]["locked"], 0);
        Ok(())
    }
}
