//! 六星关卡词条与推演计分。
//!
//! 词条来自关卡自身 `AdvancedRuneIdList1/2`：两级各可选一个，保存为
//! `dungeon.sixStar.stages.<stageId>.tagSelected`；首次写入补 `tagFinish=0`。
//! 推演计分按官方口径：行动完成时每个词条等级给 1 分，重复作战只补尚未给出的
//! 等级；`tagFinish` 是累计等级（1/2），章节（里程碑组）之间互不继承。
//! 关卡与词条均以内容包为准，未知或跨关卡的词条整笔拒绝，不落部分状态。

use std::collections::BTreeSet;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::Value;

use crate::battle::{STAGE_TABLE, STAGES_CONTAINER};
use crate::grant::{grant_confirmed_bundle, merge_items, RewardBundle};
use crate::{GrantedItem, RuleError};

pub const DIFFICULTY_ENUM: &str = "enum__Torappu_LevelData_Difficulty";
pub const MILESTONE_CONTAINER: &str = "SixStarMilestoneInfo";
const REWARD_ENUM: &str = "enum__Torappu_SixStarMilestoneRewardType";

pub(crate) fn has_stage_access(
    state: &mut PlayerState,
    package: &Package,
    group: &str,
    stage: &str,
) -> bool {
    let required = package.record(STAGE_TABLE, MILESTONE_CONTAINER, group)
        .and_then(|row| row.list("MilestoneDataList"))
        .and_then(|list| {
            (0..list.len()).filter_map(|index| list.table(index))
                .find(|row| row.str("UnlockStageId") == Some(stage))
        })
        .and_then(|row| row.i64("NodePoint"));
    required.is_none_or(|points| {
        state.get_i64(&["dungeon", "sixStar", "groups", group, "point"]).unwrap_or(0) >= points
    })
}

