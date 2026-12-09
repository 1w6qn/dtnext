//! 保险库：在客户端选定的库存/消耗品容器间搬移物品。
//!
//! 存入资格来自 `item_table.Items.CanReslock`，方向来自 `ClassifyType`。
//! 取出不再检查 CanReslock，允许版本调整资格后的历史物品正常取回。
//! 数量和实例键遵守客户端 int32 容器；消耗品完整保留原实例的有效期 ts。

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::RuleError;

pub const ITEM_TABLE: &str = "item_table";
pub const ITEMS_CONTAINER: &str = "Items";
pub const ITEM_TYPE_ENUM: &str = "enum__Torappu_ItemType";
const CLASSIFY_TYPE_ENUM: &str = "enum__Torappu_ItemClassifyType";
const MAX_COUNT: i64 = i32::MAX as i64;

/// 保险库操作方向（WAL payload 里以 wire 名记录）。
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

fn assert_bucket(
    package: Option<&Package>,
    item_id: &str,
    consumable: bool,
) -> Result<(), RuleError> {
    let package =
        package.ok_or_else(|| RuleError::internal("内容包未加载，无法校验保险库物品分类"))?;
    let record = package
        .record(ITEM_TABLE, ITEMS_CONTAINER, item_id)
        .ok_or_else(|| RuleError::bad_request(format!("物品不存在：{item_id}")))?;
    let classify = record
        .str("ClassifyType")
        .or_else(|| {
            record
                .i64("ClassifyType")
                .and_then(|v| package.enum_name(CLASSIFY_TYPE_ENUM, v))
        })
        .ok_or_else(|| RuleError::internal(format!("物品分类缺失：{item_id}")))?;
    let correct = if consumable {
        classify == "CONSUME"
    } else {
        matches!(classify, "NORMAL" | "MATERIAL" | "MEMENTO")
    };
    if !correct {
        return Err(RuleError::bad_request(format!(
            "保险库物品分类与操作不符：{item_id}"
        )));
    }
    Ok(())
}

fn validate_count(count: i64) -> Result<(), RuleError> {
    if !(1..=MAX_COUNT).contains(&count) {
        return Err(RuleError::bad_request("数量必须为正 int32"));
    }
    Ok(())
}

fn parse_inst(inst_id: &str) -> Result<String, RuleError> {
    let valid = inst_id
        .parse::<i32>()
        .ok()
        .filter(|&v| v > 0)
        .filter(|v| v.to_string() == inst_id);
    valid.map(|v| v.to_string()).ok_or_else(|| {
        RuleError::bad_request(format!("消耗品实例 id 必须为规范正 int32：{inst_id}"))
    })
}

fn object(value: Option<Value>, label: &str) -> Result<Map<String, Value>, RuleError> {
    match value {
        None => Ok(Map::new()),
        Some(Value::Object(map)) => Ok(map),
        Some(_) => Err(RuleError::internal(format!(
            "保险库相关存档结构损坏：{label}"
        ))),
    }
}

fn partition(state: &mut PlayerState, key: &str) -> Result<Option<Value>, RuleError> {
    // get() 会把顶层分区解析为对象；损坏的根值解析失败时会消费原始缓冲。
    // 先用无副作用的字节接口校验形状，拒绝请求不能改变既有存档。
    let mut bytes = Vec::new();
    if !state.append_partition_json(key, &mut bytes) {
        return Ok(None);
    }
    dtnext_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_| RuleError::internal(format!("保险库相关分区 JSON 损坏：{key}")))
}

fn read_reslock(state: &mut PlayerState) -> Result<Map<String, Value>, RuleError> {
    let mut container = object(partition(state, "reslock")?, "reslock")?;
    for key in ["inventory", "consumable"] {
        match container.get(key) {
            None => {
                container.insert(key.to_string(), Value::Object(Map::new()));
            }
            Some(Value::Object(_)) => {}
            Some(_) => {
                return Err(RuleError::internal(format!(
                    "保险库存档结构损坏：reslock.{key}"
                )))
            }
        }
    }
    Ok(container)
}

fn bucket<'a>(container: &'a mut Map<String, Value>, key: &str) -> &'a mut Map<String, Value> {
    container
        .get_mut(key)
        .and_then(Value::as_object_mut)
        .expect("read_reslock validated both buckets")
}

fn stored_count(value: Option<&Value>, label: &str) -> Result<i64, RuleError> {
    match value {
        None => Ok(0),
        Some(value) => value
            .as_i64()
            .filter(|v| (0..=MAX_COUNT).contains(v))
            .ok_or_else(|| RuleError::internal(format!("保险库相关存档数量非法：{label}"))),
    }
}

