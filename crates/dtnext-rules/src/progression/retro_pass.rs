//! 插曲首通后，由复刻活动补发未取得的活动限定首通奖励。

use dtnext_data::Package;
use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE};
use dtnext_rules_core::tables::{
    ACTIVITY_TABLE, RETRO_ACT_LIST, RETRO_ROOT_CLASS, RETRO_STAGE_LIST, RETRO_TABLE,
};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::act9d0;
use crate::{GrantedItem, RewardBundle, RuleError};

const HISTORY: &str = "act9d0Retro";

fn future_rerun(package: &Package, retro_id: &str, now: i64) -> bool {
    package
        .record(RETRO_TABLE, RETRO_ACT_LIST, retro_id)
        .and_then(|row| row.list("LinkedActId"))
        .is_some_and(|ids| {
            (0..ids.len()).filter_map(|i| ids.str(i)).any(|id| {
                act9d0::is_activity(package, id)
                    && package
                        .record(ACTIVITY_TABLE, "BasicInfo", id)
                        .is_some_and(|row| {
                            row.bool("IsReplicate") == Some(true)
                                && row.i64("StartTime").is_some_and(|start| start > now)
                        })
            })
        })
}

pub(crate) fn record_clear(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    started_at: i64,
) -> Result<(), RuleError> {
    if let Some(retro_id) = act9d0::retro_id(package, stage, started_at)
        .filter(|id| future_rerun(package, id, started_at))
    {
        state.set_i64(&["dnExt", HISTORY, "stages", retro_id, stage], started_at)?;
    }
    Ok(())
}

pub(crate) fn refresh_permissions(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let Some(root) = package.root_record(RETRO_TABLE, RETRO_ROOT_CLASS) else {
        return Ok(());
    };
    let tracked = state.get(&["dnExt", HISTORY, "stages"]);
    let Some(tracked) = tracked.as_ref().and_then(Value::as_object) else {
        return Ok(());
    };
    let mut additions = Vec::new();
    for (retro_id, retro) in crate::activities::shared::tables::dictionary(root, "RetroActList") {
        if !tracked.contains_key(retro_id) {
            continue;
        }
        let Some(ids) = retro.list("LinkedActId") else {
            continue;
        };
        for id in (0..ids.len()).filter_map(|i| ids.str(i)) {
            if !act9d0::is_activity(package, id)
                || !act9d0::rewarding(package, id, now)
                || !package
                    .record(ACTIVITY_TABLE, "BasicInfo", id)
                    .is_some_and(|row| row.bool("IsReplicate") == Some(true))
                || state.get_i64(&["dnExt", HISTORY, "claimed", id]).is_some()
            {
                continue;
            }
            if tracked[retro_id].as_object().is_some_and(|stages| {
                stages
                    .keys()
                    .any(|stage| act9d0::first_coin_count(id, stage).is_some())
            }) {
                additions.push(retro_id);
            }
        }
    }
    if additions.is_empty() {
        return Ok(());
    }
    let mut permissions = match state.get(&["retro", "rewardPerm"]) {
        Some(Value::Array(ids)) if ids.iter().all(Value::is_string) => ids,
        None => Vec::new(),
        _ => return Err(RuleError::internal("retro.rewardPerm 必须是回溯 ID 列表")),
    };
    for id in additions {
        if !permissions.iter().any(|value| value.as_str() == Some(id)) {
            permissions.push(json!(id));
        }
    }
    state.set_value(&["retro", "rewardPerm"], Value::Array(permissions))?;
    Ok(())
}

