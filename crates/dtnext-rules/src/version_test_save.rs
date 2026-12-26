//! 由当前内容表构造独立测试服的初始存档；不借用玩家数据或发放真实购买凭证。

use dtnext_rules_core::character::{
    CHAR_PATCH_TABLE, CHARACTER_TABLE, CHARS_CONTAINER, PATCH_INFOS_CONTAINER, load_max_favor,
    max_potential_rank, patch_default_skin, skill_unlock_requirement,
};
use dtnext_rules_core::equipment::{self, EquipInfo};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::tables::{ITEM_TABLE, ITEMS_CONTAINER, UNIEQUIP_TABLE};

mod activity_completion;
mod advanced_completion;
mod base;
mod base_comfort_completion;
mod base_entitlements;
pub(crate) mod collections;
pub(crate) mod feature_guides;
mod medal_seed;
mod modes;
mod progress;
mod rlv2_completion;
mod sandbox_completion;
mod shop_operator_completion;
mod special_operator_completion;
mod standard_completion;
mod story_completion;

const MATERIAL_STOCK: i64 = 9_999;

fn highest_phase(def: &Record<'_>) -> Option<(i64, i64)> {
    let phases = def.list("Phases")?;
    (0..phases.len()).rev().find_map(|index| {
        let max = phases.table(index)?.i64("MaxLevel")?;
        (max > 0).then_some((index as i64, max))
    })
}

fn upgrade_requirement(entry: Record<'_>) -> Option<(i64, i64)> {
    let cond = entry.table("UnlockCond")?;
    Some((cond.enum_value("Phase")?, cond.i64("Level")?))
}

