//! 特勤精通在开局冻结；战斗型由客户端原生 master 解析，系统型由服务端兑现。

use super::*;
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};

const PATH: &[&str] = &["rlv2", "run", "specialMastery"];
const RADIAN: &str = "char_4195_radian";
const MCNIST: &str = "char_4230_mcnist";
const EMERGENCY_MASTERY: &str = "master_mcnist_6";

fn operator(theme: &str) -> Option<&'static str> {
    match theme {
        "rogue_5" => Some(RADIAN),
        "rogue_6" => Some(MCNIST),
        _ => None,
    }
}

pub(super) fn snapshot(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
) -> Result<(), RuleError> {
    let Some(id) = operator(theme) else {
        return Ok(());
    };
    let levels = dtnext_rules_core::special_operator::mastery_levels(state, pkg, id);
    let character = dtnext_rules_core::special_operator::owned_instance(state, id)
        .and_then(|inst| state.get(&["troop", "chars", &inst]));
    crate::ext::ext_set(
        state,
        PATH,
        json!({"theme":theme,"levels":levels,"character":character}),
    )?;
    Ok(())
}

fn frozen(state: &mut PlayerState, theme: &str) -> Value {
    crate::ext::ext_get(state, PATH)
        .filter(|snapshot| snapshot["theme"].as_str() == Some(theme))
        .unwrap_or(Value::Null)
}

pub(super) fn owned_at_start(state: &mut PlayerState, theme: &str) -> bool {
    frozen(state, theme)["character"].is_object()
}

pub(super) fn project_char(
    state: &mut PlayerState,
    theme: &str,
    char_id: &str,
    candidate: &mut Value,
) {
    if !matches!(char_id, RADIAN | MCNIST) {
        return;
    }
    let levels = if operator(theme) == Some(char_id) {
        frozen(state, theme)["levels"].clone()
    } else {
        Value::Null
    };
    if let Some(fields) = candidate.as_object_mut() {
        if levels.as_object().is_some_and(|levels| !levels.is_empty()) {
            fields.insert("master".into(), levels);
        } else {
            fields.remove("master");
        }
    }
}

pub(super) fn account_band(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    band: &str,
) -> Option<&'static str> {
    let (master, upgraded) = match (theme, band) {
        ("rogue_5", "rogue_5_band_3") => ("master_radian_2", "rogue_5_band_4"),
        ("rogue_6", "rogue_6_band_3") => ("master_mcnist_5", "rogue_6_band_22"),
        _ => return None,
    };
    (dtnext_rules_core::special_operator::mastery_levels(state, pkg, operator(theme)?)
        .get(master)
        .copied()
        .unwrap_or(0)
        > 0)
    .then_some(upgraded)
}

pub(super) fn hope_cost(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    char_id: &str,
    base: i64,
    upgrading: bool,
) -> i64 {
    if operator(theme) != Some(char_id) {
        return base;
    }
    let master = if theme == "rogue_5" {
        "master_radian_3"
    } else {
        "master_mcnist_1"
    };
    let level = frozen(state, theme)["levels"][master].as_i64().unwrap_or(0);
    if !(1..=3).contains(&level) {
        return base;
    }
    let key = if upgrading {
        "upgrade_cost_char"
    } else {
        "recruit_cost_char"
    };
    relic_buffs(pkg, theme, &format!("{theme}_somaster_{level}"))
        .unwrap_or_default()
        .into_iter()
        .filter(|effect| effect.key == key)
        .fold(base, |cost, effect| {
            cost.saturating_add(effect.num("delta").unwrap_or(0.) as i64)
        })
        .max(0)
}

pub(super) fn stash_limit(detail: &Record<'_>, theme: &str, inventory: &Value, delta: i64) -> i64 {
    let constants = detail.table("GameConst");
    let min = constants
        .as_ref()
        .and_then(|row| row.i64("RecruitStashMinNum"))
        .unwrap_or(1);
    let max = constants
        .as_ref()
        .and_then(|row| row.i64("RecruitStashMaxNum"))
        .unwrap_or(15);
    let initial = if theme == "rogue_5" { 2 } else { 3 };
    inventory["stashRecruitLimit"]
        .as_i64()
        .unwrap_or(initial)
        .saturating_add(delta)
        .clamp(min, max.max(min))
}

pub(super) fn adjust_stash(detail: &Record<'_>, inventory: &mut Value, amount: i64) {
    inventory["stashRecruitLimit"] = json!(stash_limit(detail, "rogue_5", inventory, amount));
}

