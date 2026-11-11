//! 贸易站订单：时间模型生成 / 结算 / 交付 / 加速（M2 第三十七切片）。
//!
//! 语义对齐参考实现 DoctorateTs app/game/modules/building/logic/trading.ts：
//! - 时间模型（PlayerBuildingTradingNext）：next = {order, processPoint, speed, maxPoint}，
//!   processPoint 按有效速度累积，满 maxPoint 生成一笔订单并把阈值回退；
//!   有效速度 = 1 + room.buff.speed（buff.speed 由 room_speed 投影按在岗干员重算，
//!   真实存档实证：slot_24 0.78/1.78、slot_14 0.93/1.93、slot_6 0.48/1.48）。
//! - 贵金属订单：3003 x N -> 4001 x N*rate（rate 官方 500，building_data.goldItems["3003"]），
//!   交付数按站级概率分布抽取（Lv1 {2:100}、Lv2 {2:60,3:40}、Lv3 {2:30,3:50,4:20}），
//!   订单整周期随交付数变化：2/3/4 赤金 = 8640/12600/16560 秒（官方存档 next.maxPoint 实证）。
//! - 开采协力策略 O_DIAMOND：3141 x2 -> 4003 x20（官方 Lv3 策略）。
//! - 结算（settleSale / deliveryOrder / deliveryBatchOrder / accelerateOrder）：扣 delivery
//!   物品、发 gain；GOLD 落 status.gold，DIAMOND_SHD 落 status.diamondShard，其余落 inventory。
//!
//! 与参考实现的已知差异（见 README 切片说明）：
//! - 不维护 chars[].warmupSec（暖机）与 trade_ord_* 特殊订单/订单上限类技能：订单按站级
//!   基础概率生成，加成只体现为存档里已投影的 room.buff.speed；
//! - 旧存档（无 next 时间模型）不做静态补单：官方存档都带 next，参考实现的
//!   _refreshTradingOrders 只是兼容路径，且会往存档里写私有字段 _lastOrderFillTs；
//! - O_DIAMOND 收益按官方物品类型落 status.diamondShard（参考实现误写 inventory["4003"]）；
//! - 扣 delivery 不钳制库存（参考实现同样直写，允许负值）；
//! - 抽签用 (uid, instId) 派生的确定性伪随机数，使 WAL 重放逐字一致（参考实现用随机数）。

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::RuleError;

/// building_data 表名与根记录类名。
pub const BUILDING_TABLE: &str = "building_data";
const BUILDING_ROOT_CLASS: &str = "clz_Torappu_BuildingData";

/// 贵金属订单汇率缺省值（官方 building_data.goldItems["3003"] = 500）。
pub const DEFAULT_GOLD_RATE: i64 = 500;
/// 加速单位缺省值（秒/架，官方 tradingReduceTimeUnit = 180）。
pub const DEFAULT_REDUCE_TIME_UNIT: i64 = 180;
/// 站级订单上限缺省值（官方 tradingData.phases orderLimit = 6/8/10）。
pub const DEFAULT_ORDER_LIMITS: [i64; 3] = [6, 8, 10];
/// 开采协力策略解锁等级缺省值（官方 building_data.tradingStrategyUnlockLevel = 3）。
pub const DEFAULT_STRATEGY_UNLOCK_LEVEL: i64 = 3;

/// 站级订单交付数概率分布（权重之和 100）。
const DISTRIBUTION: [&[(i64, i64)]; 3] = [
    &[(2, 100)],
    &[(2, 60), (3, 40)],
    &[(2, 30), (3, 50), (4, 20)],
];

/// 订单整周期秒数（按交付赤金数；未知档回退 3 赤金档）。
const ORDER_SECONDS: [(i64, i64); 3] = [(2, 8640), (3, 12600), (4, 16560)];
const DEFAULT_ORDER_SECONDS: i64 = 12600;

/// 贸易站结算/生成用到的内容包常数。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TradingConstants {
    pub gold_rate: i64,
    pub reduce_time_unit: i64,
    pub order_limits: [i64; 3],
    /// 「开采协力」（O_DIAMOND）策略解锁需要的贸易站等级（官方 3）。
    pub strategy_unlock_level: i64,
}