fn add_count(owned: i64, count: i64) -> Result<i64, RuleError> {
    owned
        .checked_add(count)
        .filter(|v| *v <= MAX_COUNT)
        .ok_or_else(|| RuleError::bad_request("保险库转移后数量超出 int32"))
}

fn inventory_count(state: &mut PlayerState, item_id: &str) -> Result<i64, RuleError> {
    let inventory = object(partition(state, "inventory")?, "inventory")?;
    stored_count(inventory.get(item_id), &format!("inventory.{item_id}"))
}

fn live_instance(
    state: &mut PlayerState,
    item_id: &str,
    inst: &str,
) -> Result<Option<Map<String, Value>>, RuleError> {
    let consumable = object(partition(state, "consumable")?, "consumable")?;
    let item = object(
        consumable.get(item_id).cloned(),
        &format!("consumable.{item_id}"),
    )?;
    item.get(inst)
        .cloned()
        .map(|value| object(Some(value), &format!("consumable.{item_id}.{inst}")))
        .transpose()
}

fn locked_instances(
    container: &mut Map<String, Value>,
    item_id: &str,
) -> Result<Map<String, Value>, RuleError> {
    object(
        bucket(container, "consumable").get(item_id).cloned(),
        &format!("reslock.consumable.{item_id}"),
    )
}

fn instance_fields(entry: &Map<String, Value>, label: &str) -> Result<(i64, i64), RuleError> {
    let count = entry
        .get("count")
        .and_then(Value::as_i64)
        .filter(|v| (0..=MAX_COUNT).contains(v))
        .ok_or_else(|| RuleError::internal(format!("消耗品实例数量非法：{label}")))?;
    let ts = entry
        .get("ts")
        .and_then(Value::as_i64)
        .ok_or_else(|| RuleError::internal(format!("消耗品实例有效期非法：{label}")))?;
    Ok((count, ts))
}

fn assert_active(ts: i64, now: i64) -> Result<(), RuleError> {
    // 官方 ItemUtil.ConsumableInfo.IsValid: count > 0 && (ts < 0 || ts > curTs)。
    if ts >= 0 && ts <= now {
        return Err(RuleError::bad_request("消耗品实例已过期"));
    }
    Ok(())
}

/// 库存物品存入保险库；全部校验通过后才修改两侧数量。
pub fn lock_inventory(
    state: &mut PlayerState,
    package: Option<&Package>,
    item_id: &str,
    count: i64,
) -> Result<i64, RuleError> {
    validate_count(count)?;
    assert_reslockable(package, item_id)?;
    assert_bucket(package, item_id, false)?;
    let owned = inventory_count(state, item_id)?;
    if owned < count {
        return Err(RuleError::bad_request(format!(
            "物品不足：{item_id} 持有 {owned} < 需要 {count}"
        )));
    }
    let mut container = read_reslock(state)?;
    let locked = stored_count(
        bucket(&mut container, "inventory").get(item_id),
        &format!("reslock.inventory.{item_id}"),
    )?;
    let next = add_count(locked, count)?;
    bucket(&mut container, "inventory").insert(item_id.to_string(), json!(next));
    state.set_i64(&["inventory", item_id], owned - count)?;
    state.set_value(&["reslock"], Value::Object(container))?;
    Ok(count)
}

/// 库存物品取出；历史资格关闭不妨碍取回，但仍校验容器分类。
pub fn unlock_inventory(
    state: &mut PlayerState,
    package: Option<&Package>,
    item_id: &str,
    count: i64,
) -> Result<i64, RuleError> {
    validate_count(count)?;
    assert_bucket(package, item_id, false)?;
    let mut container = read_reslock(state)?;
    let locked = stored_count(
        bucket(&mut container, "inventory").get(item_id),
        &format!("reslock.inventory.{item_id}"),
    )?;
    if locked < count {
        return Err(RuleError::bad_request(format!(
            "保险库内物品不足：{item_id} 存有 {locked} < 需要 {count}"
        )));
    }
    let owned = inventory_count(state, item_id)?;
    let next = add_count(owned, count)?;
    bucket(&mut container, "inventory").insert(item_id.to_string(), json!(locked - count));
    state.set_i64(&["inventory", item_id], next)?;
    state.set_value(&["reslock"], Value::Object(container))?;
    Ok(count)
}

