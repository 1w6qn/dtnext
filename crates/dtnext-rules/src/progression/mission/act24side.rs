use super::*;
use crate::act24side::{COLLAB_SEQUEL, MissionBattle};

pub(super) fn is_edition(id: &str) -> bool {
    matches!(id, "act24side" | "act24sre" | COLLAB_SEQUEL)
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
                    && activity_battle_event_count(
                        battle.extra_info,
                        battle.enemy_stats,
                        param_at(meta, 3),
                        param_at(meta, 4),
                    ) >= threshold
            });
            (1, saved.max(i64::from(reached)))
        }
        ("PassActStageAndTargetSimple", "0") if param_at(meta, 1) == COLLAB_SEQUEL => {
            pass_stages_and_ride(state, meta, battle)?
        }
        ("StageWithCondition", "0") if meta.mission_group == COLLAB_SEQUEL => {
            let killed = qualifying_stage(meta, battle).map_or(0, |battle| {
                killed_count(battle.enemy_stats, param_at(meta, 2))
            });
            (int_or(param_at(meta, 3), 0), saved.saturating_add(killed))
        }
        ("StageWithCondition", "3") if meta.mission_group == COLLAB_SEQUEL => {
            let count = qualifying_stage(meta, battle).map_or(0, |battle| {
                activity_battle_event_count(
                    battle.extra_info,
                    battle.enemy_stats,
                    param_at(meta, 2),
                    param_at(meta, 3),
                )
            });
            (int_or(param_at(meta, 4), 0), saved.saturating_add(count))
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

fn pass_stages_and_ride(
    state: &mut PlayerState,
    meta: &MissionDef,
    battle: Option<&MissionBattle<'_>>,
) -> Result<(i64, i64), RuleError> {
    let mut target = 0;
    let mut value = 0;
    for stage in param_at(meta, 2)
        .split(';')
        .filter(|stage| !stage.is_empty())
    {
        target += 1;
        let passed = stage_state(state, stage) >= 2
            || battle.is_some_and(|battle| battle.stage == stage && battle.rank >= 2);
        value += i64::from(passed);
    }
    for unit in param_at(meta, 3).split(';').filter(|unit| !unit.is_empty()) {
        target += 1;
        // 同一种御龙只算一项，跨场次保存已经完成的种类。
        let path = [
            "dnExt",
            "act24side",
            &meta.mission_group,
            "missionRides",
            &meta.id,
            unit,
        ];
        let mut recorded = state.get_i64(&path).unwrap_or_default() > 0;
        if !recorded
            && battle.is_some_and(|battle| {
                battle.rank >= 2
                    && activity_battle_event_count(
                        battle.extra_info,
                        battle.enemy_stats,
                        unit,
                        param_at(meta, 4),
                    ) > 0
            })
        {
            state.set_i64(&path, 1)?;
            recorded = true;
        }
        value += i64::from(recorded);
    }
    Ok((target, value))
}

fn qualifying_stage<'a>(
    meta: &MissionDef,
    battle: Option<&'a MissionBattle<'a>>,
) -> Option<&'a MissionBattle<'a>> {
    battle.filter(|battle| battle.rank >= 2 && stage_matches(param_at(meta, 1), battle.stage))
}

fn killed_count(stats: &Value, enemy: &str) -> i64 {
    stats
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| {
            let key = &row["Key"];
            key["enemyId"].as_str() == Some(enemy)
                && key["counterType"].as_str() == Some("HP_ZERO")
                && key["isInvalidKilled"].as_bool() != Some(true)
                && count(&key["isInvalidKilled"]).unwrap_or_default() == 0
        })
        .filter_map(|row| count(&row["Value"]))
        .fold(0, i64::saturating_add)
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