impl Default for TradingConstants {
    fn default() -> Self {
        Self {
            gold_rate: DEFAULT_GOLD_RATE,
            reduce_time_unit: DEFAULT_REDUCE_TIME_UNIT,
            order_limits: DEFAULT_ORDER_LIMITS,
            strategy_unlock_level: DEFAULT_STRATEGY_UNLOCK_LEVEL,
        }
    }
}

impl TradingConstants {
    /// 站级订单上限（越界等级钳到 1..=3）。
    pub fn order_limit(&self, level: i64) -> i64 {
        let idx = (level.clamp(1, 3) - 1) as usize;
        self.order_limits[idx].max(1)
    }

    /// 加速一架无人机的秒数（至少 1）。
    pub fn drone_unit(&self) -> i64 {
        self.reduce_time_unit.max(1)
    }
}

/// 从内容包读贸易站常数（缺表/缺字段逐项回退官方缺省值）。
pub fn load_trading_constants(package: &Package) -> TradingConstants {
    let mut out = TradingConstants::default();
    let Some(root) = package.root_record(BUILDING_TABLE, BUILDING_ROOT_CLASS) else {
        return out;
    };
    if let Some(unit) = root.i64("TradingReduceTimeUnit").filter(|value| *value > 0) {
        out.reduce_time_unit = unit;
    }
    if let Some(level) = root
        .i64("TradingStrategyUnlockLevel")
        .filter(|value| *value > 0)
    {
        out.strategy_unlock_level = level;
    }
    if let Some(table) = root.table("TradingData") {
        if let Some(phases) = table.list("Phases") {
            for i in 0..phases.len().min(3) {
                let Some(phase) = phases.table(i) else { continue };
                if let Some(limit) = phase.i64("OrderLimit").filter(|value| *value > 0) {
                    out.order_limits[i] = limit;
                }
            }
        }
    }
    if let Some(items) = root.list("GoldItems") {
        for i in 0..items.len() {
            let Some(item) = items.table(i) else { continue };
            let Some(key) = item.str("Key") else { continue };
            if key != "3003" {
                continue;
            }
            if let Some(rate) = item.i64("Value").filter(|value| *value > 0) {
                out.gold_rate = rate;
            }
        }
    }
    out
}

/// 一次时间推进的结果。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TradingAccrual {
    /// 本次新生成的订单数。
    pub orders_generated: usize,
    /// 被推进了 lastUpdateTime 的房间数。
    pub rooms_advanced: usize,
}

impl TradingAccrual {
    pub fn changed(&self) -> bool {
        self.orders_generated > 0 || self.rooms_advanced > 0
    }
}

/// 订单结算里的一件物品（响应 delivered / results 用，字段对齐客户端 ItemBundle）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bundle {
    pub id: String,
    pub ty: String,
    pub count: i64,
}

impl Bundle {
    pub fn to_json(&self) -> Value {
        json!({ "id": self.id, "type": self.ty, "count": self.count })
    }
}

/// 贸易站结算（settleSale）统计。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettleSaleOutcome {
    pub settled_orders: usize,
    pub gains: Vec<Bundle>,
}

/// 单笔交付（deliveryOrder）结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeliveryOutcome {
    pub delivered: bool,
    pub gains: Vec<Bundle>,
}

/// 单笔加速（accelerateOrder）结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AccelerateOutcome {
    pub applied: bool,
    pub drone_cost: i64,
    pub gains: Vec<Bundle>,
}

fn tr_path<'a>(slot_id: &'a str, field: &'a str) -> [&'a str; 5] {
    ["building", "rooms", "TRADING", slot_id, field]
}

fn status_path<'a>(field: &'a str) -> [&'a str; 2] {
    ["status", field]
}

/// 按物品类型落余额（GOLD / DIAMOND_SHD 走 status，其余走 inventory）；delta 可为负。
fn apply_bundle(
    state: &mut PlayerState,
    id: &str,
    ty: &str,
    count: i64,
) -> Result<(), RuleError> {
    if count == 0 {
        return Ok(());
    }
    match ty {
        "GOLD" => {
            let cur = state.get_i64(&status_path("gold")).unwrap_or(0);
            state.set_i64(&status_path("gold"), cur.saturating_add(count))?;
        }
        "DIAMOND_SHD" => {
            let cur = state.get_i64(&status_path("diamondShard")).unwrap_or(0);
            state.set_i64(&status_path("diamondShard"), cur.saturating_add(count))?;
        }
        _ => {
            state.inventory_add(id, count)?;
        }
    }
    Ok(())
}

