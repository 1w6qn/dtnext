//! 勋章：领取奖励（/medal/rewardMedal）与自定义展示布局（/medal/setCustomData）。
//!
//! 领取门槛与参考实现一致（medal.ts rewardMedal）：
//! - 未获得（medal.medals 里没有该章）→ 不发；
//! - 已领取（rts != -1）→ 不发；
//! - 完成判定：fts > 0 或 val[0] 进度达标（val[0][0] >= val[0][1]）；
//! - 奖励组按 GroupId 精确匹配，领取后写 rts=now（幂等）；成功领取时由调用方
//!   随响应下发 pushMessage medalFinish（对齐官方信封的通用推送，见 medal.ts rewardMedal）。
//!
//! 自定义布局按参考实现 save-health.normalizeMedalCustomLayout 归一化：只接受
//! `{ layout: [{id, pos:[number...]}...] }`；客户端可能把布局二次序列化成字符串，
//! 先按 JSON 解析；其余输入退化为 `{ layout: [] }`，避免把字符串写进 C# 模型
//! （客户端会抛 "Could not cast or convert from System.String"）。

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::grant::{grant_rewards, RewardBundle};
use crate::{GrantedItem, RuleError};

pub const MEDAL_TABLE: &str = "medal_table";
pub const MEDAL_CONTAINER: &str = "MedalList";
pub const ITEM_TYPE_ENUM: &str = "enum__Torappu_ItemType";
pub const DEFAULT_CUSTOM_INDEX: &str = "1";

/// 领取勋章奖励的结果：本次发放的物品 + 是否本次正式领取（用于推送 medalFinish）。
#[derive(Debug, Clone, Default)]
pub struct MedalRewardOutcome {
    pub items: Vec<GrantedItem>,
    pub finished: bool,
}

fn item_bundle(package: &Package, bundle: dtnext_data::Record<'_>) -> RewardBundle {
    let ty = bundle.i64("Type").unwrap_or(0);
    RewardBundle {
        id: bundle.str("Id").unwrap_or("").to_string(),
        count: bundle.i64("Count").unwrap_or(0),
        item_type: package
            .enum_name(ITEM_TYPE_ENUM, ty)
            .unwrap_or("MATERIAL")
            .to_string(),
    }
}

/// 勋章是否已完成（fts 已点亮或首条进度达标）。
fn medal_completed(entry: &Map<String, Value>) -> bool {
    let fts = entry.get("fts").and_then(Value::as_i64).unwrap_or(-1);
    if fts > 0 {
        return true;
    }
    let Some(Value::Array(val)) = entry.get("val") else {
        return false;
    };
    let Some(Value::Array(first)) = val.first() else {
        return false;
    };
    match (first.first().and_then(Value::as_i64), first.get(1).and_then(Value::as_i64)) {
        (Some(progress), Some(target)) => progress >= target,
        _ => false,
    }
}

/// 领取勋章奖励；返回本次发放的 items 与是否本次正式领取（未满足条件时为空、false）。
///
/// `finished=true` 表示 rts 已被写入（本次领取生效），调用方据此推送 medalFinish。
pub fn reward_medal(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    medal_id: &str,
    group: &str,
) -> Result<MedalRewardOutcome, RuleError> {
    let Some(Value::Object(entry)) = state.get(&["medal", "medals", medal_id]) else {
        return Ok(MedalRewardOutcome::default());
    };
    if entry.get("rts").and_then(Value::as_i64).unwrap_or(-1) != -1 {
        return Ok(MedalRewardOutcome::default());
    }
    if !medal_completed(&entry) {
        return Ok(MedalRewardOutcome::default());
    }
    let Some(record) = package.record(MEDAL_TABLE, MEDAL_CONTAINER, medal_id) else {
        return Ok(MedalRewardOutcome::default());
    };
    let Some(groups) = record.list("MedalRewardGroup") else {
        return Ok(MedalRewardOutcome::default());
    };
    let mut rewards: Vec<RewardBundle> = Vec::new();
    for index in 0..groups.len() {
        let Some(group_record) = groups.table(index) else {
            continue;
        };
        if group_record.str("GroupId") != Some(group) {
            continue;
        }
        let Some(items) = group_record.list("ItemList") else {
            continue;
        };
        for item_index in 0..items.len() {
            if let Some(bundle) = items.table(item_index) {
                rewards.push(item_bundle(package, bundle));
            }
        }
        break;
    }
    if rewards.is_empty() {
        return Ok(MedalRewardOutcome::default());
    }
    let items = grant_rewards(state, Some(package), now, &rewards)?;
    state.set_i64(&["medal", "medals", medal_id, "rts"], now)?;
    Ok(MedalRewardOutcome {
        items,
        finished: true,
    })
}

/// 归一化自定义布局（对齐参考实现 normalizeMedalCustomLayout）。
pub fn normalize_custom_layout(raw: &Value) -> Value {
    if let Some(layout) = shaped_layout(raw) {
        return layout;
    }
    if let Value::String(text) = raw {
        if let Ok(parsed) = serde_json::from_str::<Value>(text) {
            if let Some(layout) = shaped_layout(&parsed) {
                return layout;
            }
        }
    }
    json!({ "layout": [] })
}

fn shaped_layout(value: &Value) -> Option<Value> {
    let object = value.as_object()?;
    let layout = object.get("layout")?.as_array()?;
    let valid = layout.iter().all(|item| {
        let Some(entry) = item.as_object() else {
            return false;
        };
        let Some(id) = entry.get("id").and_then(Value::as_str) else {
            return false;
        };
        if id.is_empty() {
            return false;
        }
        match entry.get("pos") {
            Some(Value::Array(pos)) => pos.iter().all(Value::is_number),
            _ => false,
        }
    });
    if !valid {
        return None;
    }
    Some(json!({ "layout": layout.clone() }))
}

/// 设置自定义布局：写 medal.custom.currentIndex 与 customs[index]。
pub fn set_custom_data(
    state: &mut PlayerState,
    index: Option<&str>,
    data: &Value,
) -> Result<bool, RuleError> {
    let index = index.unwrap_or(DEFAULT_CUSTOM_INDEX);
    if index.is_empty() || index.len() > 3 || !index.chars().all(|c| c.is_ascii_digit()) || index.starts_with('0') {
        return Err(RuleError::bad_request("index 必须是 1..999 的整数串"));
    }
    let mut custom = match state.get(&["medal", "custom"]) {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    };
    let customs = custom
        .entry("customs".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if !customs.is_object() {
        *customs = Value::Object(Map::new());
    }
    let customs = customs.as_object_mut().expect("ensured object");
    customs.insert(index.to_string(), normalize_custom_layout(data));
    custom.insert("currentIndex".to_string(), json!(index));
    state.set_value(&["medal", "custom"], Value::Object(custom))?;
    Ok(true)
}
