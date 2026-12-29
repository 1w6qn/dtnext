pub(crate) use dtnext_rules_core::activity::main_entry_cleared as unlocked;
use dtnext_rules_core::prelude::*;
use crate::activities::missions::*;
use crate::act11d0::{active_id, edition_at};

pub(crate) struct WolumondeBattle<'a> {
    pub stage: &'a str,
    pub rank: i64,
    pub kills: i64,
    pub runs: i64,
    pub squad_size: usize,
    pub enemy_stats: &'a Value,
    pub extra_info: &'a Value,
}

fn event_target(meta: &MissionDef) -> i64 {
    match meta.template.as_str() {
        "EnemyKill" => meta
            .param
            .last()
            .and_then(|target| target.parse().ok())
            .unwrap_or(1),
        "StageWithEnemyKill" => param_at(meta, 1).parse().unwrap_or(1),
        "CompleteStageAct" | "CompleteStage" => param_at(meta, 2).parse().unwrap_or(1),
        _ => 1,
    }
}

pub(crate) fn inherited_diary(meta: &MissionDef) -> Option<String> {
    let number = meta.id.strip_prefix("5sreActivity_s")?;
    Some(format!("11D0Activity_s{number}"))
}

fn progress_value(state: &mut PlayerState, id: &str) -> i64 {
    saved_value_at(state, ACTIVITY_MISSION_TYPE, id).max(0)
}

pub fn refresh_wolumonde(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
    let id = some_or!(edition_at(pkg, now, true), return Ok(()));
    if !unlocked(state) {
        return Ok(());
    }
    crate::act11d0::seed_stage_entries(state, pkg, now)?;
    for meta in activity_definitions(pkg, id, false) {
        let status = state_of(state, ACTIVITY_MISSION_TYPE, &meta.id);
        if status == MISSION_STATE_CLAIMED {
            continue;
        }
        let target = event_target(&meta).max(1);
        let mut value = progress_value(state, &meta.id);
        let mut next_status = MISSION_STATE_ACTIVE;
        if let Some(original) = inherited_diary(&meta) {
            if state_of(state, ACTIVITY_MISSION_TYPE, &original) == MISSION_STATE_CLAIMED {
                next_status = MISSION_STATE_CLAIMED;
                value = target;
            } else {
                value = value.max(progress_value(state, &original));
            }
        }
        set_node(state, &meta, next_status, target, value)?;
    }
    Ok(())
}

fn increment(meta: &MissionDef, battle: &WolumondeBattle<'_>) -> i64 {
    let param_num = |index| param_at(meta, index).parse::<i64>().ok();
    match (meta.template.as_str(), param_at(meta, 0)) {
        ("CompleteAnyStage", "0") | ("CompleteStageAct", "1") => i64::from(
            param_at(meta, 1) == battle.stage && stage::clear::meets_rank(meta, battle.rank),
        ),
        ("CompleteStage", "0") => i64::from(param_at(meta, 1) == battle.stage && rank_passed(battle.rank)),
        ("EnemyKill", "0")
            if meta.param.len() == 2 || stage::clear::stage_matches(meta, battle.stage) =>
        {
            battle.kills
        }
        ("StageWithEnemyKill", "2") => dtnext_rules_core::battle_stats::enemy_total(
            battle.enemy_stats, "killed", |id| param_at(meta, 2).split('^').any(|enemy| enemy == id),
        ),
        ("CompleteStageCondition", condition)
            if param_at(meta, 2) == battle.stage
                && param_num(1).is_some_and(|rank| battle.rank >= rank) =>
        {
            match condition {
                "5" => i64::from(param_num(3).is_some_and(|max| battle.squad_size as i64 <= max)),
                "6" | "7" => i64::from(param_num(4).is_some_and(|max| {
                    crate::act11d0::tower_captures(battle.extra_info, param_at(meta, 3))
                        .is_some_and(|towers| {
                            towers
                                .values()
                                .map(|capture| {
                                    if condition == "7" {
                                        capture.enemy
                                    } else {
                                        capture.ally
                                    }
                                })
                                .fold(0, i64::saturating_add)
                                <= max
                        })
                })),
                _ => 0,
            }
        }
        _ => 0,
    }
}

pub(crate) fn record_wolumonde_battle(
    state: &mut PlayerState,
    pkg: &Package,
    started_at: i64,
    battle: &WolumondeBattle<'_>,
) -> RuleResult {
    let id = some_or!(active_id(pkg, started_at), return Ok(()));
    if !unlocked(state) {
        return Ok(());
    }
    for meta in activity_definitions(pkg, id, false) {
        if state_of(state, ACTIVITY_MISSION_TYPE, &meta.id) == MISSION_STATE_CLAIMED {
            continue;
        }
        if inherited_diary(&meta).is_some_and(|original| {
            state_of(state, ACTIVITY_MISSION_TYPE, &original) == MISSION_STATE_CLAIMED
        }) {
            continue;
        }
        let amount = increment(&meta, battle).saturating_mul(battle.runs);
        if amount <= 0 {
            continue;
        }
        let target = event_target(&meta).max(1);
        let prior = progress_value(state, &meta.id).max(
            inherited_diary(&meta)
                .as_deref()
                .map(|original| progress_value(state, original))
                .unwrap_or(0),
        );
        let value = prior.saturating_add(amount).min(target);
        set_node(state, &meta, MISSION_STATE_ACTIVE, target, value)?;
    }
    Ok(())
}