/// 结算单条订单：扣 delivery、发 gain，返回收益列表。
fn settle_one(state: &mut PlayerState, order: &Value) -> Result<Vec<Bundle>, RuleError> {
    let mut gains = Vec::new();
    if let Some(list) = order.get("delivery").and_then(Value::as_array) {
        for bundle in list {
            let Some(id) = bundle.get("id").and_then(Value::as_str) else {
                continue;
            };
            let ty = bundle.get("type").and_then(Value::as_str).unwrap_or("MATERIAL");
            let count = bundle.get("count").and_then(Value::as_i64).unwrap_or(1);
            apply_bundle(state, id, ty, -count)?;
        }
    }
    if let Some(gain) = order.get("gain").filter(|value| value.is_object()) {
        let id = gain.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
        let ty = gain
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("MATERIAL")
            .to_string();
        let count = gain.get("count").and_then(Value::as_i64).unwrap_or(0);
        if !id.is_empty() {
            apply_bundle(state, &id, &ty, count)?;
            gains.push(Bundle { id, ty, count });
        }
    }
    Ok(gains)
}

/// 确定性伪随机数（splitmix64），供订单交付数抽签用。
fn roll(uid: i64, inst_id: i64) -> f64 {
    let mut x = (uid as u64)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add((inst_id as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9));
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = x;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    ((z >> 11) as f64) / ((1u64 << 53) as f64)
}

/// 按权重从站级分布里抽一个交付数。
fn pick_count(level: i64, value: f64) -> i64 {
    let table = DISTRIBUTION[(level.clamp(1, 3) - 1) as usize];
    let total: i64 = table.iter().map(|(_, weight)| *weight).sum();
    let mut left = value * total as f64;
    for (count, weight) in table {
        left -= *weight as f64;
        if left <= 0.0 {
            return *count;
        }
    }
    table.last().map(|(count, _)| *count).unwrap_or(2)
}

/// 交付数对应的订单整周期秒数。
fn order_seconds(count: i64) -> i64 {
    ORDER_SECONDS
        .iter()
        .find(|(gold, _)| *gold == count)
        .map(|(_, seconds)| *seconds)
        .unwrap_or(DEFAULT_ORDER_SECONDS)
}

/// 生成一笔订单；贵金属订单会把下一周期的 maxPoint 改成本单的整周期。
fn generate_order(
    uid: i64,
    inst_id: i64,
    level: i64,
    strategy: &str,
    constants: &TradingConstants,
    max_point: &mut i64,
) -> Value {
    if strategy == "O_DIAMOND" {
        return json!({
            "instId": inst_id,
            "delivery": [{ "id": "3141", "type": "MATERIAL", "count": 2 }],
            "type": "O_DIAMOND",
            "gain": { "id": "4003", "type": "DIAMOND_SHD", "count": 20 },
            "buff": [],
        });
    }
    let count = pick_count(level, roll(uid, inst_id));
    *max_point = order_seconds(count);
    json!({
        "instId": inst_id,
        "delivery": [{ "id": "3003", "type": "MATERIAL", "count": count }],
        "type": "O_GOLD",
        "gain": { "id": "4001", "type": "GOLD", "count": count * constants.gold_rate },
        "buff": [],
    })
}

