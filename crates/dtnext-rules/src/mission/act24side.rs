use super::*;
use crate::act24side::MissionBattle;

pub(super) fn is_edition(id: &str) -> bool {
    matches!(id, "act24side" | "act24sre")
}

pub(super) fn confirm_act24side_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if !is_edition(activity_id) || !crate::act24side::entered(state) {
        return Ok(out);
    }
    let Some(group) = activity_group(pkg, activity_id) else {
        return Ok(out);
    };
    let ids = match claim {
        ActivityClaim::Single(id) => {
            if group.mission_ids.iter().any(|member| member == id) {
                confirm_data_only_mission(state, pkg, now, id, &mut out, true)?;
            }
            return Ok(out);
        }
        ActivityClaim::List(ids) => ids,
        ActivityClaim::Group(id) if id == activity_id => &group.mission_ids,
        ActivityClaim::Group(_) => return Ok(out),
    };
    let mut seen = HashSet::new();
    for id in ids
        .iter()
        .filter(|id| group.mission_ids.contains(id) && seen.insert(*id))
    {
        confirm_data_only_mission(state, pkg, now, id, &mut out, true)?;
    }
    Ok(out)
}

pub(crate) fn refresh_act24side_missions(
    state: &mut PlayerState,
    pkg: &Package,
    id: &str,
    now: i64,
) -> Result<(), RuleError> {
    if !is_edition(id) || !crate::act24side::entered(state) {
        return Ok(());
    }
    let Some((group, missions)) = activity_missions(pkg, id) else {
        return Ok(());
    };
    for mission in &missions {
        if activity_reward_window_open(state, pkg, now, mission, &group) {
            update_mission(state, pkg, mission, None)?;
        }
    }
    Ok(())
}

pub(crate) fn record_act24side_battle(
    state: &mut PlayerState,
    pkg: &Package,
    battle: &MissionBattle<'_>,
) -> Result<(), RuleError> {
    if !is_edition(battle.id) || !crate::act24side::entered(state) {
        return Ok(());
    }
    // 以开战时的期次计算活动战报，结算发生在关卡关闭边界之后仍算同一期。
    let Some(activity) = pkg.record(ACTIVITY_TABLE, "BasicInfo", battle.id) else {
        return Ok(());
    };
    let (Some(start), Some(end)) = (activity.i64("StartTime"), activity.i64("EndTime")) else {
        return Ok(());
    };
    if !(start..=end).contains(&battle.started) {
        return Ok(());
    }
    let Some((group, missions)) = activity_missions(pkg, battle.id) else {
        return Ok(());
    };
    if group_unlocked(state, &group) {
        for mission in &missions {
            update_mission(state, pkg, mission, Some(battle))?;
        }
    }
    Ok(())
}

pub(super) fn update_mission(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
    battle: Option<&MissionBattle<'_>>,
) -> Result<bool, RuleError> {
    if state_of(state, &meta.ty, &meta.id) == MISSION_STATE_CLAIMED
        || !conditions_met(state, pkg, meta)
    {
        return Ok(false);
    }
    let saved = progress_of(state, meta)
        .first()
        .map_or(0, |(_, value)| (*value).max(0));
    let (target, value) = match (meta.template.as_str(), param_at(meta, 0)) {
        ("CompleteAnyStage", "0") => (target_of(meta), saved.max(evaluate_value(state, pkg, meta))),
        ("CompleteStageAct", "1") => {
            let passed = battle.is_some_and(|battle| {
                stage_matches(param_at(meta, 1), battle.stage)
                    && battle.rank >= int_or(param_at(meta, 3), 2)
            });
            (target_of(meta), saved.saturating_add(i64::from(passed)))
        }
        ("ActivityCoinGain", "0") if param_at(meta, 1) == meta.mission_group => {
            let material = param_at(meta, 3);
            let gained = state
                .get_i64(&[
                    "dnExt",
                    "act24side",
                    &meta.mission_group,
                    "gained",
                    material,
                ])
                .unwrap_or_default();
            (int_or(param_at(meta, 2), 0), saved.max(gained))
        }
        ("CompleteStageCondition", "8") => {
            let reached = battle.is_some_and(|battle| {
                if battle.rank < int_or(param_at(meta, 1), 2) || battle.stage != param_at(meta, 2) {
                    return false;
                }
                let threshold = int_or(param_at(meta, 5), 0);
                threshold > 0
                    && single_enemy_count(battle, param_at(meta, 3), param_at(meta, 4)) >= threshold
            });
            (1, saved.max(i64::from(reached)))
        }
        ("StageWithCondition", "4") => {
            let count = battle
                .filter(|battle| battle.rank >= 2 && stage_matches(param_at(meta, 1), battle.stage))
                .map_or(0, |battle| {
                    simple_count(battle.extra_info, param_at(meta, 2))
                });
            (int_or(param_at(meta, 3), 0), saved.saturating_add(count))
        }
        _ => return Ok(false),
    };
    if target <= 0 {
        return Ok(false);
    }
    write_node(state, meta, MISSION_STATE_ACTIVE, target, value)
}

fn stage_matches(stages: &str, stage: &str) -> bool {
    stages.split('^').any(|id| id == stage)
}

fn count(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|number| *number >= 0)
}

fn simple_count(extra: &Value, event: &str) -> i64 {
    extra
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(key, value)| {
            let (_, stat) = key.strip_prefix("SIMPLE,")?.split_once(',')?;
            if stat != event {
                return None;
            }
            count(value)
        })
        .fold(0, i64::saturating_add)
}

fn single_enemy_count(battle: &MissionBattle<'_>, enemy: &str, event: &str) -> i64 {
    if let Some(value) = battle.extra_info.get(format!("SIMPLE,{enemy},{event}")) {
        return count(value).unwrap_or_default();
    }
    if event != "killed" {
        return 0;
    }
    // 旧战报可能只有敌人击杀计数。当前客户端发送专用的 killed 事件。
    battle
        .enemy_stats
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let key = entry.get("Key")?;
            if key["enemyId"].as_str() != Some(enemy)
                || !matches!(key["counterType"].as_str(), Some("HP_ZERO" | "FALLDOWN"))
                || key["isInvalidKilled"].as_bool() == Some(true)
                || count(&key["isInvalidKilled"]).unwrap_or_default() != 0
            {
                return None;
            }
            count(&entry["Value"])
        })
        .fold(0, i64::saturating_add)
}
