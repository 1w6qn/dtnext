//! 勋章：领取奖励（/medal/rewardMedal）与自定义展示布局（/medal/setCustomData）。
//!
//! 领取门槛与参考实现一致（medal.ts rewardMedal）：
//! - 未获得（medal.medals 里没有该章）→ 不发；
//! - 已领取（rts != -1）→ 不发；
//! - 完成判定：fts > 0 或 val[0] 进度达标（val[0][0] >= val[0][1]）；
//! - 奖励组按 GroupId 精确匹配，领取后写 rts=now（幂等）；成功领取时由调用方
//!   随响应下发 pushMessage medalFinish（对齐官方信封的通用推送，见 medal.ts rewardMedal）。
//!
//! 新请求的自定义布局只接受 `{ layout: [{id, pos:[u,v]}...] }`：
//! 坐标是两个 Int32，id 不重复，最多 40 枚。旧入口保留历史 WAL 的宽度解释。
//! 客户端可能把布局二次序列化成字符串，
//! 先按 JSON 解析；其余输入退化为 `{ layout: [] }`，避免把字符串写进 C# 模型
//! （客户端会抛 "Could not cast or convert from System.String"）。

use std::collections::HashSet;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::grant::{grant_rewards, RewardBundle};
use crate::{GrantedItem, RuleError};

pub const MEDAL_TABLE: &str = "medal_table";
pub const MEDAL_CONTAINER: &str = "MedalList";
pub const ITEM_TYPE_ENUM: &str = "enum__Torappu_ItemType";
pub const DEFAULT_CUSTOM_INDEX: &str = "1";
// 官方客户端 Torappu.UI.Medal.DIYConsts.MAX_DIY_MEDAL_COUNT。
const MAX_CUSTOM_MEDALS: usize = 40;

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
    match (
        first.first().and_then(Value::as_i64),
        first.get(1).and_then(Value::as_i64),
    ) {
        (Some(progress), Some(target)) => target > 0 && progress >= target,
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
    reward_medal_inner(state, package, now, medal_id, group, false)
}

/// 新请求及 v2 WAL 的原子领奖：选择券写入客户端可读取的数字实例，而非旧空键桶。
pub fn reward_medal_v2(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    medal_id: &str,
    group: &str,
) -> Result<MedalRewardOutcome, RuleError> {
    let mut staged = state.fork();
    let outcome = reward_medal_inner(&mut staged, package, now, medal_id, group, true)?;
    if outcome.finished {
        *state = staged;
    }
    Ok(outcome)
}

fn reward_medal_inner(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    medal_id: &str,
    group: &str,
    v2: bool,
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
    let items = if v2 {
        grant_medal_rewards_v2(state, package, now, &rewards)?
    } else {
        grant_rewards(state, Some(package), now, &rewards)?
    };
    state.set_i64(&["medal", "medals", medal_id, "rts"], now)?;
    // PlayerPerMedal.reward 记录已选择的奖励组；官服已领奖的公招章同时保留 rts 与 reward。
    state.set_value(&["medal", "medals", medal_id, "reward"], json!(group))?;
    Ok(MedalRewardOutcome {
        items,
        finished: true,
    })
}

fn grant_medal_rewards_v2(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    rewards: &[RewardBundle],
) -> Result<Vec<GrantedItem>, RuleError> {
    let mut items = Vec::new();
    for reward in rewards {
        if reward.item_type == "VOUCHER_PICK" {
            grant_permanent_voucher_v2(state, package, reward)?;
            crate::grant::merge_item(
                &mut items,
                GrantedItem {
                    id: reward.id.clone(),
                    count: reward.count,
                    ty: reward.item_type.clone(),
                },
            );
        } else if crate::item::is_consumable_type(&reward.item_type) {
            // 当前勋章表只有永久选择券；其它消耗品未核验期限时不能退回空实例键。
            return Err(RuleError::internal("勋章奖励消耗品缺少已核验的实例期限"));
        } else {
            crate::grant::merge_items(
                &mut items,
                grant_rewards(state, Some(package), now, std::slice::from_ref(reward))?,
            );
        }
    }
    Ok(items)
}

