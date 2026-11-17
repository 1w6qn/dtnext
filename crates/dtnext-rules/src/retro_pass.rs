//! 复刻活动的回溯通关奖励入口；不是“通行证”奖励。
//!
//! 当前 PC 原生 Act9D0RetroPassRewardView 遍历 retro.rewardPerm 中的待领权限，
//! 再按 RetroActList.LinkedActId 匹配当前复刻活动。rewardPerm 不是已领奖列表。
//! 指定官方包未提供可执行的奖励数量及权益快照；有效请求明确报内部错误，
//! 不伪造成功、不扣除权限。证据见 run/client-service/retro-gap-2026-11-16/pass-findings.md。

use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::{GrantedItem, RuleError};

const ACTIVITY_TABLE: &str = "activity_table";
const ACTIVITY_CLASS: &str = "clz_Torappu_ActivityTable";

/// 校验原生入口的范围；尚无权威奖励源时保留权限并显式报告缺口。
///
/// 非法、无待领权限、尚未开放或领奖期已结束均为无副作用空奖励。
/// 此函数只读状态，没有任何资产、权限、delta 或版本写入。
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
    let value: serde_json::Value = serde_json::from_slice(&bytes)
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
    let Some(retro) = package.record("retro_table", "RetroActList", retro_id) else {
        return Ok(Vec::new());
    };
    let linked = retro.list("LinkedActId").is_some_and(|ids| {
        (0..ids.len()).any(|index| ids.str(index) == Some(activity_id))
    });
    if !linked {
        return Ok(Vec::new());
    }
    let Some(activity) = package.record(ACTIVITY_TABLE, "BasicInfo", activity_id) else {
        return Ok(Vec::new());
    };
    if !activity.bool("IsReplicate").unwrap_or(false)
        || activity
            .i64("Type")
            .and_then(|value| package.enum_name("enum__Torappu_ActivityType", value))
            != Some("TYPE_ACT9D0")
    {
        return Ok(Vec::new());
    }
    let native_detail = package
        .root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)
        .and_then(|root| root.table("Activity"))
        .and_then(|detail| detail.list("TypeAct9d0Data"))
        .is_some_and(|entries| {
            (0..entries.len()).any(|index| {
                entries
                    .table(index)
                    .is_some_and(|entry| entry.str("Key") == Some(activity_id))
            })
        });
    if !native_detail {
        return Ok(Vec::new());
    }
    let Some(start) = activity.i64("StartTime") else {
        return Ok(Vec::new());
    };
    let Some(end) = activity.i64("RewardEndTime") else {
        return Ok(Vec::new());
    };
    if start <= 0 || end < start || now < start || now > end {
        return Ok(Vec::new());
    }

    // DisplayDetailRewards 只有种类/物品 ID/展示概率/掉落类别，没有数量。
    // 不从展示条目猜 count=1，也不把 rewardPerm 当作已经领取而移除或追加。
    Err(RuleError::internal(format!(
        "retro pass reward unavailable for {retro_id}/{activity_id}: official reward source missing"
    )))
}
