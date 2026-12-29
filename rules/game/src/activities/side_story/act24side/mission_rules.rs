use dtnext_rules_core::prelude::*;
use crate::activities::missions::*;
use crate::act24side::{COLLAB_SEQUEL, MissionBattle};

pub(crate) fn is_edition(id: &str) -> bool {
    matches!(id, "act24side" | "act24sre" | COLLAB_SEQUEL)
}

pub(crate) fn refresh_act24side_missions(
    state: &mut PlayerState,
    pkg: &Package,
    id: &str,
    now: i64,
) -> RuleResult {
    if !is_edition(id) || !crate::act24side::entered(state) {
        return Ok(());
    }
    stage::records::refresh_rewarding(state, pkg, now, id, |state, meta| update_mission(state, pkg, meta, None))
}

pub(crate) fn record_act24side_battle(
    state: &mut PlayerState,
    pkg: &Package,
    battle: &MissionBattle<'_>,
) -> RuleResult {
    if !is_edition(battle.id) || !crate::act24side::entered(state) {
        return Ok(());
    }
    // 以开战时的期次计算活动战报，结算发生在关卡关闭边界之后仍算同一期。
    if !crate::activities::shared::window::ActivityPeriod::Play.is_open(pkg, battle.id, battle.started) {
        return Ok(());
    }
    for meta in &unlocked_missions(state, pkg, battle.id) {
        update_mission(state, pkg, meta, Some(battle))?;
    }
    Ok(())
}

pub(crate) fn update_mission(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
    battle: Option<&MissionBattle<'_>>,
) -> RuleResult<bool> {
    if !mission_active(state, pkg, meta) {
        return Ok(false);
    }
    let saved = saved_value(state, meta).max(0);
    let (target, value) = match (meta.template.as_str(), param_at(meta, 0)) {
        ("ActivityCoinGain", "0") if param_at(meta, 1) == meta.mission_group => {
            let gained = state.get_i64_or_zero(&[
                "dnExt", "act24side", &meta.mission_group, "gained", param_at(meta, 3),
            ]);
            (int_or(param_at(meta, 2), 0), saved.max(gained))
        }
        ("CompleteStageCondition", "8") => {
            let reached = battle.is_some_and(|battle| {
                stage::records::battle_threshold(meta, battle.stage, battle.rank, battle.extra_info, battle.enemy_stats)
            });
            (1, saved.max(i64::from(reached)))
        }
        ("PassActStageAndTargetSimple", "0") if param_at(meta, 1) == COLLAB_SEQUEL => {
            pass_stages_and_ride(state, meta, battle)?
        }
        ("StageWithCondition", "0") if meta.mission_group == COLLAB_SEQUEL => {
            let killed = accumulated(meta, battle, |battle| {
                dtnext_rules_core::battle_stats::enemy_total(
                    battle.enemy_stats, "killed", |id| id == param_at(meta, 2),
                )
            });
            (int_or(param_at(meta, 3), 0), saved.saturating_add(killed))
        }
        ("StageWithCondition", "3") if meta.mission_group == COLLAB_SEQUEL => {
            let count = accumulated(meta, battle, |battle| {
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
            let count = accumulated(meta, battle, |battle| {
                dtnext_rules_core::battle_stats::extra_total(battle.extra_info, param_at(meta, 2))
                    .unwrap_or_default()
            });
            (int_or(param_at(meta, 3), 0), saved.saturating_add(count))
        }
        _ => {
            let clear = battle.map(|battle| (battle.stage, battle.rank, battle.runs));
            let value = some_or!(edition_progress(state, meta, saved, clear), return Ok(false));
            (target_of(meta), value)
        }
    };
    if target <= 0 {
        return Ok(false);
    }
    set_node(state, meta, MISSION_STATE_ACTIVE, target, value)
}

fn pass_stages_and_ride(
    state: &mut PlayerState,
    meta: &MissionDef,
    battle: Option<&MissionBattle<'_>>,
) -> RuleResult<(i64, i64)> {
    let mut target = 0;
    let mut value = 0;
    for stage in param_at(meta, 2)
        .split(';')
        .filter(|stage| !stage.is_empty())
    {
        target += 1;
        let passed = stage_cleared(state, stage)
            || battle.is_some_and(|battle| battle.stage == stage && rank_passed(battle.rank));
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
        let mut recorded = state.get_i64_or_zero(&path) > 0;
        if !recorded
            && battle.is_some_and(|battle| {
                rank_passed(battle.rank)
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

fn accumulated(
    meta: &MissionDef,
    battle: Option<&MissionBattle<'_>>,
    per_run: impl FnOnce(&MissionBattle<'_>) -> i64,
) -> i64 {
    battle
        .filter(|battle| rank_passed(battle.rank) && stage::clear::stage_matches(meta, battle.stage))
        .map_or(0, |battle| per_run(battle).saturating_mul(battle.runs))
}
