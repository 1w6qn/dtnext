use super::*;

/// 同键勋章共享存档基线和后续事件计数。
pub fn counter_key(template: &str, param: &[String]) -> Option<String> {
    match template {
        "RecruitCount"
        | "BuildingManufactureProductTimes"
        | "BuildingRecycleProductCount"
        | "TotalCheckinCount"
        | "FullPotentialOverflow" => Some(template.to_string()),
        "Sbv2BattleFinishWithChar" => {
            let topic = param.first().filter(|id| !id.is_empty())?;
            let char_id = param.get(1).filter(|id| !id.is_empty())?;
            Some(format!("{template}|{topic}|{char_id}"))
        }
        "Sbv2PassRiftCount" => {
            let topic = param.first().filter(|id| !id.is_empty())?;
            Some(format!("{template}|{topic}"))
        }
        "PermUpgrade" | "UseAlchemy" | "Rlv2Recruit" | "Rlv2PassZone" | "Rlv2FinishBattleWithSpecChar" | "Rlv2PassNode"
            if param.first().is_some_and(|theme| theme == "rogue_4") =>
        {
            Some(format!("{template}|rogue_4"))
        }
        "Rlv2KillWeather" => {
            let theme = param.first().filter(|id| !id.is_empty())?;
            Some(format!("{template}|{theme}"))
        }
        "Rlv2CopperDraw" | "Rlv2MoveByScrap" | "Rlv2TotemResonance"
        | "Rlv2GainCapsule" | "Rlv2SpecialZoneEnter" => {
            let theme = param.first()?.as_str();
            match (template, theme) {
                ("Rlv2CopperDraw" | "Rlv2SpecialZoneEnter", "rogue_5")
                | ("Rlv2MoveByScrap", "rogue_6")
                | ("Rlv2TotemResonance", "rogue_3")
                | ("Rlv2GainCapsule", "rogue_1") => Some(format!("{template}|{theme}")),
                _ => None,
            }
        }
        "BuildingWorkshopSynthesisGroupByID" => {
            // 保留旧存储键供分类/迁移识别；新求值只读已知去重配方集合。
            let group = param.get(1).map(String::as_str).unwrap_or("");
            if group.is_empty() {
                None
            } else {
                Some(format!("{template}|{group}"))
            }
        }
        "ActivityCoinCost" | crate::activity::act46side::MEDAL_TEMPLATE => {
            let activity = param.first().map(String::as_str).unwrap_or("");
            let activity = if template == "ActivityCoinCost" && activity == crate::activity::act13d5::ORIGINAL {
                crate::activity::act13d5::RERUN
            } else {
                activity
            };
            if activity.is_empty() {
                None
            } else {
                Some(format!("{template}|{activity}"))
            }
        }
        "TotalSimpleTokenCount" => {
            // param = [活动 id, 战斗统计键, 目标计数, (排除关卡清单)]；同活动同统计键共享累计量。
            let activity = param.first().map(String::as_str).unwrap_or("");
            let stat = param.get(1).map(String::as_str).unwrap_or("");
            let activity = if act44side::is_battle_stat(activity, stat) {
                // 复用现行内容包已经使用的计数键，首开与复刻之间保留历史进度。
                crate::activity::act44side::RERUN
            } else if act46side::is_battle_stat(activity, stat) {
                crate::activity::act46side::RERUN
            } else {
                activity
            };
            if activity.is_empty() || stat.is_empty() {
                None
            } else {
                Some(format!("{template}|{activity}|{stat}"))
            }
        }
        "PassStageKilledTotal" => {
            // param = [通关门槛, 关卡清单, 敌人清单, 目标击杀数]；关卡清单首段即活动 id。
            let activity = stage_spec_activity(param.get(1).map(String::as_str).unwrap_or(""));
            if activity.is_empty() {
                None
            } else {
                Some(format!("{template}|{activity}"))
            }
        }
        "PassStageWithActiveTotal" => {
            // param = [通关门槛, 关卡清单, 装置键, 目标累计数]；关卡清单首段即活动 id。
            let activity = stage_spec_activity(param.get(1).map(String::as_str).unwrap_or(""));
            let stat = param.get(2).map(String::as_str).unwrap_or("");
            if activity.is_empty() || stat.is_empty() {
                None
            } else {
                Some(format!("{template}|{activity}|{stat}"))
            }
        }
        "ActivityHoldTaichi" => Some(template.to_owned()),
        "ActivityKilledTotal" | "ActivityBattleHeal" => {
            let activity = param.first().map(String::as_str).unwrap_or("");
            let activity = if template == "ActivityKilledTotal" && activity == crate::activity::act13d5::ORIGINAL {
                crate::activity::act13d5::RERUN
            } else {
                activity
            };
            if activity.is_empty() {
                None
            } else {
                Some(format!("{template}|{activity}"))
            }
        }
        "ActivityCutTree" | "ActivityConfinementTotal" | "Act25SideSimpleEventAtLeast" => {
            let activity = param.first().map(String::as_str).unwrap_or("");
            let stat = param.get(1).map(String::as_str).unwrap_or("");
            if activity.is_empty() || stat.is_empty() {
                None
            } else {
                Some(format!("{template}|{activity}|{stat}"))
            }
        }
        "ActVecBreakV2SimpleEventAtLeast" => {
            let activity = param.first().map(String::as_str).unwrap_or("");
            let stat = param.get(2).map(String::as_str).unwrap_or("");
            if activity.is_empty() || stat.is_empty() {
                None
            } else {
                Some(format!("{template}|{activity}|{stat}"))
            }
        }
        "CrisisUseAssist" | "CrisisV2UseAssist" => {
            let season = param.first().map(String::as_str).unwrap_or("");
            if season.is_empty() {
                None
            } else {
                Some(format!("{template}|{season}"))
            }
        }
        _ => None,
    }
}

