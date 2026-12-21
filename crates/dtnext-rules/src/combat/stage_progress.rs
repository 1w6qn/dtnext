use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::stage_cleared;
use dtnext_rules_core::stage::{stage_conditions_satisfied, UnlockIndex};
use crate::activities::shared::stages::{resolve_stage_at, scan_unlock_chain, stage_not_open_yet};
use crate::activity_checkin::year5;

pub(super) fn on_stage_clear(
    state: &mut PlayerState,
    package: &Package,
    stage_id: &str,
    rank: i64,
    now: i64,
) -> RuleResult<Vec<String>> {
    advance_main_stage_progress(state, package, now, stage_id)?;
    scan_unlock_chain(state, package, stage_id, rank, now)
}

// 推进主线推荐与补建关卡分开，避免下关已存在或缺少反向边时停滞。SlProgress 必须唯一且连续。
fn advance_main_stage_progress(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
) -> RuleResult<bool> {
    if !stage_cleared(state, stage_id) {
        return Ok(false);
    }
    if year5::chapter_stage(package, stage_id)
        && year5::active(package, now)
        && !stage_cleared(state, year5::PERMANENT_ENTRY)
    {
        return Ok(false);
    }
    let index = UnlockIndex::load(package);
    let current = match state.get(&["status", "mainStageProgress"]) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(current)) => current,
        _ => return Ok(false),
    };
    let Some((next_stage, mut conditions)) = index.next_main_stage(stage_id, &current) else {
        return Ok(false);
    };
    let chapter_stage;
    if year5::chapter_stage(package, next_stage) {
        if !year5::chapter_ready(state, package, now) {
            return Ok(false);
        }
        let Some(stage) = resolve_stage_at(package, next_stage, now) else {
            return Ok(false);
        };
        chapter_stage = stage;
        conditions = &chapter_stage.unlock_conditions;
    }
    if !stage_conditions_satisfied(state, conditions)
        || stage_not_open_yet(package, next_stage, now)
        || !crate::mainss::player_stage_open(state, package, next_stage, now)
    {
        return Ok(false);
    }
    Ok(state.set_value(
        &["status", "mainStageProgress"],
        Value::String(next_stage.to_owned()),
    )?)
}