/// 推进所有在岗贸易站的订单时间模型（对应参考实现 _accrueTrading）。
///
/// 每 tick 走「只读写标量叶子」的快路径：房间对象（stock 队列 + next）的
/// serde_json 克隆/重建约 15-25µs/间，而绝大多数 tick 只推进 processPoint 与
/// lastUpdateTime。只有真的需要生成新订单（进度到阈值且库存未满）时才回落到
/// 对象级慢路径，最终状态与旧实现一致。
pub fn accrue_trading(
    state: &mut PlayerState,
    constants: &TradingConstants,
    now: i64,
) -> Result<TradingAccrual, RuleError> {
    let mut out = TradingAccrual::default();
    let Some(slots) = state.object_keys(&["building", "rooms", "TRADING"]) else {
        return Ok(out);
    };
    let uid = state.get_i64(&status_path("uid")).unwrap_or(0);
    for slot_id in slots {
        let slot = slot_id.as_str();
        if state.get_i64(&["building", "rooms", "TRADING", slot, "state"]) != Some(1) {
            continue;
        }
        let level = state
            .get_i64(&["building", "roomSlots", slot, "level"])
            .unwrap_or(1);
        let buff_speed = state
            .get_f64(&["building", "rooms", "TRADING", slot, "buff", "speed"])
            .unwrap_or(0.0);
        let stored_limit = state
            .get_i64(&["building", "rooms", "TRADING", slot, "stockLimit"])
            .unwrap_or(2)
            .max(1);
        // 库存上限归 changeSaleSolution（solutionCount）所有：站级只做上限保护。
        // 逐 tick 重写成 order_limit(level) 会把玩家刚设置的方案数冲掉。
        let limit = stored_limit.min(constants.order_limit(level)).max(1);
        // 订单队列是时间模型的必要组成：缺 stock（旧存档/半成品）时不补单，保持原样。
        let Some(stock_len) = state.array_len(&["building", "rooms", "TRADING", slot, "stock"])
        else {
            continue;
        };
        let Some(max_point) =
            state.get_i64(&["building", "rooms", "TRADING", slot, "next", "maxPoint"])
        else {
            // 旧存档没有时间模型：不做静态补单（官方存档都带 next）。
            continue;
        };
        if max_point <= 0 {
            continue;
        }
        let process_point = state
            .get_f64(&["building", "rooms", "TRADING", slot, "next", "processPoint"])
            .unwrap_or(0.0);
        let last_update = state
            .get_i64(&["building", "rooms", "TRADING", slot, "lastUpdateTime"])
            .unwrap_or(now);
        let eff_speed = (1.0 + buff_speed).max(0.01);
        let elapsed = now.saturating_sub(last_update);
        if elapsed > 0 {
            let progressed = process_point + elapsed as f64 * eff_speed;
            if progressed >= max_point as f64 && (stock_len as i64) < limit {
                // 要生成新订单：走对象级慢路径（重读房间并重建 next/stock）。
                accrue_trading_slot_objects(state, constants, now, uid, slot, &mut out)?;
                continue;
            }
            state.set_f64(
                &["building", "rooms", "TRADING", slot, "next", "processPoint"],
                progressed,
            )?;
            state.set_i64(&["building", "rooms", "TRADING", slot, "lastUpdateTime"], now)?;
            // 旧实现每次推进都会写回 order（缺键时补 -1），这里保持同一形状。
            if state
                .get_i64(&["building", "rooms", "TRADING", slot, "next", "order"])
                .is_none()
            {
                state.set_i64(&["building", "rooms", "TRADING", slot, "next", "order"], -1)?;
            }
            out.rooms_advanced += 1;
        }
        // 有效速度是存档投影（changeSaleSolution/room_speed 维护）；不一致时写回。
        let speed_now = state.get_f64(&["building", "rooms", "TRADING", slot, "next", "speed"]);
        if speed_now != Some(eff_speed) {
            state.set_f64(&["building", "rooms", "TRADING", slot, "next", "speed"], eff_speed)?;
        }
    }
    Ok(out)
}