/// 同一计数器键在存档里的最高进度（官方累计值只写进了已达成勋章的 val）。
fn additive_baselines(
    state: &mut PlayerState,
    defs: &[MedalDef],
    consumption: &activity_consumption::Targets,
) -> HashMap<String, i64> {
    let mut out: HashMap<String, i64> = HashMap::new();
    for def in defs {
        let Some(key) = &def.counter_key else {
            continue;
        };
        let Some(val) = state.get(&["medal", "medals", &def.id, "val"]) else {
            continue;
        };
        let mut key = key.clone();
        let progress = val.as_array().and_then(|items| items.first())
            .and_then(|first| {
                let pair = first.as_array()?;
                if def.id == "medal_activity_11d0_09" && pair.get(1).and_then(Value::as_i64) == Some(4000) {
                    key = "ActivityCoinCost|act11d0".to_string();
                }
                if def.id == "medal_activity_21side_04" && pair.get(1).and_then(Value::as_i64) == Some(4000) {
                    key = "ActivityCoinCost|act21side".to_string();
                }
                if def.id == "medal_activity_19side_04" && pair.get(1).and_then(Value::as_i64) == Some(4000) {
                    key = "ActivityCoinCost|act19side".to_string();
                }
                if let Some(historical_key) = consumption
                    .get(def)
                    .and_then(|policy| policy.baseline_key_for_target(pair.get(1).and_then(Value::as_i64)))
                {
                    key = historical_key.to_owned();
                }
                if def.id == "medal_activity_25side_03"
                    && pair.get(1).and_then(Value::as_i64) != Some(param_num(&def.params, 2, 0))
                {
                    return None;
                }
                if def.id == "medal_activity_29side_03" && pair.get(1).and_then(Value::as_i64) == Some(4000) {
                    key = "ActivityCoinCost|act29side".to_string();
                }
                let target = pair.get(1).and_then(Value::as_i64);
                let edition = match (def.id.as_str(), target) {
                    (act38side::SHOP, Some(act38side::ORIGINAL_SPEND)) => Some(crate::activity::act38side::ORIGINAL),
                    (act38side::SHOP, _) => Some(crate::activity::act38side::RERUN),
                    (act44side::SHOP, Some(act44side::ORIGINAL_SPEND)) => Some(crate::activity::act44side::ORIGINAL),
                    (act44side::SHOP, _) => Some(crate::activity::act44side::RERUN),
                    (act46side::SHOP, Some(act46side::ORIGINAL_SPEND)) => Some(crate::activity::act46side::ORIGINAL),
                    (act46side::SHOP, _) => Some(crate::activity::act46side::RERUN),
                    _ => None,
                };
                if let Some(edition) = edition {
                    key = format!("ActivityCoinCost|{edition}");
                }
                pair.first().and_then(Value::as_i64)
            })
            .unwrap_or(0)
            .max(0);
        let slot = out.entry(key).or_insert(0);
        if progress > *slot {
            *slot = progress;
        }
    }
    out
}

pub(super) fn baseline_keys(
    defs: &[MedalDef],
    consumption: &activity_consumption::Targets,
) -> Vec<String> {
    let mut keys: Vec<String> = defs
        .iter()
        .filter_map(|def| def.counter_key.clone())
        .collect();
    if defs.iter().any(|def| def.id == "medal_activity_11d0_09") {
        keys.push("ActivityCoinCost|act11d0".to_owned());
    }
    if defs.iter().any(|def| def.id == "medal_activity_21side_04") {
        keys.push("ActivityCoinCost|act21side".to_owned());
    }
    if defs.iter().any(|def| def.id == "medal_activity_19side_04") {
        keys.push("ActivityCoinCost|act19side".to_owned());
    }
    keys.extend(defs.iter().filter_map(|def| {
        consumption.get(def).map(|policy| policy.baseline_key().to_owned())
    }));
    if defs.iter().any(|def| def.id == "medal_activity_29side_03") {
        keys.push("ActivityCoinCost|act29side".to_owned());
    }
    if defs.iter().any(|def| def.id == act38side::SHOP) {
        keys.extend(
            [crate::activity::act38side::ORIGINAL, crate::activity::act38side::RERUN]
                .map(|id| format!("ActivityCoinCost|{id}")),
        );
    }
    if defs.iter().any(|def| def.id == act44side::SHOP) {
        keys.extend(
            [crate::activity::act44side::ORIGINAL, crate::activity::act44side::RERUN]
                .map(|id| format!("ActivityCoinCost|{id}")),
        );
    }
    if defs.iter().any(|def| def.id == act46side::SHOP) {
        keys.extend(
            [crate::activity::act46side::ORIGINAL, crate::activity::act46side::RERUN]
                .map(|id| format!("ActivityCoinCost|{id}")),
        );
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
) -> Result<HashMap<&'a str, i64>, RuleError> {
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

pub fn record_workshop_group(
    state: &mut PlayerState,
    group: &str,
    formula_id: &str,
) -> Result<(), RuleError> {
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
    let key = counter_key(template, param)?;
    let progress = if template == "BuildingWorkshopSynthesisGroupByID" {
        workshop_group_progress(state, param.get(1).map(String::as_str).unwrap_or(""))
    } else {
        baselines
            .get(key.as_str())
            .copied()
            .unwrap_or(0)
            .saturating_add(counter_value(state, &key))
    };
    Some(Derived::Progress { progress, target })
}