fn profile(
    def: &Record<'_>,
    grade: (i64, i64),
    skin: &str,
    modules: &[(EquipInfo<'_>, Record<'_>)],
) -> RuleResult<Value> {
    let mut skills = Vec::new();
    if let Some(list) = def.list("Skills") {
        for skill in list.records() {
            let id = some_or!(skill.nonempty_str("SkillId"), continue);
            let unlocked = grade >= skill_unlock_requirement(&skill)
                .or_internal("测试账号技能缺少初始解锁条件")?;
            let mut mastery = 0;
            if unlocked {
                if let Some(levels) = skill.list("SpecializeLevelUpData") {
                    for i in 0..levels.len() {
                        if !levels
                            .table(i)
                            .and_then(upgrade_requirement)
                            .is_some_and(|need| grade >= need)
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
    for (info, row) in modules {
        let id = &info.id;
        let visible = grade.0 >= info.show_phase;
        let unlocked = visible && grade >= (info.unlock_phase, info.unlock_level);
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
    Ok(json!({"skinId":skin,"defaultSkillIndex":default,"skills":skills,"equip":equip,"currentEquip":current_equip}))
}

fn maxed_roster(package: &Package, now: i64) -> RuleResult<Vec<(String, Value)>> {
    let mut keys = package
        .keys(CHARACTER_TABLE, CHARS_CONTAINER)
        .or_internal("测试账号缺少干员表索引")?;
    keys.sort();
    let mut modules = std::collections::BTreeMap::new();
    let mut module_ids = package
        .keys(UNIEQUIP_TABLE, "EquipDict")
        .unwrap_or_default();
    module_ids.sort();
    for id in module_ids {
        let (info, row) = equipment::lookup(package, &id)
            .ok_or_else(|| RuleError::internal(format!("测试账号模组定义不完整 {id}")))?;
        modules.entry(info.template_id).or_insert_with(Vec::new).push((info, row));
    }

    let mut roster = Vec::new();
    let favor = load_max_favor(package).or_internal("满配模板缺少内容包信赖上限")?;
    for id in keys.into_iter().filter(|id| id.starts_with("char_")) {
        let def = some_or!(
            package.record(CHARACTER_TABLE, CHARS_CONTAINER, &id),
            continue
        );
        if def.bool("IsNotObtainable") == Some(true) {
            continue;
        }
        let grade = some_or!(highest_phase(&def), continue);
        let mut skill_level = 1;
        if let Some(levels) = def.list("AllSkillLvlup") {
            for index in 0..levels.len() {
                if !levels
                    .table(index)
                    .and_then(upgrade_requirement)
                    .is_some_and(|need| grade >= need)
                {
                    break;
                }
                skill_level += 1;
            }
        }

        let skin = format!("{id}#1");
        let mut base = profile(
            &def,
            grade,
            &skin,
            modules.get(id.as_str()).map(Vec::as_slice).unwrap_or_default(),
        )?;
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
                        &def,
                        grade,
                        &skin,
                        modules.get(template).map(Vec::as_slice).unwrap_or_default(),
                    )?,
                );
            }
        }
        if !templates.is_empty() {
            templates.insert(id.clone(), base.clone());
        }

        let potential = max_potential_rank(&def)
            .ok_or_else(|| RuleError::internal(format!("测试账号缺少有效潜能配置：{id}")))?;
        let mut operator = json!({
            "charId":id,"favorPoint":favor,
            "potentialRank":potential,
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
    RuleError::internal_if(roster.is_empty(), "测试账号没有可获取干员")?;
    Ok(roster)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveTemplate {
    NewPlayer,
    Maxed,
}

pub fn save_template(
    kind: SaveTemplate,
    package: Option<&Package>,
    now: i64,
) -> RuleResult<PlayerState> {
    save_template_with_shop(kind, package, None, now)
}

pub fn save_template_with_shop(
    kind: SaveTemplate,
    package: Option<&Package>,
    shop: Option<&crate::ShopTables>,
    now: i64,
) -> RuleResult<PlayerState> {
    save_template_with_shop_tables(kind, package, shop, None, now)
}

pub fn save_template_with_shop_tables(
    kind: SaveTemplate,
    package: Option<&Package>,
    shop: Option<&crate::ShopTables>,
    event_shop: Option<&crate::TemplateShopTables>,
    now: i64,
) -> RuleResult<PlayerState> {
    let mut state = match kind {
        SaveTemplate::NewPlayer => {
            let mut state = PlayerState::default_minimal();
            crate::gacha::initialize_fresh_gacha_pity(&mut state)?;
            crate::onboarding::mark_new(&mut state)?;
            state
        }
        SaveTemplate::Maxed => maxed_seed(
            package.or_bad_request("Maxed template requires a content package")?,
            shop,
            event_shop,
            now,
        )?,
    };
    crate::story_review::ensure_initialized(&mut state)?;
    Ok(state)
}

fn maxed_seed(
    package: &Package,
    shop: Option<&crate::ShopTables>,
    event_shop: Option<&crate::TemplateShopTables>,
    now: i64,
) -> RuleResult<PlayerState> {
    let base_ready_at = base_entitlements::scenario_start(now);
    let registered_at = standard_completion::registration_start(base_ready_at);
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
        dex.keys().next().or_internal("测试账号没有可获取干员")?
    };
    let mut inventory = Map::new();
    let keys = package
        .keys(ITEM_TABLE, ITEMS_CONTAINER)
        .or_internal("测试账号缺少道具表索引")?;
    for id in keys {
        if matches!(
            dtnext_rules_core::item::item_type_name(package, &id).as_deref(),
            Some("MATERIAL" | "CARD_EXP" | "SO_CHAR_EXP")
        ) {
            inventory.insert(id, json!(MATERIAL_STOCK));
        }
    }
    if let Some(shop) = shop.filter(|_| inventory.contains_key("4006")) {
        let red_currency =
            shop_operator_completion::starting_red_currency(shop, now, MATERIAL_STOCK);
        inventory.insert("4006".to_owned(), json!(red_currency));
    }
    let levels = dtnext_rules_core::gamedata::player_levels(package);
    let authored = levels
        .as_ref()
        .as_ref()
        .or_internal("Content does not define the maximum level and AP")?;
    let doctor_level = authored.max();
    let max_ap = authored
        .ap(doctor_level)
        .or_internal("Content does not define the maximum level and AP")?;
    let mut seed = PlayerState::default_minimal();
    let mut save: Value = dtnext_json::from_slice(&seed.to_bytes())
        .map_err(|err| RuleError::internal(err.to_string()))?;
    save["status"].as_object_mut().expect("minimal seed status").extend(
        json!({"nickName":"版本测试博士","level":doctor_level,"exp":0,"maxAp":max_ap,"ap":max_ap,
            "registerTs":registered_at,"lastRefreshTs":0,"lastApAddTime":now,"currentTs":now,
            "secretary":secretary,"secretarySkinId":format!("{secretary}#1"),
            "gold":100_000_000,"diamondShard":1_000_000,"androidDiamond":10_000,"iosDiamond":10_000,
            "gachaTicket":1000,"tenGachaTicket":1000,"recruitLicense":9999,"instantFinishTicket":9999,
            "hggShard":9999,"lggShard":9999,"classicShard":9999,"socialPoint":9999})
        .as_object().expect("generated status").clone()
    );
    save["troop"]["curCharInstId"] = json!(chars.len() + 1);
    save["troop"]["chars"] = Value::Object(chars);
    for (id, name) in [
        ("0", "编队 1"),
        ("1", "编队 2"),
        ("2", "编队 3"),
        ("3", "编队 4"),
    ] {
        if let Some(squad) = save["troop"]["squads"]
            .get_mut(id)
            .filter(|row| row.is_object())
        {
            squad["name"] = json!(name);
        }
    }
    save["dexNav"]["character"] = Value::Object(dex);
    save["inventory"] = Value::Object(inventory);
    let mut state = PlayerState::from_save_json(
        &serde_json::to_vec(&save).map_err(|err| RuleError::internal(err.to_string()))?,
    )?;
    progress::seed_stage_access(&mut state, package, now)?;
    crate::training_ground::seed_template_completion(&mut state, package, now)?;
    base::seed(&mut state, package, base_ready_at)?;
    modes::seed_standard_access(&mut state, package, now)?;
    advanced_completion::seed(&mut state, package, now)?;
    rlv2_completion::seed(&mut state, package, now)?;
    sandbox_completion::seed(&mut state, package, now)?;
    collections::seed_standard_entitlements(&mut state, package, now)?;
    base_comfort_completion::seed(&mut state, package, base_ready_at)?;
    story_completion::seed(&mut state, package, now)?;
    standard_completion::seed(&mut state, package, shop, now)?;
    activity_completion::seed(&mut state, package, now)?;
    if let Some(shops) = event_shop {
        shops.seed_authored_event_exchanges(&mut state, package, now)?;
    }
    special_operator_completion::seed(&mut state, package, now)?;
    medal_seed::seed(&mut state, package, now)?;
    crate::mail::seed_template_archive(&mut state, package, registered_at, now)?;
    Ok(state)
}