pub(super) fn after_recruit(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    player: &mut Value,
    result: &Value,
    now: i64,
    pushes: &mut Vec<Value>,
) -> Result<(), RuleError> {
    let Some(theme) = current["game"]["theme"].as_str().map(str::to_owned) else {
        return Ok(());
    };
    let Some(char_id) = result["charId"].as_str() else {
        return Ok(());
    };
    if operator(&theme) != Some(char_id) {
        return Ok(());
    }
    let levels = frozen(state, &theme);
    let master = if theme == "rogue_5" {
        "master_radian_4"
    } else {
        "master_mcnist_4"
    };
    let level = levels["levels"][master].as_i64().unwrap_or(0);
    if !(1..=3).contains(&level) {
        return Ok(());
    }
    let advancing = result["isUpgrade"].as_bool() == Some(true);
    let want = if advancing {
        "upgrade_reward"
    } else {
        "recruit_reward"
    };
    for effect in
        relic_buffs(pkg, &theme, &format!("{theme}_somaster_{}", level + 3)).unwrap_or_default()
    {
        let Some(item) = effect.text("id") else {
            continue;
        };
        let count = effect.num("count").unwrap_or(0.) as i64;
        if theme == "rogue_5" && !advancing && effect.key == "immediate_reward" {
            if item.ends_with("_stash_recruit_limit") {
                if let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) {
                    adjust_stash(&detail, &mut current["inventory"], count);
                }
            } else if item.ends_with("_shield") {
                add_property_i64(player, "shield", count);
            }
        } else if theme == "rogue_6" && effect.key == want {
            if effect
                .num("upgrade_phase")
                .is_some_and(|phase| result["upgradePhase"].as_i64().unwrap_or(0) < phase as i64)
            {
                continue;
            }
            if item == "rogue_6_max_weight" {
                pushes.extend(scrap::adjust_limit(current, count)?);
            } else if scrap::kind(pkg, &item).is_some() {
                for _ in 0..count {
                    pushes.extend(scrap::gain(state, pkg, current, &item, now)?);
                }
            }
        }
    }
    Ok(())
}

fn project_emergency_machinist(pkg: &Package, source: &Value, character: &mut Value) {
    let Some(template) = super::mercenary::character(pkg, MCNIST, 0) else {
        return;
    };
    if source["evolvePhase"] == template["evolvePhase"] {
        super::recruit::project_direct_upgrade(source, character);
    } else {
        super::recruit::project_direct_upgrade(&template, character);
        character["currentEquip"] = Value::Null;
    }
    character["level"] = template["level"].clone();
    character["exp"] = json!(0);
}

pub(super) fn repair_emergency_machinist(state: &mut PlayerState, pkg: &Package, current: &mut Value) {
    if current["game"]["theme"] != "rogue_6" {
        return;
    }
    let Some(chars) = current.pointer_mut("/troop/chars").and_then(Value::as_object_mut) else {
        return;
    };
    if let Some(character) = chars.values_mut().find(|character| {
        character["charId"] == MCNIST
            && character["type"] == super::mercenary::STATE
            && character["master"][EMERGENCY_MASTERY].as_i64() == Some(1)
            && character["evolvePhase"].as_i64().is_some_and(|phase| phase < 2)
    }) {
        let snapshot = frozen(state, "rogue_6");
        project_emergency_machinist(pkg, &snapshot["character"], character);
    }
}

fn recruit_free(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    troop: &mut Value,
    id: &str,
    temporary_aid: bool,
) -> Result<(), RuleError> {
    let Some(chars) = troop["chars"].as_object_mut() else {
        return Ok(());
    };
    if chars.values().any(|row| row["charId"].as_str() == Some(id)) {
        return Ok(());
    }
    let inst = super::recruit::next_troop_inst(state, chars)?;
    let mut character = if operator(theme) == Some(id) {
        let snapshot = frozen(state, theme);
        let source = &snapshot["character"];
        if !source.is_object() {
            return Ok(());
        }
        let max_levels = pkg
            .root_record(
                dtnext_rules_core::character::GAME_DATA_TABLE,
                dtnext_rules_core::character::GAME_DATA_CLASS,
            )
            .and_then(|row| row.int_lists("MaxLevel"))
            .unwrap_or_default();
        let rarity = pkg
            .record(CHARACTER_TABLE, CHARS_CONTAINER, id)
            .and_then(|row| row.i64("Rarity"))
            .unwrap_or(5);
        let mut character = super::recruit::build_recruit_candidate(source, 0, rarity, 0, &max_levels);
        if temporary_aid {
            project_emergency_machinist(pkg, source, &mut character);
        }
        character
    } else {
        let Some(mut character) = super::mercenary::character(pkg, id, inst) else {
            return Ok(());
        };
        character["upgradePhase"] = json!(0);
        character
    };
    character["type"] = json!(if temporary_aid {
        super::mercenary::STATE
    } else {
        "FREE"
    });
    character["instId"] = json!(inst);
    for key in ["population", "isUpgrade", "isCure", "troopInstId"] {
        character
            .as_object_mut()
            .expect("training recruit")
            .remove(key);
    }
    project_char(state, theme, id, &mut character);
    super::recruit::project_capped_skills(pkg, &mut character);
    chars.insert(inst.to_string(), character);
    Ok(())
}