fn rune_ids(record: dtnext_data::Record<'_>, field: &str) -> BTreeSet<String> {
    record
        .list(field)
        .map(|list| {
            (0..list.len())
                .filter_map(|index| list.str(index).map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// 找到关卡所属的里程碑组，返回 (groupId, 组记录)。
fn milestone_group<'a>(
    package: &'a Package,
    stage_id: &str,
) -> Option<(String, dtnext_data::Record<'a>)> {
    for key in package.keys(STAGE_TABLE, MILESTONE_CONTAINER)? {
        let Some(record) = package.record(STAGE_TABLE, MILESTONE_CONTAINER, &key) else {
            continue;
        };
        let Some(stages) = record.list("StageIdList") else {
            continue;
        };
        if (0..stages.len()).any(|index| stages.str(index) == Some(stage_id)) {
            return Some((key, record));
        }
    }
    None
}

/// 本次行动选择的词条对应到累计等级：任一二级词条 = 2，否则一级 = 1。
fn selected_level(record: dtnext_data::Record<'_>, selected: &[String]) -> i64 {
    let level1 = rune_ids(record, "AdvancedRuneIdList1");
    let level2 = rune_ids(record, "AdvancedRuneIdList2");
    let mut level = 0;
    for rune in selected {
        if level2.contains(rune) {
            return 2;
        }
        if level1.contains(rune) {
            level = 1;
        }
    }
    level
}

/// 推演动作必须属于同一关，且各级假设由低到高连续选择。
pub(crate) fn valid_simulation_selection(package: &Package, stage: &str, tags: &[String]) -> bool {
    let Some(record) = package.record(STAGE_TABLE, STAGES_CONTAINER, stage) else {
        return false;
    };
    if package.enum_name(DIFFICULTY_ENUM, record.i64("Difficulty").unwrap_or(0)) != Some("SIX_STAR")
        || milestone_group(package, stage).is_none()
    {
        return false;
    }
    let first = rune_ids(record, "AdvancedRuneIdList1");
    let second = rune_ids(record, "AdvancedRuneIdList2");
    let (mut n1, mut n2) = (0, 0);
    for tag in tags {
        match (first.contains(tag), second.contains(tag)) {
            (true, false) => n1 += 1,
            (false, true) => n2 += 1,
            _ => return false,
        }
    }
    n1 == 1 && n2 <= 1
}

pub(crate) fn simulation_score(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    complete_state: i64,
    tags: &[String],
) -> Result<Option<Value>, RuleError> {
    let Some((group, _)) = milestone_group(package, stage) else { return Ok(None); };
    let before = state.get_i64(&["dungeon", "sixStar", "groups", &group, "point"]).unwrap_or(0);
    let gain = accrue_six_star_point(state, package, stage, complete_state, false, tags)?;
    Ok(Some(serde_json::json!({
        "sixStar": {"groupId": group, "before": before, "after": before.saturating_add(gain)}
    })))
}

/// 保存六星关卡词条（`/quest/editStageSixStarTag`）。
pub fn edit_stage_six_star_tag(
    state: &mut PlayerState,
    package: &Package,
    stage_id: &str,
    selected: &[String],
) -> Result<(), RuleError> {
    let stage_id = stage_id.trim();
    if stage_id.is_empty() {
        return Err(RuleError::bad_request("缺少关卡 id"));
    }
    let Some(record) = package.record(STAGE_TABLE, STAGES_CONTAINER, stage_id) else {
        return Err(RuleError::bad_request("未知关卡"));
    };
    if package.enum_name(DIFFICULTY_ENUM, record.i64("Difficulty").unwrap_or(0)) != Some("SIX_STAR")
    {
        return Err(RuleError::bad_request("不是六星关卡"));
    }
    let level1 = rune_ids(record, "AdvancedRuneIdList1");
    let level2 = rune_ids(record, "AdvancedRuneIdList2");
    let mut seen = BTreeSet::new();
    let (mut picked1, mut picked2) = (0usize, 0usize);
    for rune in selected {
        if !seen.insert(rune.as_str()) {
            return Err(RuleError::bad_request("词条重复"));
        }
        if level1.contains(rune) {
            picked1 += 1;
            if picked1 > 1 {
                return Err(RuleError::bad_request("一级词条最多选择一个"));
            }
        } else if level2.contains(rune) {
            picked2 += 1;
            if picked2 > 1 {
                return Err(RuleError::bad_request("二级词条最多选择一个"));
            }
        } else {
            return Err(RuleError::bad_request("词条不属于该关卡"));
        }
    }

    let mut prepared = state.fork();
    if prepared
        .get(&["dungeon", "sixStar", "stages", stage_id, "tagFinish"])
        .is_none()
    {
        prepared.set_i64(&["dungeon", "sixStar", "stages", stage_id, "tagFinish"], 0)?;
    }
    prepared.set_value(
        &["dungeon", "sixStar", "stages", stage_id, "tagSelected"],
        Value::Array(selected.iter().cloned().map(Value::String).collect()),
    )?;
    *state = prepared;
    Ok(())
}

/// 行动完成后的推演计分；返回本次新给出的分数。
///
/// `selected` 是本次行动使用的词条（优先取开战凭证，缺失时回退存档
/// `tagSelected`）。只有非演习、三星完成（completeState >= 3）才计分；
/// 重复作战按 `tagFinish` 累计等级只补差额。
pub fn accrue_six_star_point(
    state: &mut PlayerState,
    package: &Package,
    stage_id: &str,
    complete_state: i64,
    is_practice: bool,
    selected: &[String],
) -> Result<i64, RuleError> {
    if is_practice || complete_state < 3 {
        return Ok(0);
    }
    let Some((group_id, group)) = milestone_group(package, stage_id) else {
        return Ok(0);
    };
    let Some(record) = package.record(STAGE_TABLE, STAGES_CONTAINER, stage_id) else {
        return Ok(0);
    };
    let target = selected_level(record, selected);
    let old = state
        .get_i64(&["dungeon", "sixStar", "stages", stage_id, "tagFinish"])
        .unwrap_or(0)
        .clamp(0, 2);
    let gain = target.saturating_sub(old);
    if gain <= 0 {
        return Ok(0);
    }
    let mut prepared = state.fork();
    prepared.set_i64(
        &["dungeon", "sixStar", "stages", stage_id, "tagFinish"],
        target,
    )?;
    let point_path = ["dungeon", "sixStar", "groups", group_id.as_str(), "point"];
    let point = prepared.get_i64(&point_path).unwrap_or(0).saturating_add(gain);
    prepared.set_i64(&point_path, point)?;
    if let Some(milestones) = group.list("MilestoneDataList") {
        for index in 0..milestones.len() {
            let Some(milestone) = milestones.table(index) else {
                continue;
            };
            let Some(id) = milestone.str("Id").filter(|id| !id.is_empty()) else {
                continue;
            };
            if milestone.i64("NodePoint").unwrap_or(0) > point {
                continue;
            }
            let state_path = [
                "dungeon",
                "sixStar",
                "groups",
                group_id.as_str(),
                "rewards",
                id,
                "state",
            ];
            if prepared.get_i64(&state_path).unwrap_or(0) < 1 {
                prepared.set_i64(&state_path, 1)?;
            }
        }
    }
    *state = prepared;
    Ok(gain)
}

/// 里程碑领奖（`/quest/confirmSixStarReward`）。
///
/// 点数达到 `NodePoint` 且尚未确认的档位置为 CONFIRMED：REWARD 档按
/// `RewardList` 发奖，UNLOCK_STAGE 档把 `UnlockStageId` 写入已解锁关卡。
/// 未知/未达标的 id 跳过；配置错误或未发货时，整条请求保留待领状态。
pub fn confirm_six_star_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    group_id: &str,
    reward_ids: &[String],
) -> Result<Vec<GrantedItem>, RuleError> {
    let group_id = group_id.trim();
    if group_id.is_empty() {
        return Err(RuleError::bad_request("缺少六星里程碑组"));
    }
    let Some(group) = package.record(STAGE_TABLE, MILESTONE_CONTAINER, group_id) else {
        return Ok(Vec::new());
    };
    let Some(milestones) = group.list("MilestoneDataList") else {
        return Ok(Vec::new());
    };
    let point = state
        .get_i64(&["dungeon", "sixStar", "groups", group_id, "point"])
        .unwrap_or(0);
    let mut prepared = state.fork();
    let mut items = Vec::new();
    let mut changed = false;
    let mut seen = BTreeSet::new();
    for reward_id in reward_ids {
        if reward_id.is_empty() || !seen.insert(reward_id.as_str()) {
            continue;
        }
        let mut found = None;
        for index in 0..milestones.len() {
            let Some(milestone) = milestones.table(index) else {
                continue;
            };
            if milestone.str("Id") == Some(reward_id.as_str()) {
                found = Some(milestone);
                break;
            }
        }
        let Some(milestone) = found else {
            continue;
        };
        let invalid = || RuleError::internal(format!("六星里程碑奖励定义无效: {reward_id}"));
        let needed = milestone.i64("NodePoint").unwrap_or(0);
        if needed < 0 {
            return Err(invalid());
        }
        if point < needed {
            continue;
        }
        let state_path = [
            "dungeon",
            "sixStar",
            "groups",
            group_id,
            "rewards",
            reward_id.as_str(),
            "state",
        ];
        if prepared.get_i64(&state_path).unwrap_or(0) >= 2 {
            continue;
        }
        match package.enum_name(REWARD_ENUM, milestone.i64("RewardType").unwrap_or(0)) {
            Some("REWARD") => {
                let list = milestone.list("RewardList").filter(|rows| !rows.is_empty())
                    .ok_or_else(invalid)?;
                for index in 0..list.len() {
                    let row = list.table(index).ok_or_else(invalid)?;
                    let id = row.str("Id").filter(|id| !id.trim().is_empty()).ok_or_else(invalid)?;
                    let count = row.i64("Count").filter(|count| *count > 0).ok_or_else(invalid)?;
                    let ty = row.i64("Type")
                        .and_then(|value| package.enum_name(crate::item::ITEM_TYPE_ENUM, value))
                        .filter(|ty| *ty != "NONE")
                        .ok_or_else(invalid)?;
                    let reward = RewardBundle::new(id, count, ty);
                    let granted = grant_confirmed_bundle(&mut prepared, Some(package), now, &reward)?
                        .ok_or_else(invalid)?;
                    merge_items(&mut items, granted);
                }
            }
            Some("UNLOCK_STAGE") => {
                let stage_id = milestone.str("UnlockStageId").filter(|id| {
                    !id.is_empty() && package.record(STAGE_TABLE, STAGES_CONTAINER, id).is_some()
                }).ok_or_else(invalid)?;
                if !prepared.contains(&["dungeon", "stages", stage_id]) {
                    prepared.seed_dungeon_stage(stage_id)?;
                }
            }
            _ => return Err(invalid()),
        }
        prepared.set_i64(&state_path, 2)?;
        changed = true;
    }
    if changed {
        *state = prepared;
    }
    Ok(items)
}