/// 官方导入档的同券实例为 `32:{ts:-1,count:0}`；仅对这个已核验的永久券沿用 -1。
/// 未知选择券不凭「缺少时限表项」推断永久，避免未来内容更新写错实例有效期。
fn grant_permanent_voucher_v2(
    state: &mut PlayerState,
    package: &Package,
    reward: &RewardBundle,
) -> Result<(), RuleError> {
    let item = reward.id.as_str();
    let item_type = package
        .record("item_table", "Items", item)
        .and_then(|row| row.i64("ItemType"))
        .and_then(|value| package.enum_name(ITEM_TYPE_ENUM, value));
    let timed_items = package
        .keys("item_table", "ItemTimeLimit")
        .ok_or_else(|| RuleError::internal("物品期限索引未加载"))?;
    if item != "voucher_recruitR5_pick2"
        || item_type != Some("VOUCHER_PICK")
        || package.record("item_table", "CharVoucherItems", item).is_none()
        || timed_items.iter().any(|id| id == item)
    {
        return Err(RuleError::internal("勋章选择券缺少已核验的永久期限定义"));
    }
    if reward.count <= 0 || reward.count > i64::from(i32::MAX) {
        return Err(RuleError::internal("勋章选择券奖励数量无效"));
    }
    let mut existing: Option<(i32, String)> = None;
    let mut seen = std::collections::BTreeSet::new();
    for key in state.object_keys(&["consumable", item]).unwrap_or_default() {
        let id = key
            .parse::<i32>()
            .map_err(|_| RuleError::internal("勋章选择券实例键不是有效 Int32"))?;
        if !seen.insert(id) {
            return Err(RuleError::internal("勋章选择券实例编号重复"));
        }
        if state.get_i64(&["consumable", item, &key, "ts"]) == Some(-1)
            && existing
                .as_ref()
                .map(|(previous, _)| id < *previous)
                .unwrap_or(true)
        {
            existing = Some((id, key));
        }
    }
    let key = if let Some((_, key)) = existing {
        key
    } else {
        let mut maximum = match crate::ext::ext_get(state, &["medal", "consumableCursorV2"]) {
            None => 0,
            Some(value) => value
                .as_i64()
                .filter(|id| *id >= 0 && *id <= i64::from(i32::MAX))
                .ok_or_else(|| RuleError::internal("勋章消耗品实例分配游标无效"))?,
        };
        for other_item in state.object_keys(&["consumable"]).unwrap_or_default() {
            for key in state
                .object_keys(&["consumable", &other_item])
                .unwrap_or_default()
            {
                let id = key
                    .parse::<i32>()
                    .map_err(|_| RuleError::internal("消耗品实例键不是有效 Int32"))?;
                maximum = maximum.max(i64::from(id));
            }
        }
        let id = maximum
            .checked_add(1)
            .filter(|id| *id <= i64::from(i32::MAX))
            .ok_or_else(|| RuleError::internal("消耗品 Int32 实例编号已用尽"))?;
        crate::ext::ext_set_i64(state, &["medal", "consumableCursorV2"], id)?;
        let key = id.to_string();
        state.set_value(&["consumable", item, &key], json!({ "ts": -1, "count": 0 }))?;
        key
    };
    let count = state
        .get_i64(&["consumable", item, &key, "count"])
        .ok_or_else(|| RuleError::internal("勋章选择券实例数量缺失或无效"))?;
    let next = count
        .checked_add(reward.count)
        .filter(|next| count >= 0 && *next <= i64::from(i32::MAX))
        .ok_or_else(|| RuleError::internal("勋章选择券实例数量溢出或无效"))?;
    state.set_i64(&["consumable", item, &key, "count"], next)?;
    Ok(())
}

/// 历史 WAL 的布局归一化：保留此前允许任意长度 Int32 坐标数组的解释。
pub fn normalize_custom_layout(raw: &Value) -> Value {
    normalize_custom_layout_inner(raw, false)
}

/// 新请求的布局归一化：限制为客户端的双轴坐标和唯一勋章集合。
pub fn normalize_custom_layout_v2(raw: &Value) -> Value {
    normalize_custom_layout_inner(raw, true)
}

fn normalize_custom_layout_inner(raw: &Value, v2: bool) -> Value {
    if let Some(layout) = shaped_layout(raw, v2) {
        return layout;
    }
    if let Value::String(text) = raw {
        if let Ok(parsed) = serde_json::from_str::<Value>(text) {
            if let Some(layout) = shaped_layout(&parsed, v2) {
                return layout;
            }
        }
    }
    json!({ "layout": [] })
}

fn shaped_layout(value: &Value, v2: bool) -> Option<Value> {
    let object = value.as_object()?;
    let layout = object.get("layout")?.as_array()?;
    if v2 && layout.len() > MAX_CUSTOM_MEDALS {
        return None;
    }
    // 客户端的布局模型是 Dictionary<string, HexPoint>，一枚章只占一个位置。
    let mut ids = HashSet::new();
    let valid = layout.iter().all(|item| {
        let Some(entry) = item.as_object() else {
            return false;
        };
        let Some(id) = entry.get("id").and_then(Value::as_str) else {
            return false;
        };
        if id.is_empty() || (v2 && !ids.insert(id)) {
            return false;
        }
        match entry.get("pos") {
            // 请求/存档虽声明 int[]，LoadDIYInfo 会直接读取 HexPoint 的双轴坐标。
            // 缺坐标会使客户端越界，浮点数和超出 Int32 的值也不可透传。
            Some(Value::Array(pos)) => {
                (!v2 || pos.len() == 2)
                    && pos.iter().all(|coordinate| {
                        coordinate
                            .as_i64()
                            .is_some_and(|value| i32::try_from(value).is_ok())
                    })
            }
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
    set_custom_data_inner(state, index, data, false)
}

/// 新请求和 v2 WAL 的布局写入；旧 WAL 继续调用 set_custom_data。
pub fn set_custom_data_v2(
    state: &mut PlayerState,
    index: Option<&str>,
    data: &Value,
) -> Result<bool, RuleError> {
    set_custom_data_inner(state, index, data, true)
}

fn set_custom_data_inner(
    state: &mut PlayerState,
    index: Option<&str>,
    data: &Value,
    v2: bool,
) -> Result<bool, RuleError> {
    let index = index.unwrap_or(DEFAULT_CUSTOM_INDEX);
    if index.is_empty()
        || index.len() > 3
        || !index.chars().all(|c| c.is_ascii_digit())
        || index.starts_with('0')
    {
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
    customs.insert(index.to_string(), normalize_custom_layout_inner(data, v2));
    custom.insert("currentIndex".to_string(), json!(index));
    let changed = state.set_value(&["medal", "custom"], Value::Object(custom))?;
    Ok(changed)
}