/// 消耗品实例存入；相同实例两侧必须保存同一有效期，不能借合并延长时效。
pub fn lock_consumable(
    state: &mut PlayerState,
    package: Option<&Package>,
    inst_id: &str,
    item_id: &str,
    count: i64,
    now: i64,
) -> Result<i64, RuleError> {
    validate_count(count)?;
    assert_reslockable(package, item_id)?;
    assert_bucket(package, item_id, true)?;
    let inst = parse_inst(inst_id)?;
    let mut source = live_instance(state, item_id, &inst)?
        .ok_or_else(|| RuleError::bad_request(format!("消耗品实例不存在：{item_id}#{inst}")))?;
    let (owned, ts) = instance_fields(&source, &format!("consumable.{item_id}.{inst}"))?;
    assert_active(ts, now)?;
    if owned < count {
        return Err(RuleError::bad_request(format!(
            "物品不足：{item_id}#{inst} 持有 {owned} < 需要 {count}"
        )));
    }
    let mut container = read_reslock(state)?;
    let mut instances = locked_instances(&mut container, item_id)?;
    let mut destination = match instances.get(&inst) {
        None => json!({"count":0,"ts":ts}).as_object().unwrap().clone(),
        Some(value) => object(
            Some(value.clone()),
            &format!("reslock.consumable.{item_id}.{inst}"),
        )?,
    };
    let (locked, locked_ts) = instance_fields(
        &destination,
        &format!("reslock.consumable.{item_id}.{inst}"),
    )?;
    if locked_ts != ts {
        return Err(RuleError::bad_request("消耗品实例有效期冲突"));
    }
    let next = add_count(locked, count)?;
    destination.insert("count".to_string(), json!(next));
    source.insert("count".to_string(), json!(owned - count));
    instances.insert(inst.clone(), Value::Object(destination));
    bucket(&mut container, "consumable").insert(item_id.to_string(), Value::Object(instances));
    state.set_value(&["consumable", item_id, &inst], Value::Object(source))?;
    state.set_value(&["reslock"], Value::Object(container))?;
    Ok(count)
}

/// 消耗品实例取出；缺失实例按保险库中的原始 ts 重建，已过期物品不能复活。
pub fn unlock_consumable(
    state: &mut PlayerState,
    package: Option<&Package>,
    inst_id: &str,
    item_id: &str,
    count: i64,
    now: i64,
) -> Result<i64, RuleError> {
    validate_count(count)?;
    assert_bucket(package, item_id, true)?;
    let inst = parse_inst(inst_id)?;
    let mut container = read_reslock(state)?;
    let mut instances = locked_instances(&mut container, item_id)?;
    let value = instances
        .get(&inst)
        .cloned()
        .ok_or_else(|| RuleError::bad_request(format!("保险库内无该实例：{item_id}#{inst}")))?;
    let mut source = object(Some(value), &format!("reslock.consumable.{item_id}.{inst}"))?;
    let (locked, ts) = instance_fields(&source, &format!("reslock.consumable.{item_id}.{inst}"))?;
    assert_active(ts, now)?;
    if locked < count {
        return Err(RuleError::bad_request(format!(
            "保险库内物品不足：{item_id}#{inst} 存有 {locked} < 需要 {count}"
        )));
    }
    let mut destination = live_instance(state, item_id, &inst)?
        .unwrap_or_else(|| json!({"count":0,"ts":ts}).as_object().unwrap().clone());
    let (owned, owned_ts) = instance_fields(&destination, &format!("consumable.{item_id}.{inst}"))?;
    if owned_ts != ts {
        return Err(RuleError::bad_request("消耗品实例有效期冲突"));
    }
    let next = add_count(owned, count)?;
    source.insert("count".to_string(), json!(locked - count));
    destination.insert("count".to_string(), json!(next));
    instances.insert(inst.clone(), Value::Object(source));
    bucket(&mut container, "consumable").insert(item_id.to_string(), Value::Object(instances));
    state.set_value(&["consumable", item_id, &inst], Value::Object(destination))?;
    state.set_value(&["reslock"], Value::Object(container))?;
    Ok(count)
}

/// 调度一条新版保险库操作；业务时间由分片显式传入并随 WAL 重放。
pub fn apply_reslock(
    state: &mut PlayerState,
    package: Option<&Package>,
    kind: ReslockKind,
    item_id: &str,
    inst_id: Option<&str>,
    count: i64,
    now: i64,
) -> Result<i64, RuleError> {
    match kind {
        ReslockKind::LockInventory => lock_inventory(state, package, item_id, count),
        ReslockKind::UnlockInventory => unlock_inventory(state, package, item_id, count),
        ReslockKind::LockConsumable => {
            lock_consumable(state, package, inst_id.unwrap_or(""), item_id, count, now)
        }
        ReslockKind::UnlockConsumable => {
            unlock_consumable(state, package, inst_id.unwrap_or(""), item_id, count, now)
        }
    }
}