/// 贸易站对象级结算（生成新订单时才走）：整对象读改，语义对齐参考实现。
fn accrue_trading_slot_objects(
    state: &mut PlayerState,
    constants: &TradingConstants,
    now: i64,
    uid: i64,
    slot_id: &str,
    out: &mut TradingAccrual,
) -> Result<(), RuleError> {
    let Some(room) = state.get(&["building", "rooms", "TRADING", slot_id]) else {
        return Ok(());
    };
    let Some(obj) = room.as_object() else {
        return Ok(());
    };
    if obj.get("state").and_then(Value::as_i64) != Some(1) {
        return Ok(());
    }
    let level = state
        .get_i64(&["building", "roomSlots", slot_id, "level"])
        .unwrap_or(1);
    let buff_speed = obj
        .get("buff")
        .and_then(|buff| buff.get("speed"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let stored_limit = obj
        .get("stockLimit")
        .and_then(Value::as_i64)
        .unwrap_or(2)
        .max(1);
    let limit = stored_limit.min(constants.order_limit(level)).max(1);
    let Some(stock_value) = obj.get("stock").and_then(Value::as_array) else {
        return Ok(());
    };
    let mut stock: Vec<Value> = stock_value.clone();
    let Some(mut next) = obj.get("next").and_then(Value::as_object).cloned() else {
        return Ok(());
    };
    let mut max_point = next.get("maxPoint").and_then(Value::as_i64).unwrap_or(0);
    if max_point <= 0 {
        return Ok(());
    }
    let mut process_point = next
        .get("processPoint")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let last_update = obj
        .get("lastUpdateTime")
        .and_then(Value::as_i64)
        .unwrap_or(now);
    let strategy = obj
        .get("strategy")
        .and_then(Value::as_str)
        .unwrap_or("O_GOLD")
        .to_string();
    let eff_speed = (1.0 + buff_speed).max(0.01);
    let mut changed = false;
    if next.get("speed").and_then(Value::as_f64) != Some(eff_speed) {
        next.insert("speed".to_string(), json!(eff_speed));
        changed = true;
    }
    let elapsed = now.saturating_sub(last_update);
    if elapsed > 0 {
        // 时间推进一定会改 processPoint，mark 脏以便落盘。
        changed = true;
        process_point += elapsed as f64 * eff_speed;
        let mut order_seq = next.get("order").and_then(Value::as_i64).unwrap_or(-1);
        while process_point >= max_point as f64 && (stock.len() as i64) < limit {
            let consumed = max_point;
            order_seq = order_seq.saturating_add(1);
            let order =
                generate_order(uid, order_seq, level, &strategy, constants, &mut max_point);
            stock.push(order);
            out.orders_generated += 1;
            process_point -= consumed as f64;
            changed = true;
        }
        next.insert("order".to_string(), json!(order_seq));
        next.insert("processPoint".to_string(), json!(process_point));
        next.insert("maxPoint".to_string(), json!(max_point));
        state.set_value(&tr_path(slot_id, "lastUpdateTime"), json!(now))?;
        out.rooms_advanced += 1;
    }
    if changed {
        state.set_value(&tr_path(slot_id, "next"), Value::Object(next))?;
        state.set_value(&tr_path(slot_id, "stock"), Value::Array(stock))?;
    }
    Ok(())
}

/// 贸易站结算：结算列表里每个房间的全部库存订单并清空库存（对应 settleSale）。
pub fn settle_sale(
    state: &mut PlayerState,
    constants: &TradingConstants,
    slot_ids: &[String],
    now: i64,
) -> Result<SettleSaleOutcome, RuleError> {
    let _ = constants;
    let mut out = SettleSaleOutcome::default();
    for slot_id in slot_ids {
        let Some(room) = state.get(&["building", "rooms", "TRADING", slot_id]) else {
            continue;
        };
        let Some(stock) = room.get("stock").and_then(Value::as_array) else {
            continue;
        };
        if stock.is_empty() {
            continue;
        }
        let orders = stock.clone();
        for order in &orders {
            out.gains.extend(settle_one(state, order)?);
            out.settled_orders += 1;
        }
        state.set_value(&tr_path(slot_id, "stock"), json!([]))?;
        state.set_value(&tr_path(slot_id, "lastUpdateTime"), json!(now))?;
    }
    Ok(out)
}

/// 交付一笔订单（按 instId；缺省取队首，对应 deliveryOrder）。
pub fn delivery_order(
    state: &mut PlayerState,
    slot_id: &str,
    order_id: Option<i64>,
) -> Result<DeliveryOutcome, RuleError> {
    let Some(room) = state.get(&["building", "rooms", "TRADING", slot_id]) else {
        return Ok(DeliveryOutcome::default());
    };
    let Some(stock) = room.get("stock").and_then(Value::as_array) else {
        return Ok(DeliveryOutcome::default());
    };
    let index = match order_id {
        Some(want) => stock
            .iter()
            .position(|order| order.get("instId").and_then(Value::as_i64) == Some(want)),
        None if !stock.is_empty() => Some(0),
        None => None,
    };
    let Some(index) = index else {
        return Ok(DeliveryOutcome::default());
    };
    let gains = settle_one(state, &stock[index])?;
    let mut rest = stock.clone();
    rest.remove(index);
    state.set_value(&tr_path(slot_id, "stock"), Value::Array(rest))?;
    Ok(DeliveryOutcome {
        delivered: true,
        gains,
    })
}

/// 批量交付：结算列表里每个贸易站的全部库存订单（对应 deliveryBatchOrder）。
pub fn delivery_batch(
    state: &mut PlayerState,
    slot_ids: &[String],
) -> Result<std::collections::BTreeMap<String, Vec<Bundle>>, RuleError> {
    let mut delivered = std::collections::BTreeMap::new();
    for slot_id in slot_ids {
        let Some(room) = state.get(&["building", "rooms", "TRADING", slot_id]) else {
            delivered.insert(slot_id.clone(), Vec::new());
            continue;
        };
        let Some(stock) = room.get("stock").and_then(Value::as_array) else {
            delivered.insert(slot_id.clone(), Vec::new());
            continue;
        };
        let orders = stock.clone();
        let mut gains = Vec::new();
        for order in &orders {
            gains.extend(settle_one(state, order)?);
        }
        if !orders.is_empty() {
            state.set_value(&tr_path(slot_id, "stock"), json!([]))?;
        }
        delivered.insert(slot_id.clone(), gains);
    }
    Ok(delivered)
}

/// 加速一笔订单：消耗无人机后立即结算（对应 accelerateOrder）。
pub fn accelerate_order(
    state: &mut PlayerState,
    constants: &TradingConstants,
    slot_id: &str,
    order_id: i64,
    cost: Option<i64>,
    package: Option<&dtnext_data::Package>,
) -> Result<AccelerateOutcome, RuleError> {
    let Some(room) = state.get(&["building", "rooms", "TRADING", slot_id]) else {
        return Ok(AccelerateOutcome::default());
    };
    let Some(stock) = room.get("stock").and_then(Value::as_array) else {
        return Ok(AccelerateOutcome::default());
    };
    let Some(index) = stock
        .iter()
        .position(|order| order.get("instId").and_then(Value::as_i64) == Some(order_id))
    else {
        return Ok(AccelerateOutcome::default());
    };
    let max_point = room
        .get("next")
        .and_then(|next| next.get("maxPoint"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let drone_cost = match cost.filter(|value| *value > 0) {
        Some(cost) => cost,
        None => {
            let unit = constants.drone_unit();
            let span = if max_point > 0 {
                max_point
            } else {
                unit
            };
            (span + unit - 1) / unit
        }
    }
    .max(1);
    let labor = state.get_i64(&["building", "status", "labor", "value"]).unwrap_or(0);
    if labor < drone_cost {
        return Ok(AccelerateOutcome {
            applied: false,
            drone_cost,
            gains: Vec::new(),
        });
    }
    let gains = settle_one(state, &stock[index])?;
    state.set_i64(
        &["building", "status", "labor", "value"],
        labor - drone_cost,
    )?;
    let mut rest = stock.clone();
    rest.remove(index);
    state.set_value(&tr_path(slot_id, "stock"), Value::Array(rest))?;
    // 任务事件：加速订单（参考实现 trading.ts 在结算成功后 emit AccelerateOrder）。
    if let Some(package) = package {
        let _ = crate::mission::on_accelerate_order(state, package);
    }
    Ok(AccelerateOutcome {
        applied: true,
        drone_cost,
        gains,
    })
}

/// `/building/changeStrategy` 的结果。
#[derive(Debug, Clone, PartialEq)]
pub struct StrategyOutcome {
    pub room_found: bool,
    pub changed: bool,
    /// 写入后的订单类型（房间不存在时原样返回请求值）。
    pub strategy: String,
}

/// `/building/changeStrategy`：直接写 `rooms.TRADING[slotId].strategy`。
///
/// 参考实现 changeStrategy 不做任何门控（连 `O_DIAMOND` 的等级校验都只在
/// changeSaleSolution 里）；这里保持一致，只保证房间存在。
pub fn change_strategy(
    state: &mut PlayerState,
    slot_id: &str,
    strategy: &str,
) -> Result<StrategyOutcome, RuleError> {
    let mut out = StrategyOutcome {
        room_found: false,
        changed: false,
        strategy: strategy.to_string(),
    };
    if slot_id.is_empty() {
        return Ok(out);
    }
    if state
        .get(&["building", "rooms", "TRADING", slot_id])
        .is_none()
    {
        return Ok(out);
    }
    out.room_found = true;
    let current = state
        .get_str(&tr_path(slot_id, "strategy"))
        .unwrap_or_default()
        .to_string();
    if current != strategy {
        state.set_value(
            &tr_path(slot_id, "strategy"),
            Value::from(strategy.to_string()),
        )?;
        out.changed = true;
    }
    Ok(out)
}

/// `/building/changeSaleSolution` 的结果。
#[derive(Debug, Clone, PartialEq)]
pub struct SaleSolutionOutcome {
    pub room_found: bool,
    pub changed: bool,
    /// 策略是否因为站级不足 `tradingStrategyUnlockLevel` 被忽略（O_DIAMOND）。
    pub strategy_locked: bool,
    pub strategy: String,
    pub stock_limit: Option<i64>,
}

/// `/building/changeSaleSolution`：写订单类型 `strategy` 与库存上限 `stockLimit`。
///
/// 客户端字段是 `BuildingChangeShopRequest{roomSlotId, stockIndex, targetFormulaId, solutionCount}`：
/// `targetFormulaId` → strategy、`solutionCount` → stockLimit（参考实现口径）。
/// 官方门控：`O_DIAMOND`（开采协力）需贸易站等级 ≥ `tradingStrategyUnlockLevel`（官方 3），
/// 未达标时忽略策略变更、库存上限照常生效。
pub fn change_sale_solution(
    state: &mut PlayerState,
    constants: &TradingConstants,
    slot_id: &str,
    strategy: Option<&str>,
    stock_limit: Option<i64>,
) -> Result<SaleSolutionOutcome, RuleError> {
    let mut out = SaleSolutionOutcome {
        room_found: false,
        changed: false,
        strategy_locked: false,
        strategy: strategy.unwrap_or_default().to_string(),
        stock_limit,
    };
    if slot_id.is_empty() {
        return Ok(out);
    }
    if state
        .get(&["building", "rooms", "TRADING", slot_id])
        .is_none()
    {
        return Ok(out);
    }
    out.room_found = true;
    if let Some(strategy) = strategy.filter(|value| !value.is_empty()) {
        let level = state
            .get_i64(&["building", "roomSlots", slot_id, "level"])
            .unwrap_or(0);
        let locked =
            strategy == "O_DIAMOND" && level < constants.strategy_unlock_level.max(1);
        if locked {
            out.strategy_locked = true;
        } else {
            let current = state
                .get_str(&tr_path(slot_id, "strategy"))
                .unwrap_or_default()
                .to_string();
            if current != strategy {
                state.set_value(
                    &tr_path(slot_id, "strategy"),
                    Value::from(strategy.to_string()),
                )?;
                out.changed = true;
            }
        }
    }
    if let Some(limit) = stock_limit.filter(|value| *value >= 0) {
        let current = state.get_i64(&tr_path(slot_id, "stockLimit")).unwrap_or(-1);
        if current != limit {
            state.set_i64(&tr_path(slot_id, "stockLimit"), limit)?;
            out.changed = true;
        }
    }
    Ok(out)
}

/// `/building/deleteOrder` 的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeleteOrderOutcome {
    pub room_found: bool,
    pub removed: bool,
    /// 删除后队列里剩余的订单数。
    pub remaining: usize,
}

/// `/building/deleteOrder`：按 `instId` 从 `stock` 移除一张订单（不结算、不返还）。
pub fn delete_order(
    state: &mut PlayerState,
    slot_id: &str,
    order_id: i64,
) -> Result<DeleteOrderOutcome, RuleError> {
    let mut out = DeleteOrderOutcome {
        room_found: false,
        removed: false,
        remaining: 0,
    };
    if slot_id.is_empty() {
        return Ok(out);
    }
    let Some(room) = state.get(&["building", "rooms", "TRADING", slot_id]) else {
        return Ok(out);
    };
    let Some(stock) = room.get("stock").and_then(Value::as_array) else {
        out.room_found = true;
        return Ok(out);
    };
    out.room_found = true;
    out.remaining = stock.len();
    let Some(index) = stock
        .iter()
        .position(|order| order.get("instId").and_then(Value::as_i64) == Some(order_id))
    else {
        return Ok(out);
    };
    let mut rest = stock.clone();
    rest.remove(index);
    state.set_value(&tr_path(slot_id, "stock"), Value::Array(rest.clone()))?;
    out.removed = true;
    out.remaining = rest.len();
    Ok(out)
}
