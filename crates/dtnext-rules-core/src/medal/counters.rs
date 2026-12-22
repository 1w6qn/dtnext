use super::*;

/// 同键勋章共享存档基线和后续事件计数。
pub fn counter_key(template: &str, param: &[String]) -> Option<String> {
    let required = |index: usize| param.get(index).map(String::as_str).filter(|s| !s.is_empty());
    let key = match template {
        "RecruitCount" | "BuildingManufactureProductTimes" | "BuildingRecycleProductCount"
        | "TotalCheckinCount" | "FullPotentialOverflow" | "ActivityHoldTaichi" => template.to_owned(),
        "Sbv2BattleFinishWithChar" | "ActivityCutTree" | "ActivityConfinementTotal"
        | "Act25SideSimpleEventAtLeast" => format!("{template}|{}|{}", required(0)?, required(1)?),
        "ActVecBreakV2SimpleEventAtLeast" => format!("{template}|{}|{}", required(0)?, required(2)?),
        "Sbv2PassRiftCount" | "Rlv2KillWeather" | "CrisisUseAssist" | "CrisisV2UseAssist"
        | "ActivityBattleHeal" | crate::activity::act46side::MEDAL_TEMPLATE => {
            format!("{template}|{}", required(0)?)
        }
        "PermUpgrade" | "UseAlchemy" | "Rlv2Recruit" | "Rlv2PassZone" | "Rlv2FinishBattleWithSpecChar" | "Rlv2PassNode"
            if required(0)? == "rogue_4" => format!("{template}|rogue_4"),
        "Rlv2CopperDraw" | "Rlv2MoveByScrap" | "Rlv2TotemResonance"
        | "Rlv2GainCapsule" | "Rlv2SpecialZoneEnter" => {
            let theme = required(0)?;
            match (template, theme) {
                ("Rlv2CopperDraw" | "Rlv2SpecialZoneEnter", "rogue_5")
                | ("Rlv2MoveByScrap", "rogue_6")
                | ("Rlv2TotemResonance", "rogue_3")
                | ("Rlv2GainCapsule", "rogue_1") => format!("{template}|{theme}"),
                _ => return None,
            }
        }
        "BuildingWorkshopSynthesisGroupByID" => format!("{template}|{}", required(1)?),
        "ActivityCoinCost" | "ActivityKilledTotal" => {
            let activity = match required(0)? {
                crate::activity::act13d5::ORIGINAL => crate::activity::act13d5::RERUN,
                id => id,
            };
            format!("{template}|{activity}")
        }
        "TotalSimpleTokenCount" => {
            let activity = required(0)?;
            let stat = required(1)?;
            // 首开与复刻的同一战斗统计共用现行内容包的键。
            let activity = if act44side::is_battle_stat(activity, stat) {
                crate::activity::act44side::RERUN
            } else if act46side::is_battle_stat(activity, stat) {
                crate::activity::act46side::RERUN
            } else {
                activity
            };
            format!("{template}|{activity}|{stat}")
        }
        "PassStageKilledTotal" | "PassStageWithActiveTotal" => {
            let first_stage = required(1)?.split(';').map(str::trim).find(|id| !id.is_empty())?;
            let activity = stage_id_prefix(first_stage)?;
            if template == "PassStageWithActiveTotal" {
                format!("{template}|{activity}|{}", required(2)?)
            } else {
                format!("{template}|{activity}")
            }
        }
        _ => return None,
    };
    Some(key)
}

fn original_shop_key(id: &str) -> Option<&'static str> {
    match id {
        "medal_activity_11d0_09" => Some("ActivityCoinCost|act11d0"),
        "medal_activity_21side_04" => Some("ActivityCoinCost|act21side"),
        "medal_activity_19side_04" => Some("ActivityCoinCost|act19side"),
        "medal_activity_29side_03" => Some("ActivityCoinCost|act29side"),
        _ => None,
    }
}

// 活动期次会改写当前勋章参数，两期基线都要冻结，存档目标区分其归属。
fn shop_editions(id: &str) -> Option<(&'static str, &'static str, i64)> {
    use crate::activity;
    match id {
        act38side::SHOP => Some((activity::act38side::ORIGINAL, activity::act38side::RERUN, act38side::ORIGINAL_SPEND)),
        act44side::SHOP => Some((activity::act44side::ORIGINAL, activity::act44side::RERUN, act44side::ORIGINAL_SPEND)),
        act46side::SHOP => Some((activity::act46side::ORIGINAL, activity::act46side::RERUN, act46side::ORIGINAL_SPEND)),
        _ => None,
    }
}