pub(super) fn apply_band(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    band: &str,
    troop: &mut Value,
) -> Result<(), RuleError> {
    for buff in relic_buffs(pkg, theme, band).unwrap_or_default() {
        if buff.key != "immediate_recruit" {
            continue;
        }
        let Some(ids) = buff.text("char_list") else {
            continue;
        };
        for id in ids.split(',').filter(|id| !id.is_empty()) {
            recruit_free(state, pkg, theme, troop, id, false)?;
        }
    }
    Ok(())
}

pub(super) fn first_floor(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
) -> Result<(), RuleError> {
    if frozen(state, "rogue_6")["levels"][EMERGENCY_MASTERY].as_i64() == Some(1) {
        recruit_free(state, pkg, "rogue_6", &mut current["troop"], MCNIST, true)?;
    }
    Ok(())
}

pub(super) fn choice_available(state: &mut PlayerState, id: &str) -> bool {
    let min = match id {
        "choice_ro5_double5_3" => 1,
        "choice_ro5_double5_7" | "choice_ro5_double5b_3" => 2,
        _ => return true,
    };
    frozen(state, "rogue_5")["levels"]["master_radian_1"]
        .as_i64()
        .unwrap_or(0)
        >= min
}

pub(super) fn battle_runes(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    zone: i64,
) -> Vec<Value> {
    if theme == super::caerula_progress::THEME {
        return super::caerula_difficulty::battle_runes(state, pkg, zone);
    }
    if operator(theme).is_none() {
        return Vec::new();
    }
    let current = state.get(&["rlv2", "current"]).unwrap_or(Value::Null);
    let mut runes = Vec::new();
    if let Some(relics) = current["inventory"]["relic"].as_object() {
        for slot in relics.values() {
            let Some(band) = slot["id"].as_str() else {
                continue;
            };
            if matches!(
                band,
                "rogue_5_band_3" | "rogue_5_band_4" | "rogue_5_feature_rest_levelcharlimit"
                    | "rogue_6_band_3" | "rogue_6_band_22"
            ) {
                runes.extend(
                    relic_buffs(pkg, theme, band)
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|buff| buff.key == "level_char_limit_add")
                        .map(rune),
                );
            }
        }
    }
    if theme == "rogue_5" {
        runes.extend(super::development::jiyuan_battle_runes(state, pkg));
        runes.extend(super::jiyuan_mechanics::ending_runes(state, pkg, &current, zone).into_iter().map(rune));
    }
    if theme != "rogue_5" || !super::mercenary::in_troop(&current, RADIAN, false) {
        return runes;
    }
    let level = frozen(state, theme)["levels"]["master_radian_5"]
        .as_i64()
        .unwrap_or(0);
    if !(1..=3).contains(&level) {
        return runes;
    }
    let layer = if current
        .pointer(&format!("/module/sky/zones/{zone}"))
        .is_some()
    {
        super::portal::sky_origin_zone(state).unwrap_or(1)
    } else {
        zone
    };
    for effect in
        relic_buffs(pkg, theme, &format!("rogue_5_somaster_{}", level + 6)).unwrap_or_default()
    {
        let minimum = effect
            .text("zone")
            .and_then(|zone| zone.strip_prefix("zone_")?.parse::<i64>().ok())
            .unwrap_or(i64::MAX);
        if layer < minimum {
            continue;
        }
        if let Some(id) = effect.text("id") {
            runes.extend(
                relic_buffs(pkg, theme, &id)
                    .unwrap_or_default()
                    .into_iter()
                    .map(rune),
            );
        }
    }
    runes
}

fn rune(buff: RelicBuff) -> Value {
    let blackboard: Vec<_> = buff
        .entries
        .into_iter()
        .map(|(key, value, text)| json!({"key":key,"value":value.unwrap_or(0.),"valueStr":text}))
        .collect();
    json!({"key":buff.key,"blackboard":blackboard})
}

pub(super) fn sky_bonus(state: &mut PlayerState, current: &Value) -> (i64, bool) {
    if !super::mercenary::in_troop(current, RADIAN, false)
        || crate::ext::ext_get_i64(state, &["rlv2", "run", "trainingSkyBonus"]).unwrap_or(0) > 0
    {
        return (0, false);
    }
    let level = frozen(state, "rogue_5")["levels"]["master_radian_4"]
        .as_i64()
        .unwrap_or(0);
    (i64::from(level >= 2), level >= 3)
}
