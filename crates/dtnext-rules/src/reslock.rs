//! 保险库（ItemRepo reslock）：库存物品与消耗品实例的存入/取出。
//!
//! 协议：/reslock/{lock,unlock}{Inventory,Consumable}（客户端 2.7 四条服务码）。
//! 存档：`reslock.inventory {itemId: count}` 与
//! `reslock.consumable {itemId: {instId: {count, ts}}}`；资格读
//! `item_table.Items[itemId].CanReslock`（官方 2.7 数据 578 件允许存入）。
//!
//! 与参考实现一致的两条约定：
//! - 移出不做资格校验（版本数据变化后，历史存入的物品必须仍能取出）；
//! - 计数归零保留条目（官方存档本就把 `count: 0` 留在容器里，客户端按 0 隐藏）。

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::RuleError;

pub const ITEM_TABLE: &str = "item_table";
pub const ITEMS_CONTAINER: &str = "Items";
pub const ITEM_TYPE_ENUM: &str = "enum__Torappu_ItemType";

/// 保险库操作方向（WAL payload 里以 wire 名记录，重放按同一路径落档）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReslockKind {
    LockInventory,
    UnlockInventory,
    LockConsumable,
    UnlockConsumable,
}

impl ReslockKind {
    pub fn wire(self) -> &'static str {
        match self {
            Self::LockInventory => "lockInventory",
            Self::UnlockInventory => "unlockInventory",
            Self::LockConsumable => "lockConsumable",
            Self::UnlockConsumable => "unlockConsumable",
        }
    }

    pub fn from_wire(text: &str) -> Option<Self> {
        Some(match text {
            "lockInventory" => Self::LockInventory,
            "unlockInventory" => Self::UnlockInventory,
            "lockConsumable" => Self::LockConsumable,
            "unlockConsumable" => Self::UnlockConsumable,
            _ => return None,
        })
    }
}

/// 保证物品允许存入保险库（未知物品/未标记都拒绝）。
pub fn assert_reslockable(package: Option<&Package>, item_id: &str) -> Result<(), RuleError> {
    let Some(package) = package else {
        return Err(RuleError::internal("内容包未加载，无法校验保险库资格"));
    };
    let Some(record) = package.record(ITEM_TABLE, ITEMS_CONTAINER, item_id) else {
        return Err(RuleError::bad_request(format!("物品不存在：{item_id}")));
    };
    if record.bool("CanReslock") != Some(true) {
        return Err(RuleError::bad_request(format!(
            "该物品不可存入保险库：{item_id}"
        )));
    }
    Ok(())
}

fn validate_count(count: i64) -> Result<(), RuleError> {
    if count <= 0 {
        return Err(RuleError::bad_request("数量非法"));
    }
    Ok(())
}

fn parse_inst(inst_id: &str) -> Result<String, RuleError> {
    let Ok(value) = inst_id.parse::<i64>() else {
        return Err(RuleError::bad_request(format!(
            "消耗品实例 id 非法：{inst_id}"
        )));
    };
    Ok(value.to_string())
}

/// 读取整个保险库容器（缺省给空结构；存档里该分区常整块缺失）。
fn read_reslock(state: &mut PlayerState) -> Map<String, Value> {
    let mut container = match state.get(&["reslock"]) {
        Some(Value::Object(map)) => map,
        _ => Map::new(),
    };
    for key in ["inventory", "consumable"] {
        if !matches!(container.get(key), Some(Value::Object(_))) {
            container.insert(key.to_string(), Value::Object(Map::new()));
        }
    }
    container
}

fn write_reslock(state: &mut PlayerState, container: &Map<String, Value>) -> Result<(), RuleError> {
    state.set_value(&["reslock"], Value::Object(container.clone()))?;
    Ok(())
}

fn bucket<'a>(container: &'a mut Map<String, Value>, key: &str) -> &'a mut Map<String, Value> {
    let entry = container
        .entry(key.to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if !entry.is_object() {
        *entry = Value::Object(Map::new());
    }
    entry.as_object_mut().expect("entry was just ensured to be an object")
}

/// 库存物品存入保险库；返回本次存入数量。
pub fn lock_inventory(
    state: &mut PlayerState,
    package: Option<&Package>,
    item_id: &str,
    count: i64,
) -> Result<i64, RuleError> {
    validate_count(count)?;
    assert_reslockable(package, item_id)?;
    let owned = state.inventory_count(item_id);
    if owned < count {
        return Err(RuleError::bad_request(format!(
            "物品不足：{item_id} 持有 {owned} < 需要 {count}"
        )));
    }
    let mut container = read_reslock(state);
    let locked = bucket(&mut container, "inventory")
        .get(item_id)
        .and_then(Value::as_i64)
        .unwrap_or(0);
    bucket(&mut container, "inventory").insert(item_id.to_string(), json!(locked + count));
    state.inventory_add(item_id, -count)?;
    write_reslock(state, &container)?;
    Ok(count)
}

