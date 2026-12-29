//! 特勤精通在开局冻结；战斗型由客户端原生 master 解析，系统型由服务端兑现。

use dtnext_rules_core::prelude::*;
use crate::rlv2::*;
use crate::rlv2::buffs::{EffectQuery, OpeningEffect, Phase, Stack, View};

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

pub(in crate::rlv2) fn snapshot(state: &mut PlayerState, pkg: &Package, theme: &str) -> RuleResult {
    let id = some_or!(operator(theme), return Ok(()));
    let levels = dtnext_rules_core::special_operator::mastery_levels(state, pkg, id);
    let character = state.character_key(id)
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

pub fn owned_at_start(state: &mut PlayerState, theme: &str) -> bool {
    frozen(state, theme)["character"].is_object()
}

pub(in crate::rlv2) fn project_char(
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

pub(in crate::rlv2) fn account_band(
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

pub(in crate::rlv2) fn hope_cost(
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
    let level = frozen(state, theme)["levels"][master].i64_or_zero();
    if !(1..=3).contains(&level) {
        return base;
    }
    let key = if upgrading {
        "upgrade_cost_char"
    } else {
        "recruit_cost_char"
    };
    let active = View::new(theme).with_package(pkg)
        .definition(Phase::Recruit, &format!("{theme}_somaster_{level}"));
    active.rows(key).fold(base, |cost, effect| {
            cost.saturating_add(effect.num("delta").unwrap_or(0.) as i64)
        })
        .max(0)
}

/// Standard local starting values are explicit opening buffs, not native
/// GameConst bounds. Only creating a new run may read one.
pub(in crate::rlv2) fn opening_count(pkg: &Package, current: &Value, key: &str) -> RuleResult<i64> {
    let theme=current["game"]["theme"].as_str().or_internal("开局参数缺少主题")?;
    let value=View::for_run(pkg, current).profile_amount(Phase::Opening, key).filter(|n|n.is_finite() && *n>=0.0 && n.fract()==0.0 && *n<i64::MAX as f64)
        .ok_or_else(||RuleError::bad_request(format!("缺少当前主题的本地开局参数：{theme}/{key}")))?;
    Ok(value as i64)
}

fn stash_bounds(detail: &Record<'_>) -> RuleResult<(i64,i64)> {
    let bounds=detail.table("GameConst").and_then(|row|row.i64("RecruitStashMinNum").zip(row.i64("RecruitStashMaxNum")))
        .filter(|(min,max)| *min>=0 && max>=min);
    bounds.or_bad_request("当前内容包缺少有效的招募券留存容量上下限")
}

pub(in crate::rlv2) fn initialise_stash(pkg: &Package, detail: &Record<'_>, current: &Value, extra: i64) -> RuleResult<i64> {
    let (min,max) = stash_bounds(detail)?;
    let base=opening_count(pkg,current,"initial_stash_recruit_limit")?;
    RuleError::reject_if(!(min..=max).contains(&base),"本地开局招募券容量超出内容包上下限")?;
    Ok(base.saturating_add(extra).clamp(min,max))
}

pub(in crate::rlv2) fn stash_limit(detail: &Record<'_>, inventory: &Value, delta: i64) -> RuleResult<i64> {
    let value=inventory["stashRecruitLimit"].as_i64()
        .or_bad_request("当前探索未保存招募券留存容量，不能重新发放开局额度")?;
    if delta==0 { return Ok(value.max(0)); }
    let (min,max)=stash_bounds(detail)?;
    Ok(value.saturating_add(delta).clamp(min,max))
}

pub(in crate::rlv2) fn adjust_stash(detail: &Record<'_>, inventory: &mut Value, amount: i64) -> RuleResult {
    inventory["stashRecruitLimit"] = json!(stash_limit(detail, inventory, amount)?);
    Ok(())
}

pub(in crate::rlv2) fn after_recruit(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    player: &mut Value,
    result: &Value,
    now: i64,
    pushes: &mut Vec<Value>,
) -> RuleResult {
    let theme = some_or!(current["game"]["theme"].as_str().map(str::to_owned), return Ok(()));
    let char_id = some_or!(result["charId"].as_str(), return Ok(()));
    if operator(&theme) != Some(char_id) {
        return Ok(());
    }
    let levels = frozen(state, &theme);
    let master = if theme == "rogue_5" {
        "master_radian_4"
    } else {
        "master_mcnist_4"
    };
    let level = levels["levels"][master].i64_or_zero();
    if !(1..=3).contains(&level) {
        return Ok(());
    }
    let advancing = result["isUpgrade"].as_bool() == Some(true);
    let want = if advancing {
        "upgrade_reward"
    } else {
        "recruit_reward"
    };
    let definition = View::new(&theme).with_package(pkg)
        .definition(Phase::Recruit, &format!("{theme}_somaster_{}", level + 3));
    let wanted = EffectQuery::new(want, "count", Stack::Sum);
    for effect in definition.into_buffs() {
        let item = some_or!(effect.label_value("id"), continue);
        let count = effect.num("count").unwrap_or(0.) as i64;
        if theme == "rogue_5" && !advancing && effect.key == "immediate_reward" {
            if item.ends_with("_stash_recruit_limit") {
                if let Some(detail) = pkg.rogue_detail(&theme) {
                    adjust_stash(&detail, &mut current["inventory"], count)?;
                }
            } else if item.ends_with("_shield") {
                add_property_i64(player, "shield", count);
            }
        } else if theme == "rogue_6" && wanted.matches(&effect) {
            if effect
                .num("upgrade_phase")
                .is_some_and(|phase| result["upgradePhase"].i64_or_zero() < phase as i64)
            {
                continue;
            }
            if item == "rogue_6_max_weight" {
                pushes.extend(scrap::adjust_limit(current, count)?);
            } else if scrap::kind(pkg, item).is_some() {
                for _ in 0..count {
                    pushes.extend(scrap::gain(state, pkg, current, item, now)?);
                }
            }
        }
    }
    Ok(())
}

fn project_emergency_machinist(pkg: &Package, source: &Value, character: &mut Value) {
    let template = some_or!(crate::rlv2::mercenary::character(pkg, MCNIST, 0), return);
    if source["evolvePhase"] == template["evolvePhase"] {
        crate::rlv2::recruit::project_direct_upgrade(source, character);
    } else {
        crate::rlv2::recruit::project_direct_upgrade(&template, character);
        character["currentEquip"] = Value::Null;
    }
    character["level"] = template["level"].clone();
    character["exp"] = json!(0);
}

pub(in crate::rlv2) fn repair_emergency_machinist(state: &mut PlayerState, pkg: &Package, current: &mut Value) {
    if current["game"]["theme"] != "rogue_6" {
        return;
    }
    let chars = some_or!(current.pointer_mut("/troop/chars").and_then(Value::as_object_mut), return);
    if let Some(character) = chars.values_mut().find(|character| {
        character["charId"] == MCNIST
            && character["type"] == crate::rlv2::mercenary::STATE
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
) -> RuleResult {
    let chars = some_or!(troop["chars"].as_object_mut(), return Ok(()));
    if chars.values().any(|row| row["charId"].as_str() == Some(id)) {
        return Ok(());
    }
    let inst = crate::rlv2::recruit::next_troop_inst(state, chars)?;
    let mut character = if operator(theme) == Some(id) {
        let snapshot = frozen(state, theme);
        let source = &snapshot["character"];
        if !source.is_object() {
            return Ok(());
        }
        let max_levels = pkg
            .root(dtnext_rules_core::character::GAME_DATA_TABLE)
            .and_then(|row| row.int_lists("MaxLevel"))
            .or_internal("干员等级上限配置缺失")?;
        let rarity = dtnext_rules_core::character::char_rarity(pkg, id)
            .or_internal("干员稀有度配置无效")?;
        let mut character = crate::rlv2::recruit::build_recruit_candidate(source, 0, rarity, 0, &max_levels).or_internal("干员精一等级上限缺失")?;
        if temporary_aid {
            project_emergency_machinist(pkg, source, &mut character);
        }
        character
    } else {
        let mut character = some_or!(crate::rlv2::mercenary::character(pkg, id, inst), return Ok(()));
        character["upgradePhase"] = json!(0);
        character
    };
    character["type"] = json!(if temporary_aid {
        crate::rlv2::mercenary::STATE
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
    crate::rlv2::recruit::project_capped_skills(pkg, &mut character);
    chars.insert(inst.to_string(), character);
    Ok(())
}

pub(in crate::rlv2) fn apply_band(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    band: &str,
    troop: &mut Value,
) -> RuleResult {
    let effects = View::new(theme).with_package(pkg).with_band(band).selected(Phase::Opening);
    recruit_from_effects(state, pkg, theme, troop, effects)
}

/// Called by a committed relic grant, not by the band selector. The actual
/// definition may be an ordinary RELIC rather than an opening BAND.
pub(in crate::rlv2) fn apply_granted_recruits(
    state: &mut PlayerState, pkg: &Package, theme: &str, id: &str, troop: &mut Value,
) -> RuleResult {
    let effects = View::new(theme).with_package(pkg).definition(Phase::Opening, id);
    recruit_from_effects(state, pkg, theme, troop, effects)
}

fn recruit_from_effects(
    state: &mut PlayerState, pkg: &Package, theme: &str, troop: &mut Value, effects: crate::rlv2::buffs::ActiveEffects,
) -> RuleResult {
    for effect in effects.opening() {
        let OpeningEffect::ImmediateRecruit { chars } = effect else { continue };
        for id in chars.split(',').filter(|id| !id.is_empty()) {
            recruit_free(state, pkg, theme, troop, id, false)?;
        }
    }
    Ok(())
}

pub(in crate::rlv2) fn first_floor(state: &mut PlayerState, pkg: &Package, current: &mut Value) -> RuleResult {
    if frozen(state, "rogue_6")["levels"][EMERGENCY_MASTERY].as_i64() == Some(1) {
        recruit_free(state, pkg, "rogue_6", &mut current["troop"], MCNIST, true)?;
    }
    Ok(())
}

pub(in crate::rlv2) fn choice_available(state: &mut PlayerState, current: &Value, id: &str) -> bool {
    let min = match id {
        "choice_ro5_res1_2" | "choice_ro5_bat3_6" => return crate::rlv2::mercenary::in_troop(current, RADIAN, false),
        "choice_ro5_double5_3" => 1,
        "choice_ro5_double5_7" | "choice_ro5_double5b_3" => 2,
        _ => return true,
    };
    crate::rlv2::mercenary::in_troop(current, RADIAN, false)
        && frozen(state, "rogue_5")["levels"]["master_radian_1"].i64_or_zero() >= min
}

pub(in crate::rlv2) fn battle_runes(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    zone: i64,
) -> Vec<Value> {
    if theme == crate::rlv2::rogue_2_progress::THEME {
        return crate::rlv2::rogue_2_difficulty::battle_runes(state, pkg, zone);
    }
    if operator(theme).is_none() {
        return Vec::new();
    }
    let current = state.get(&["rlv2", "current"]).unwrap_or(Value::Null);
    let mut runes = Vec::new();
    let definitions = View::new(theme).with_package(pkg);
    if let Some(relics) = current["inventory"]["relic"].as_object() {
        for slot in relics.values() {
            let band = some_or!(slot["id"].as_str(), continue);
            if (crate::rlv2::content::is_band(pkg, theme, band) || band == "rogue_5_feature_rest_levelcharlimit")
                && slot["used"].as_bool() != Some(true) {
                runes.extend(
                    definitions.definition(Phase::Battle, band)
                        .rows("level_char_limit_add")
                        .cloned()
                        .map(RelicBuff::into_rune),
                );
            }
        }
    }
    if theme == "rogue_5" {
        runes.extend(crate::rlv2::development::rogue_5_battle_runes(state, pkg));
        runes.extend(crate::rlv2::rogue_5_mechanics::ending_runes(state, pkg, &current, zone).into_iter().map(RelicBuff::into_rune));
    }
    if theme != "rogue_5" || !crate::rlv2::mercenary::in_troop(&current, RADIAN, false) {
        return runes;
    }
    let level = frozen(state, theme)["levels"]["master_radian_5"].i64_or_zero();
    if !(1..=3).contains(&level) {
        return runes;
    }
    let layer = if current
        .pointer(&format!("/module/sky/zones/{zone}"))
        .is_some()
    {
        crate::rlv2::portal::sky_origin_zone(state).unwrap_or(1)
    } else {
        zone
    };
    for effect in definitions.definition(Phase::Battle, &format!("rogue_5_somaster_{}", level + 6)).into_buffs() {
        let minimum = effect
            .label_value("zone")
            .and_then(|zone| zone.strip_prefix("zone_")?.parse::<i64>().ok())
            .unwrap_or(i64::MAX);
        if layer < minimum {
            continue;
        }
        if let Some(id) = effect.label_value("id") {
            runes.extend(
                definitions.definition(Phase::Battle, id).into_buffs().map(RelicBuff::into_rune),
            );
        }
    }
    runes
}

pub(in crate::rlv2) fn sky_bonus(state: &mut PlayerState, current: &Value) -> (i64, bool) {
    if !crate::rlv2::mercenary::in_troop(current, RADIAN, false)
        || crate::ext::ext_get_i64(state, &["rlv2", "run", "trainingSkyBonus"]).unwrap_or(0) > 0
    {
        return (0, false);
    }
    let level = frozen(state, "rogue_5")["levels"]["master_radian_4"].i64_or_zero();
    (i64::from(level >= 2), level >= 3)
}
