//! 战斗与剧情通关后，先推进主线推荐指针，再按活动期次补建后继关卡。

use dtnext_data::Package;
use dtnext_rules_core::stage::{stage_conditions_satisfied, UnlockIndex, DUNGEON};
use dtnext_state::PlayerState;
use serde_json::Value;

use crate::activities::shared::stages::{resolve_stage_at, scan_unlock_chain, stage_not_open_yet};
use crate::activity_checkin::year5;
use crate::RuleError;

pub(super) fn on_stage_clear(
    state: &mut PlayerState,
    package: &Package,
    stage_id: &str,
    rank: i64,
    now: i64,
) -> Result<Vec<String>, RuleError> {
    advance_main_stage_progress(state, package, now, stage_id)?;
    scan_unlock_chain(state, package, stage_id, rank, now)
}

/// 在真实通关状态写入后推进主线推荐指针；与关卡补建分开，避免「下关已存在」或
/// 「本关没有 UnlockCondition 反向边」阻断指针推进。训练/剧情也按正 SlProgress 参与。
///
/// 只采用官方连续序号 r+1 的唯一候选：缺号不跨越、重复不猜选；未知旧指针与更靠后的
/// 已有指针原样保留。候选还必须满足前置和开放窗口，零序号难度分支不映射到普通关。
fn advance_main_stage_progress(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
) -> Result<bool, RuleError> {
    if state
        .get_i64(&[DUNGEON, "stages", stage_id, "state"])
        .unwrap_or(0)
        < 2
    {
        return Ok(false);
    }
    if year5::chapter_stage(package, stage_id)
        && year5::active(package, now)
        && state
            .get_i64(&[DUNGEON, "stages", year5::PERMANENT_ENTRY, "state"])
            .unwrap_or(0)
            < 2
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