/// 库存物品移出保险库；返回本次移出数量。
pub fn unlock_inventory(
    state: &mut PlayerState,
    item_id: &str,
    count: i64,
) -> Result<i64, RuleError> {
    validate_count(count)?;
    let mut container = read_reslock(state);
    let locked = bucket(&mut container, "inventory")
        .get(item_id)
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if locked < count {
        return Err(RuleError::bad_request(format!(
            "保险库内物品不足：{item_id} 存有 {locked} < 需要 {count}"
        )));
    }
    bucket(&mut container, "inventory").insert(item_id.to_string(), json!(locked - count));
    state.inventory_add(item_id, count)?;
    write_reslock(state, &container)?;
    Ok(count)
}

/// 消耗品实例存入保险库；返回本次存入数量。
pub fn lock_consumable(
    state: &mut PlayerState,
    package: Option<&Package>,
    inst_id: &str,
    item_id: &str,
    count: i64,
) -> Result<i64, RuleError> {
    validate_count(count)?;
    assert_reslockable(package, item_id)?;
    let inst = parse_inst(inst_id)?;
    let Some(Value::Object(inst_view)) = state.get(&["consumable", item_id, inst.as_str()]) else {
        return Err(RuleError::bad_request(format!(
            "消耗品实例不存在：{item_id}#{inst}"
        )));
    };
    let owned = inst_view.get("count").and_then(Value::as_i64).unwrap_or(0);
    let ts = inst_view.get("ts").and_then(Value::as_i64).unwrap_or(-1);
    if owned < count {
        return Err(RuleError::bad_request(format!(
            "物品不足：{item_id}#{inst} 持有 {owned} < 需要 {count}"
        )));
    }
    let mut container = read_reslock(state);
    let bucket = bucket(&mut container, "consumable");
    let item_bucket = bucket
        .entry(item_id.to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if !item_bucket.is_object() {
        *item_bucket = Value::Object(Map::new());
    }
    let item_map = item_bucket.as_object_mut().expect("ensured object");
    let locked = item_map
        .get(inst.as_str())
        .and_then(|entry| entry.get("count"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    item_map.insert(
        inst.clone(),
        json!({ "count": locked + count, "ts": ts }),
    );
    state.set_i64(&["consumable", item_id, inst.as_str(), "count"], owned - count)?;
    write_reslock(state, &container)?;
    Ok(count)
}

/// 消耗品实例移出保险库；返回本次移出数量。
pub fn unlock_consumable(
    state: &mut PlayerState,
    inst_id: &str,
    item_id: &str,
    count: i64,
) -> Result<i64, RuleError> {
    validate_count(count)?;
    let inst = parse_inst(inst_id)?;
    let mut container = read_reslock(state);
    let locked_entry = bucket(&mut container, "consumable")
        .get(item_id)
        .and_then(|entry| entry.get(inst.as_str()))
        .cloned();
    let Some(Value::Object(entry)) = locked_entry else {
        return Err(RuleError::bad_request(format!(
            "保险库内无该实例：{item_id}#{inst}"
        )));
    };
    let locked = entry.get("count").and_then(Value::as_i64).unwrap_or(0);
    let ts = entry.get("ts").and_then(Value::as_i64).unwrap_or(-1);
    if locked < count {
        return Err(RuleError::bad_request(format!(
            "保险库内物品不足：{item_id}#{inst} 存有 {locked} < 需要 {count}"
        )));
    }
    // 实例可能已被整体取出：按保险库保留的 ts 重建，获取时间不丢。
    match state.get(&["consumable", item_id, inst.as_str()]) {
        Some(Value::Object(existing)) => {
            let owned = existing.get("count").and_then(Value::as_i64).unwrap_or(0);
            state.set_i64(&["consumable", item_id, inst.as_str(), "count"], owned + count)?;
        }
        _ => {
            state.set_i64(&["consumable", item_id, inst.as_str(), "count"], count)?;
            state.set_i64(&["consumable", item_id, inst.as_str(), "ts"], ts)?;
        }
    }
    let bucket = bucket(&mut container, "consumable");
    if let Some(Value::Object(item_map)) = bucket.get_mut(item_id) {
        item_map.insert(inst.clone(), json!({ "count": locked - count, "ts": ts }));
    }
    write_reslock(state, &container)?;
    Ok(count)
}

/// 调度一条保险库操作（WAL 重放与在线请求共用）。
pub fn apply_reslock(
    state: &mut PlayerState,
    package: Option<&Package>,
    kind: ReslockKind,
    item_id: &str,
    inst_id: Option<&str>,
    count: i64,
) -> Result<i64, RuleError> {
    match kind {
        ReslockKind::LockInventory => lock_inventory(state, package, item_id, count),
        ReslockKind::UnlockInventory => unlock_inventory(state, item_id, count),
        ReslockKind::LockConsumable => {
            let inst = inst_id.unwrap_or("");
            lock_consumable(state, package, inst, item_id, count)
        }
        ReslockKind::UnlockConsumable => {
            let inst = inst_id.unwrap_or("");
            unlock_consumable(state, inst, item_id, count)
        }
    }
}