/// 有效权限需有逐关首通来源记录，发奖与消费权限在同一候选状态完成。
pub fn retro_pass_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    retro_id: &str,
    activity_id: &str,
) -> Result<Vec<GrantedItem>, RuleError> {
    if retro_id.is_empty() || activity_id.is_empty() {
        return Ok(Vec::new());
    }
    // get() 的对象解析失败可能消费坏分区原始缓冲；只读复制原字节后校验。
    let mut bytes = Vec::new();
    if !state.append_partition_json("retro", &mut bytes) {
        return Ok(Vec::new());
    }
    let value: serde_json::Value = dtnext_json::from_slice(&bytes)
        .map_err(|_| RuleError::internal("retro partition JSON is malformed"))?;
    let object = value
        .as_object()
        .ok_or_else(|| RuleError::internal("retro partition root must be an object"))?;
    let Some(permissions) = object.get("rewardPerm") else {
        return Ok(Vec::new());
    };
    let permissions = permissions
        .as_array()
        .ok_or_else(|| RuleError::internal("retro.rewardPerm must be a string array"))?;
    if permissions.iter().any(|value| !value.is_string()) {
        return Err(RuleError::internal(
            "retro.rewardPerm must contain only strings",
        ));
    }
    let permitted = permissions
        .iter()
        .any(|value| value.as_str() == Some(retro_id));
    if !permitted {
        return Ok(Vec::new());
    }
    let Some(retro) = package.record(RETRO_TABLE, RETRO_ACT_LIST, retro_id) else {
        return Ok(Vec::new());
    };
    let linked = retro
        .list("LinkedActId")
        .is_some_and(|ids| (0..ids.len()).any(|index| ids.str(index) == Some(activity_id)));
    if !linked {
        return Ok(Vec::new());
    }
    let Some(activity) = package.record(ACTIVITY_TABLE, "BasicInfo", activity_id) else {
        return Ok(Vec::new());
    };
    if activity.bool("IsReplicate") != Some(true)
        || !act9d0::is_activity(package, activity_id)
        || !act9d0::rewarding(package, activity_id, now)
    {
        return Ok(Vec::new());
    }
    if state
        .get_i64(&["dnExt", HISTORY, "claimed", activity_id])
        .is_some()
    {
        return Ok(Vec::new());
    }
    let unavailable = || {
        RuleError::internal(format!(
            "回溯补领奖励缺少首通来源或数量：{retro_id}/{activity_id}"
        ))
    };
    let start = activity.i64("StartTime").ok_or_else(unavailable)?;
    let coin = act9d0::token(package, activity_id).ok_or_else(unavailable)?;
    let stages = state
        .get(&["dnExt", HISTORY, "stages", retro_id])
        .ok_or_else(unavailable)?;
    let stages = stages.as_object().ok_or_else(unavailable)?;
    let mut bundles = Vec::new();
    let mut total = 0i64;
    for (stage, ts) in stages {
        let ts = ts
            .as_i64()
            .filter(|&ts| ts < start)
            .ok_or_else(unavailable)?;
        if act9d0::retro_id(package, stage, ts) != Some(retro_id) {
            return Err(unavailable());
        }
        if let Some(count) = act9d0::first_coin_count(activity_id, stage) {
            total = total.checked_add(count).ok_or_else(unavailable)?;
            let furniture =
                supplemental_furniture(package, activity_id, stage).ok_or_else(unavailable)?;
            bundles.extend(furniture.into_iter().map(|id| RewardBundle::new(id, 1, "FURN")));
        } else if stage_displays_coin(package, stage, coin) {
            return Err(unavailable());
        }
    }
    if total == 0 {
        return Err(unavailable());
    }
    bundles.push(RewardBundle::new(coin, total, "ACTIVITY_ITEM"));

    let mut draft = state.fork();
    let items = crate::grant::grant_rewards(&mut draft, Some(package), now, &bundles)?;
    if items.len() != bundles.len() {
        return Err(unavailable());
    }
    let remaining = permissions
        .iter()
        .filter(|item| item.as_str() != Some(retro_id))
        .cloned()
        .collect();
    draft.set_value(&["retro", "rewardPerm"], Value::Array(remaining))?;
    draft.set_i64(&["dnExt", HISTORY, "claimed", activity_id], now)?;
    *state = draft;
    Ok(items)
}

fn stage_displays_coin(package: &Package, stage: &str, coin: &str) -> bool {
    package
        .record(STAGE_TABLE, STAGES_CONTAINER, stage)
        .and_then(|row| row.table("StageDropInfo"))
        .and_then(|row| row.list("DisplayDetailRewards"))
        .is_some_and(|rows| {
            (0..rows.len())
                .filter_map(|i| rows.table(i))
                .any(|row| row.i64("DropType") == Some(8) && row.str("Id") == Some(coin))
        })
}

// The live and archived stage records independently declare their first-clear furniture.
// As in normal first-clear settlement, one unambiguous furniture card is one item.
fn first_clear_furniture<'a>(
    package: &Package,
    stage: dtnext_data::Record<'a>,
) -> Option<std::collections::BTreeSet<&'a str>> {
    let rewards = stage.table("StageDropInfo")?.list("DisplayDetailRewards")?;
    let mut furniture = std::collections::BTreeSet::new();
    for i in 0..rewards.len() {
        let reward = rewards.table(i)?;
        let drop = package.enum_name(
            "enum__Torappu_StageDropType",
            reward.i64("DropType").unwrap_or(0),
        )?;
        if !matches!(drop, "ONCE" | "COMPLETE") {
            continue;
        }
        if package.enum_name(ITEM_TYPE_ENUM, reward.i64("Type")?)? == "FURN" {
            let id = reward.str("Id").filter(|id| !id.is_empty())?;
            if !furniture.insert(id) {
                return None;
            }
        }
    }
    Some(furniture)
}

fn supplemental_furniture<'a>(
    package: &'a Package,
    activity_id: &str,
    stage: &str,
) -> Option<Vec<&'a str>> {
    let live = package.record(STAGE_TABLE, STAGES_CONTAINER, stage)?;
    let live_zone = live.str("ZoneId")?;
    let edition = act9d0::detail(package, activity_id)?;
    if !crate::activities::shared::tables::dictionary(edition, "ZoneDescList")
        .any(|(id, _)| id == live_zone)
    {
        return None;
    }
    let archived = package.record(RETRO_TABLE, RETRO_STAGE_LIST, stage)?;
    let live = first_clear_furniture(package, live)?;
    let archived = first_clear_furniture(package, archived)?;
    Some(live.difference(&archived).copied().collect())
}
