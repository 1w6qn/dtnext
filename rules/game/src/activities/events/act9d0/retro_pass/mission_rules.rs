use dtnext_rules_core::prelude::*;
use std::sync::OnceLock;
use crate::activities::missions::*;
use crate::act9d0 as event;

type MissionGroup = (GroupDef, Vec<MissionDef>);
struct EditionMissions(HashMap<String, OnceLock<Option<MissionGroup>>>);

pub fn refresh_act9d0_missions(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<usize> {
    let mut touched = 0;
    for id in event::active_ids(pkg, now, true).filter(|id| !event::custom_edition(id)) {
        touched += update_group(state, pkg, id, event::playing(pkg, id, now), None)?;
    }
    Ok(touched)
}

pub fn record_act9d0_battle(
    state: &mut PlayerState,
    pkg: &Package,
    started_at: i64,
    ctx: &BattleMissionCtx,
    _extra_info: &Value,
    _enemy_stats: &Value,
) -> RuleResult<usize> {
    if ctx.is_practice || !matches!(ctx.complete_state, 2 | 3) {
        return Ok(0);
    }
    let Some(id) = event::edition_for_stage(pkg, &ctx.stage_id, started_at)
        .filter(|id| !event::custom_edition(id))
    else {
        return Ok(0);
    };
    update_group(state, pkg, id, true, Some(ctx))
}

fn update_group(
    state: &mut PlayerState,
    pkg: &Package,
    id: &str,
    playing: bool,
    battle: Option<&BattleMissionCtx>,
) -> RuleResult<usize> {
    if !event::entered(state) {
        return Ok(0);
    }
    let index = pkg.cached_projection(|| {
        EditionMissions(
            event::editions(pkg).map(|(id, _)| (id.to_owned(), OnceLock::new())).collect(),
        )
    });
    let Some((group, missions)) =
        index.0.get(id).and_then(|slot| slot.get_or_init(|| activity_missions(pkg, id)).as_ref())
    else {
        return Ok(0);
    };
    if !group_unlocked(state, group) {
        return Ok(0);
    }
    let mut touched = 0;
    for meta in missions {
        touched += usize::from(update_mission(state, pkg, meta, playing, battle)?);
    }
    Ok(touched)
}

pub(crate) fn update_mission(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
    playing: bool,
    battle: Option<&BattleMissionCtx>,
) -> RuleResult<bool> {
    let Some(known) = open_binary_progress(state, pkg, meta) else {
        return Ok(false);
    };
    let saved = known.unwrap_or_else(|| saved_value(state, meta).max(0));
    let matching_battle = battle.filter(|ctx| stage::clear::stage_matches(meta, &ctx.stage_id));
    let number = |index| param_at(meta, index).parse::<i64>().ok();
    let (target, value) = match (meta.template.as_str(), param_at(meta, 0)) {
        ("CompleteAnyStage", "0") => {
            // 存档只记录最高评价。兑换期保留已经记录的任务进度。
            if known == Some(1) {
                return Ok(false);
            }
            let cleared = if battle.is_some() {
                matching_battle.is_some_and(|ctx| stage::clear::meets_rank(meta, ctx.complete_state))
            } else {
                playing && stage_progress(state, meta) > 0
            };
            (Some(1), saved.max(i64::from(cleared)))
        }
        ("CompleteStageAct", "0") => (
            number(2),
            saved.saturating_add(matching_battle
                .filter(|ctx| rank_passed(ctx.complete_state))
                .map_or(0, BattleMissionCtx::runs)),
        ),
        ("CompleteStageAct", "1") => {
            // 复刻继承关卡存档，但这些任务要求本期重新通关。
            let cleared = matching_battle.is_some_and(|ctx| stage::clear::meets_rank(meta, ctx.complete_state));
            (number(2), saved.saturating_add(i64::from(cleared)))
        }
        ("EnemyKill", "0") => (
            number(2),
            saved.saturating_add(matching_battle.map_or(0, BattleMissionCtx::total_kills)),
        ),
        _ => return Ok(false),
    };
    let target = some_or!(target.filter(|&target| target > 0), return Ok(false));
    if target == 1 && known == Some(value) {
        return Ok(false);
    }
    set_node(state, meta, MISSION_STATE_ACTIVE, target, value)
}

pub(crate) fn claim_open(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
) -> bool {
    event::rewarding(pkg, activity_id, now) && event::entered(state)
}