/// 同一计数器键在存档里的最高进度（官方累计值只写进了已达成勋章的 val）。
fn additive_baselines(
    state: &mut PlayerState,
    defs: &[MedalDef],
    consumption: &activity_consumption::Targets,
) -> HashMap<String, i64> {
    let mut out = HashMap::new();
    for def in defs {
        let Some(key) = def.counter_key.as_deref() else { continue };
        let Some(val) = state.get(&["medal", "medals", &def.id, "val"]) else { continue };
        let Some(progress) = val[0][0].as_i64().filter(|&v| v > 0) else { continue };
        let target = val[0][1].as_i64();
        if def.id == "medal_activity_25side_03" && target != Some(param_num(&def.params, 2, 0)) {
            continue;
        }
        let key = if let Some((original, rerun, spend)) = shop_editions(&def.id) {
            let edition = if target == Some(spend) { original } else { rerun };
            format!("ActivityCoinCost|{edition}")
        } else {
            let original = original_shop_key(&def.id).filter(|_| target == Some(4_000));
            let configured = consumption.get(def).and_then(|policy| policy.baseline_key_for_target(target));
            let historical = match def.id.as_str() {
                "medal_activity_29side_03" => original.or(configured),
                _ => configured.or(original),
            };
            if historical.is_none() && def.template == "ActivityCoinCost"
                && target != Some(param_num(&def.params, 2, 0))
            {
                continue;
            }
            historical.unwrap_or(key).to_owned()
        };
        let slot = out.entry(key).or_insert(0);
        *slot = progress.max(*slot);
    }
    out
}

pub(super) fn baseline_keys(
    defs: &[MedalDef],
    consumption: &activity_consumption::Targets,
) -> Vec<String> {
    let mut keys = Vec::new();
    for def in defs {
        keys.extend(def.counter_key.iter().cloned());
        if let Some(key) = original_shop_key(&def.id) {
            keys.push(key.to_owned());
        }
        if let Some(policy) = consumption.get(def) {
            keys.push(policy.baseline_key().to_owned());
        }
        if let Some((original, rerun, _)) = shop_editions(&def.id) {
            keys.extend([original, rerun].map(|id| format!("ActivityCoinCost|{id}")));
        }
    }
    keys.sort();
    keys.dedup();
    keys
}

/// 回算后的 val 已包含新增计数，再从它推导基线会重复计入这部分进度。
pub fn freeze_baselines<'a>(
    state: &mut PlayerState,
    defs: &'a MedalDefs,
    consumption: &activity_consumption::Targets,
) -> RuleResult<HashMap<&'a str, i64>> {
    let mut out = HashMap::with_capacity(defs.baseline_keys.len());
    if let Some(row) = state.object_row(&[crate::ext::EXT, "medal", "baseline"]) {
        for key in &defs.baseline_keys {
            if let Some(value) = row.get_i64(key) {
                out.insert(key.as_str(), value);
            }
        }
    }
    if out.len() < defs.baseline_keys.len() {
        let historical = additive_baselines(state, defs, consumption);
        for key in &defs.baseline_keys {
            if let std::collections::hash_map::Entry::Vacant(slot) = out.entry(key.as_str()) {
                let value = historical.get(key).copied().unwrap_or(0);
                crate::ext::ext_set_i64(state, &["medal", "baseline", key], value)?;
                slot.insert(value);
            }
        }
    }
    Ok(out)
}

pub fn counter_value(state: &mut PlayerState, key: &str) -> i64 {
    crate::ext::ext_get_i64(state, &["medal", "counters", key])
        .unwrap_or(0)
        .max(0)
}

pub fn bump_counter(state: &mut PlayerState, key: &str, delta: i64) {
    if delta <= 0 {
        return;
    }
    let next = counter_value(state, key).saturating_add(delta);
    let _ = crate::ext::ext_set_i64(state, &["medal", "counters", key], next);
}

pub fn record_manufacture(state: &mut PlayerState, produced: i64) {
    bump_counter(state, "BuildingManufactureProductTimes", produced);
}

pub fn record_recycle(state: &mut PlayerState, times: i64) {
    bump_counter(state, "BuildingRecycleProductCount", times);
}

pub fn record_workshop_group(state: &mut PlayerState, group: &str, formula_id: &str) -> RuleResult {
    if group.is_empty() || formula_id.is_empty() {
        return Ok(());
    }
    crate::ext::ext_set_i64(state, &["medal", "workshopRecipes", group, formula_id], 1)?;
    Ok(())
}

/// 旧档的请求次数和勋章进度都无法还原配方 ID，已知配方数只能作为进度下界。
pub fn workshop_group_progress(state: &mut PlayerState, group: &str) -> i64 {
    match crate::ext::ext_get(state, &["medal", "workshopRecipes", group]) {
        Some(Value::Object(recipes)) => recipes
            .values()
            .filter(|value| value.as_i64() == Some(1))
            .count() as i64,
        _ => 0,
    }
}

pub fn counter_progress(
    baselines: &HashMap<&str, i64>,
    state: &mut PlayerState,
    template: &str,
    param: &[String],
    target: i64,
) -> Option<Derived> {
    if target <= 0 {
        return None;
    }
    let progress = if template == "BuildingWorkshopSynthesisGroupByID" {
        workshop_group_progress(state, param.get(1).filter(|group| !group.is_empty())?)
    } else {
        let key = counter_key(template, param)?;
        baselines
            .get(key.as_str())
            .copied()
            .unwrap_or(0)
            .saturating_add(counter_value(state, &key))
    };
    Some(Derived::Progress { progress, target })
}
