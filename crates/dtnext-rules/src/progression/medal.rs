// 客户端可能将布局二次序列化，写回前须还原对象，否则 C# 模型无法读取。

use std::collections::HashSet;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::item::consumable::{self, GrantSource};
use dtnext_rules_core::tables::{ITEMS_CONTAINER, ITEM_TABLE};
use crate::grant::grant_rewards;

pub use dtnext_rules_core::tables::{MEDAL_TABLE, MEDAL_CONTAINER};
pub use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
pub const DEFAULT_CUSTOM_INDEX: &str = "1";
// 官方客户端 Torappu.UI.Medal.DIYConsts.MAX_DIY_MEDAL_COUNT。
const MAX_CUSTOM_MEDALS: usize = 40;

#[derive(Debug, Clone, Default)]
pub struct MedalRewardOutcome {
    pub items: Vec<GrantedItem>,
    pub finished: bool,
}

fn medal_completed(entry: &Value) -> bool {
    let pair = &entry["val"][0];
    entry["fts"].i64_or_zero() > 0 || pair[1].as_i64().is_some_and(|target| {
        target > 0 && pair[0].as_i64().is_some_and(|progress| progress >= target)
    })
}

/// 选择券使用客户端可读取的数字实例键。
pub fn reward_medal_v2(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    medal_id: &str,
    group: &str,
) -> RuleResult<MedalRewardOutcome> {
    let mut staged = state.fork();
    let entry = some_or!(staged.get(&["medal", "medals", medal_id]), return Ok(MedalRewardOutcome::default()));
    if entry.field_i64("rts").unwrap_or(-1) != -1 || !medal_completed(&entry) {
        return Ok(MedalRewardOutcome::default());
    }
    let Some(group_row) = package.record(MEDAL_TABLE, MEDAL_CONTAINER, medal_id).into_iter()
        .flat_map(|record| record.records("MedalRewardGroup"))
        .find(|row| row.str("GroupId") == Some(group))
    else {
        return Ok(MedalRewardOutcome::default());
    };
    let items = group_row.list("ItemList").or_internal("蚀刻章奖励组缺少物品列表")?;
    let rewards = RewardBundle::from_list(package, items)?;
    if rewards.is_empty() {
        return Ok(MedalRewardOutcome::default());
    }
    let items = grant_medal_rewards(&mut staged, package, now, &rewards)?;
    staged.set_i64(&["medal", "medals", medal_id, "rts"], now)?;
    // PlayerPerMedal.reward 记录已选择的奖励组；官服已领奖的公招章同时保留 rts 与 reward。
    staged.set_value(&["medal", "medals", medal_id, "reward"], json!(group))?;
    *state = staged;
    Ok(MedalRewardOutcome { items, finished: true })
}

fn grant_medal_rewards(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    rewards: &[RewardBundle],
) -> RuleResult<Vec<GrantedItem>> {
    let mut items = Vec::new();
    for reward in rewards {
        if reward.item_type == "VOUCHER_PICK" {
            grant_permanent_voucher(state, package, reward)?;
            dtnext_rules_core::reward::merge_item(&mut items, crate::grant::granted_item(reward));
        } else if dtnext_rules_core::item::is_consumable_type(&reward.item_type) {
            // 当前勋章表只有永久选择券；其它消耗品未核验期限时不能退回空实例键。
            return Err(RuleError::internal("勋章奖励消耗品缺少已核验的实例期限"));
        } else {
            dtnext_rules_core::reward::merge_items(
                &mut items,
                grant_rewards(state, Some(package), now, std::slice::from_ref(reward))?,
            );
        }
    }
    Ok(items)
}

// 导入档只证实该券的实例期限为 -1，不能从时限表缺项推断其他选择券永久有效。
fn grant_permanent_voucher(
    state: &mut PlayerState,
    package: &Package,
    reward: &RewardBundle,
) -> RuleResult {
    let item = reward.id.as_str();
    let item_type = package
        .record(ITEM_TABLE, ITEMS_CONTAINER, item)
        .and_then(|row| row.i64("ItemType"))
        .and_then(|value| package.enum_name(ITEM_TYPE_ENUM, value));
    let time_limited = package.contains_key(ITEM_TABLE, "ItemTimeLimit", item).or_internal("物品期限索引未加载")?;
    if item != "voucher_recruitR5_pick2"
        || item_type != Some("VOUCHER_PICK")
        || package.record(ITEM_TABLE, "CharVoucherItems", item).is_none()
        || time_limited
    {
        return Err(RuleError::internal("勋章选择券缺少已核验的永久期限定义"));
    }
    consumable::grant(
        state, item, &reward.item_type, reward.count, -1, GrantSource::Medal,
    )
}

fn normalize_custom_layout(raw: &Value) -> Value {
    let parsed = raw.as_str().and_then(|text| dtnext_json::from_str::<Value>(text).ok());
    shaped_layout(parsed.as_ref().unwrap_or(raw)).unwrap_or_else(|| json!({ "layout": [] }))
}

fn shaped_layout(value: &Value) -> Option<Value> {
    let layout = value.field_array("layout")?;
    if layout.len() > MAX_CUSTOM_MEDALS {
        return None;
    }
    // 客户端的 Dictionary<string, HexPoint> 要求勋章唯一，两个坐标均为 Int32。
    let mut ids = HashSet::new();
    for item in layout {
        let id = item.field_str("id")?;
        if id.is_empty() || !ids.insert(id) {
            return None;
        }
        let [x, y] = item.field_array("pos")?.as_slice() else { return None };
        i32::try_from(x.as_i64()?).ok()?;
        i32::try_from(y.as_i64()?).ok()?;
    }
    Some(json!({ "layout": layout }))
}

pub fn set_custom_data_v2(
    state: &mut PlayerState,
    index: Option<&str>,
    data: &Value,
) -> RuleResult<bool> {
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
    customs.insert(index.to_string(), normalize_custom_layout(data));
    custom.insert("currentIndex".to_string(), json!(index));
    let changed = state.set_value(&["medal", "custom"], Value::Object(custom))?;
    Ok(changed)
}
