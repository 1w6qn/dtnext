//! 贸易站订单生成、交付和无人机加速。
//!
//! 时间与无人机语义以原生 TradingGainOrderSnapshot / LaborAccelStateBean 为准：
//! - 时间模型（PlayerBuildingTradingNext）：next = {order, processPoint, speed, maxPoint}，
//!   processPoint 是剩余工作量，按有效速度递减，归零生成订单并装入下一单工作量；
//!   有效速度 = 1 + room.buff.speed（buff.speed 由 room_speed 投影按在岗干员重算，
//!   真实存档实证：slot_24 0.78/1.78、slot_14 0.93/1.93、slot_6 0.48/1.48）。
//! - 贵金属订单：3003 x N -> 4001 x N*rate（rate 官方 500，building_data.goldItems["3003"]），
//!   常规交付数按内容包 `OrderRarity` 选择权重档（1 {2:100}、2 {2:60,3:40}、3 {2:30,3:50,4:20}），
//!   订单整周期随交付数变化：2/3/4 赤金 = 8640/12600/16560 秒（官方存档 next.maxPoint 实证）。
//! - 开采协力策略 O_DIAMOND：3141 x2 -> 4003 x20（官方 Lv3 策略）。
//! - 特殊订单：O_DIAMOND 优先；佩佩零交付 -> GOLD x2 rate，可露希尔 3003 x2 -> GOLD x3 rate；
//!   两者写 `special` 且不改变下一周期 `maxPoint`。
//! - 违约/投资订单：`trade_ord_law` 将交付数 <4 的普通赤金订单标记 breach，`trade_ord_against`
//!   追加赤金；非违约且 >3 的订单由 `trade_ord_long` 追加龙门币。
//! - 无人机加速只推进 next 所指的待生产订单，不交付 stock 中已完成的订单。

use std::collections::{BTreeMap, HashMap};

use super::skill_text::{first_signed_number, keyword_after, number_after, room_has_name};
use crate::building_skills::{active_buffs_with_slot_selection, buff_group_key, ActiveBuff};

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::room_speed::{stable_points, work_ratio};
use crate::RuleError;

mod long_bound;
pub use long_bound::{CrewOrderClock, CrewSeatCatalog, LongOrderBound};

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

/// 普通订单各档交付数权重；2.7.91 内容包仅给档位，权重取 PRTS 贸易站 r448466。
const DISTRIBUTION: [&[(i64, i64)]; 3] = [
    &[(2, 100)],
    &[(2, 60), (3, 40)],
    &[(2, 30), (3, 50), (4, 20)],
];

/// 贸易暖机阈值（秒）：α 3 小时、β 5 小时。
const WARMUP_ALPHA_SECONDS: i64 = 3 * 3600;
const WARMUP_BETA_SECONDS: i64 = 5 * 3600;
/// PRTS r448466 实测暖机峰值分布：α、α+α 与 α+β。α+β 的具体叠加模型未确认，按实测分布采样。
const WARMUP_ALPHA_DISTRIBUTION: &[(i64, i64)] = &[(4, 55), (3, 30), (2, 15)];
const WARMUP_ALPHA_ALPHA_DISTRIBUTION: &[(i64, i64)] = &[(4, 65), (3, 22), (2, 13)];
const WARMUP_BETA_DISTRIBUTION: &[(i64, i64)] = &[(4, 85), (3, 10), (2, 5)];

/// 订单整周期秒数（按交付赤金数；未知档回退 3 赤金档）。
const ORDER_SECONDS: [(i64, i64); 3] = [(2, 8640), (3, 12600), (4, 16560)];
const DEFAULT_ORDER_SECONDS: i64 = 12600;
const DIAMOND_ORDER_SECONDS: i64 = 7200;
const PEPE_ORDER_SECONDS: i64 = 16200;
const PEPE_FIXED_GAIN: i64 = 1000;
const CLOSURE_FIXED_GAIN: i64 = 1200;
const PENDING_ORDER_ENABLED: &[&str] = &["building", "fixedTradeOrders"];
const TRADE_INIT_ENABLED: &[&str] = &["building", "initTradeOrders"];
const LONG_ORDER_MOOD: &[&str] = &["building", "tradeLongOrderMood"];
const TRADE_ORDER_RARITY: &[&str] = &["building", "tradeOrderRarity"];
const TRADE_ORDER_DURATION_SCOPE: &[&str] = &["building", "tradeOrderDurationScope"];

pub fn order_rarity_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, TRADE_ORDER_RARITY).is_some()
}

pub fn enable_order_rarity(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    crate::ext::ext_set_i64(state, TRADE_ORDER_RARITY, now)?;
    Ok(())
}

pub fn order_duration_scope_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, TRADE_ORDER_DURATION_SCOPE).is_some()
}

pub fn enable_order_duration_scope(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    crate::ext::ext_set_i64(state, TRADE_ORDER_DURATION_SCOPE, now)?;
    Ok(())
}

pub fn long_order_mood_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, LONG_ORDER_MOOD).is_some()
}

pub fn enable_long_order_mood(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    crate::ext::ext_set_i64(state, LONG_ORDER_MOOD, now)?;
    Ok(())
}

pub fn fixed_orders_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, PENDING_ORDER_ENABLED).is_some()
}

pub fn enable_fixed_orders(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    if !fixed_orders_enabled(state) {
        crate::ext::ext_set_i64(state, PENDING_ORDER_ENABLED, now)?;
    }
    Ok(())
}

pub fn trade_init_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, TRADE_INIT_ENABLED).is_some()
}

pub fn enable_trade_init(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    crate::ext::ext_set_i64(state, TRADE_INIT_ENABLED, now)?;
    Ok(())
}

/// 贸易站结算/生成用到的内容包常数。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TradingConstants {
    pub gold_rate: i64,
    pub reduce_time_unit: i64,
    pub order_limits: [i64; 3],
    order_rarities: [i64; 3],
    /// 「开采协力」（O_DIAMOND）策略解锁需要的贸易站等级（官方 3）。
    pub strategy_unlock_level: i64,
}

impl Default for TradingConstants {
    fn default() -> Self {
        Self {
            gold_rate: DEFAULT_GOLD_RATE,
            reduce_time_unit: DEFAULT_REDUCE_TIME_UNIT,
            order_limits: DEFAULT_ORDER_LIMITS,
            order_rarities: [1, 2, 3],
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

    fn order_rarity(&self, level: i64) -> i64 {
        self.order_rarities[(level.clamp(1, 3) - 1) as usize]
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
                let Some(phase) = phases.table(i) else {
                    continue;
                };
                if let Some(limit) = phase.i64("OrderLimit").filter(|value| *value > 0) {
                    out.order_limits[i] = limit;
                }
                if let Some(rarity) = phase
                    .i64("OrderRarity")
                    .filter(|value| (1..=DISTRIBUTION.len() as i64).contains(value))
                {
                    out.order_rarities[i] = rarity;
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

/// 单笔加速（accelerateOrder）结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AccelerateOutcome {
    pub applied: bool,
    pub drone_cost: i64,
    pub gains: Vec<Bundle>,
}

pub fn tr_path<'a>(slot_id: &'a str, field: &'a str) -> [&'a str; 5] {
    ["building", "rooms", "TRADING", slot_id, field]
}

fn tr_next_path<'a>(slot_id: &'a str, field: &'a str) -> [&'a str; 6] {
    ["building", "rooms", "TRADING", slot_id, "next", field]
}

fn status_path<'a>(field: &'a str) -> [&'a str; 2] {
    ["status", field]
}

/// 原生 TradingGainOrderSnapshot 直接以 processPoint / speed 计算剩余时间。
/// 旧版本超过单笔上限的积压不是有效剩余量，恢复为一笔完整工作量。
fn stored_trading_remaining(point: f64, max_point: i64) -> f64 {
    if point.is_finite() && point >= 0.0 && point <= max_point as f64 {
        point
    } else {
        max_point as f64
    }
}

/// pending ID 与所有贸易站的成品/其它 pending 保持唯一；兼容旧版本把 next.order
/// 写成最后一张成品 ID 的存档。只读扫描不分配订单，也不改变订单序号。
fn trading_order_ids(state: &mut PlayerState, slot_id: &str) -> (i64, i64) {
    let current = state
        .get_i64(&["building", "rooms", "TRADING", slot_id, "next", "order"])
        .unwrap_or(-1);
    let mut ceiling = current.max(0);
    let mut collision = current < 0;
    for slot in state
        .object_keys(&["building", "rooms", "TRADING"])
        .unwrap_or_default()
    {
        if let Some(room) = state.get(&["building", "rooms", "TRADING", &slot]) {
            if let Some(other) = room
                .get("next")
                .and_then(|next| next.get("order"))
                .and_then(Value::as_i64)
            {
                ceiling = ceiling.max(other);
                collision |= slot != slot_id && other == current;
            }
            if let Some(stock) = room.get("stock").and_then(Value::as_array) {
                for id in stock
                    .iter()
                    .filter_map(|order| order.get("instId").and_then(Value::as_i64))
                {
                    ceiling = ceiling.max(id);
                    collision |= id == current;
                }
            }
        }
    }
    let pending = if collision {
        ceiling.saturating_add(1)
    } else {
        current
    };
    (pending, ceiling.max(pending))
}

/// 交付/删除腾位或加速后立即投影倒计时；不等待其它房间事件触发 building/sync。
pub fn refresh_trading_timeline(
    state: &mut PlayerState,
    constants: &TradingConstants,
    slot_ids: &[String],
    now: i64,
) -> Result<(), RuleError> {
    for slot in slot_ids {
        let Some(room) = state.get(&["building", "rooms", "TRADING", slot]) else {
            continue;
        };
        let level = state
            .get_i64(&["building", "roomSlots", slot, "level"])
            .unwrap_or(1);
        let limit = room
            .get("stockLimit")
            .and_then(Value::as_i64)
            .unwrap_or_else(|| constants.order_limit(level))
            .max(1);
        let stock_len = room.get("stock").and_then(Value::as_array).map(Vec::len);
        let next = room.get("next");
        let max_point = next
            .and_then(|next| next.get("maxPoint"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let working = room.get("state").and_then(Value::as_i64) == Some(1)
            && stock_len.is_some_and(|len| (len as i64) < limit)
            && max_point > 0;
        let complete = if working {
            let point = next
                .and_then(|next| next.get("processPoint"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let speed = next
                .and_then(|next| next.get("speed"))
                .and_then(Value::as_f64)
                .filter(|speed| speed.is_finite() && *speed > 0.0)
                .unwrap_or(1.0);
            let seconds = work_ratio(point.max(0.0), speed).ceil().max(1.0) as i64;
            now.saturating_add(seconds)
        } else {
            -1
        };
        state.set_i64(&tr_path(slot, "completeWorkTime"), complete)?;
    }
    let mut next_event = crate::next_daily_boundary(now);
    for room_type in state
        .object_keys(&["building", "rooms"])
        .unwrap_or_default()
    {
        for slot in state
            .object_keys(&["building", "rooms", &room_type])
            .unwrap_or_default()
        {
            if let Some(complete) =
                state.get_i64(&["building", "rooms", &room_type, &slot, "completeWorkTime"])
            {
                if complete > now {
                    next_event = next_event.min(complete);
                } else if complete >= 0 {
                    // 其它房间的到期工作尚未推进，安排一次严格未来的同步，
                    // 不能在贸易交付时把该事件吞到下一个日界。
                    next_event = next_event.min(now.saturating_add(1));
                }
            }
        }
    }
    state.set_i64(&["event", "building"], next_event)?;
    Ok(())
}

fn roll(uid: i64, inst_id: i64) -> f64 {
    let mut x = (uid as u64)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add((inst_id as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9));
    crate::random::next_f64(&mut x)
}

/// 从一张权重表抽交付数。
fn pick_from(table: &[(i64, i64)], value: f64) -> i64 {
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

/// 按暖机激活人数选择订单交付数分布。
fn pick_count(rarity: i64, alpha: i64, beta: i64, value: f64) -> i64 {
    if beta >= 1 {
        return pick_from(WARMUP_BETA_DISTRIBUTION, value);
    }
    if alpha >= 2 {
        return pick_from(WARMUP_ALPHA_ALPHA_DISTRIBUTION, value);
    }
    if alpha == 1 {
        return pick_from(WARMUP_ALPHA_DISTRIBUTION, value);
    }
    pick_from(DISTRIBUTION[(rarity - 1) as usize], value)
}

/// 交付数对应的订单整周期秒数。
fn order_seconds(count: i64) -> i64 {
    ORDER_SECONDS
        .iter()
        .find(|(gold, _)| *gold == count)
        .map(|(_, seconds)| *seconds)
        .unwrap_or(DEFAULT_ORDER_SECONDS)
}

/// 固定收益特殊订单；新版在开始计时时确定 `maxPoint`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpecialOrder {
    Pepe,
    Closure,
}

/// 当前贸易站订单生成特征：特殊订单、违约与龙门币加成。
#[derive(Debug, Clone, Copy, Default)]
struct TradeOrderTraits {
    special: Option<SpecialOrder>,
    law: bool,
    against_extra: i64,
    long_bonus: i64,
    force_two: bool,
    /// Use the post-skill delivery count for fixed-order duration after the WAL boundary.
    duration_uses_final_count: bool,
    warmup_alpha: i64,
    warmup_beta: i64,
    use_order_rarity: bool,
}

impl TradeOrderTraits {
    fn apply_gain_buff(&mut self, buff: &ActiveBuff) {
        if buff.buff_id.starts_with("trade_ord_against") {
            self.against_extra = self
                .against_extra
                .max(number_after(&buff.description, "额外").unwrap_or(0));
        } else if buff.buff_id.starts_with("trade_ord_long") {
            self.long_bonus = self
                .long_bonus
                .max(number_after(&buff.description, "龙门币收益").unwrap_or(0));
        }
    }
}

/// 当前贸易站在岗干员提供的订单生成特征；佩佩优先于可露希尔。
fn trade_order_traits(
    state: &mut PlayerState,
    package: Option<&Package>,
    slot_id: &str,
) -> TradeOrderTraits {
    let Some(package) = package else {
        return TradeOrderTraits::default();
    };
    let mut traits = TradeOrderTraits {
        use_order_rarity: order_rarity_enabled(state),
        duration_uses_final_count: order_duration_scope_enabled(state),
        ..TradeOrderTraits::default()
    };
    let Some(members) = state
        .get(&["building", "roomSlots", slot_id, "charInstIds"])
        .and_then(|value| value.as_array().cloned())
    else {
        return traits;
    };
    let highest_per_slot = crate::accrue::building_clock(state).is_some();
    let mut pepe = false;
    let mut closure = false;
    for inst in members
        .iter()
        .filter_map(Value::as_i64)
        .filter(|inst| *inst > 0)
    {
        let key = inst.to_string();
        let Some(char_id) = state.get_str(&["troop", "chars", &key, "charId"]) else {
            continue;
        };
        let level = state
            .get_i64(&["troop", "chars", &key, "level"])
            .unwrap_or(1);
        let phase = state
            .get_i64(&["troop", "chars", &key, "evolvePhase"])
            .unwrap_or(0);
        let ap = crate::mood::read_building_ap(state, &key).unwrap_or(crate::mood::MAX_AP as f64);
        let warmup_sec = state
            .get_i64(&["building", "chars", &key, "warmupSec"])
            .unwrap_or(0);
        let buffs = active_buffs_with_slot_selection(
            package,
            &char_id,
            level,
            phase,
            "TRADING",
            ap <= 0.0,
            highest_per_slot,
        );
        let mut warmup_alpha = false;
        let mut warmup_beta = false;
        for buff in buffs {
            let id = buff.buff_id.as_str();
            traits.apply_gain_buff(&buff);
            if id.starts_with("trade_ord_pepe") {
                pepe = true;
            } else if id.starts_with("trade_ord_closure") {
                closure = true;
            } else if id.starts_with("trade_ord_law") {
                traits.law = true;
            } else if buff_group_key(id) == "trade_ord_spd&wt" {
                traits.force_two = true;
            } else if id.starts_with("trade_ord_wt&cost") {
                if id.contains("[01") {
                    warmup_beta = true;
                } else if id.contains("[00") {
                    warmup_alpha = true;
                }
            }
        }
        if warmup_beta && warmup_sec >= WARMUP_BETA_SECONDS {
            traits.warmup_beta += 1;
        } else if warmup_alpha && warmup_sec >= WARMUP_ALPHA_SECONDS {
            traits.warmup_alpha += 1;
        }
    }
    traits.special = if pepe {
        Some(SpecialOrder::Pepe)
    } else if closure {
        Some(SpecialOrder::Closure)
    } else {
        None
    };
    traits
}

/// 生成一笔订单；普通贵金属订单会把下一周期的 maxPoint 改成本单的整周期。
fn generate_order(
    uid: i64,
    inst_id: i64,
    level: i64,
    strategy: &str,
    traits: TradeOrderTraits,
    constants: &TradingConstants,
    max_point: &mut i64,
    fixed: bool,
) -> Value {
    if strategy == "O_DIAMOND" {
        if fixed {
            *max_point = DIAMOND_ORDER_SECONDS;
        }
        return json!({
            "instId": inst_id,
            "delivery": [{ "id": "3141", "type": "MATERIAL", "count": 2 }],
            "type": "O_DIAMOND",
            "gain": { "id": "4003", "type": "DIAMOND_SHD", "count": 20 },
            "buff": [],
        });
    }
    if traits.special == Some(SpecialOrder::Pepe) {
        if fixed {
            *max_point = PEPE_ORDER_SECONDS;
        }
        return json!({
            "instId": inst_id,
            "delivery": [],
            "type": "O_GOLD",
            "gain": { "id": "4001", "type": "GOLD", "count": if fixed { PEPE_FIXED_GAIN } else { constants.gold_rate * 2 } },
            "buff": [],
            "special": "pepe",
        });
    }
    if traits.special == Some(SpecialOrder::Closure) {
        if fixed {
            *max_point = order_seconds(2);
        }
        return json!({
            "instId": inst_id,
            "delivery": [{ "id": "3003", "type": "MATERIAL", "count": 2 }],
            "type": "O_GOLD",
            "gain": { "id": "4001", "type": "GOLD", "count": if fixed { CLOSURE_FIXED_GAIN } else { constants.gold_rate * 3 } },
            "buff": [],
            "special": "closure",
        });
    }
    let rarity = if fixed && traits.use_order_rarity {
        constants.order_rarity(level)
    } else {
        level.clamp(1, 3)
    };
    let mut count = pick_count(
        rarity,
        traits.warmup_alpha,
        traits.warmup_beta,
        roll(uid, inst_id),
    );
    let duration_count = count;
    let forced = fixed && traits.force_two;
    let mut special = None;
    if forced {
        count = 2;
    } else if traits.law && count < 4 {
        special = Some("breach");
        count = count.saturating_add(traits.against_extra.max(0));
    }
    let gain_bonus = if !forced && special.is_none() && count > 3 {
        traits.long_bonus.max(0)
    } else {
        0
    };
    // Older fixed-order WAL keeps the pre-skill cycle length for forced-two orders.
    let duration_count = if fixed && !(traits.force_two && traits.duration_uses_final_count) {
        duration_count
    } else {
        count
    };
    *max_point = order_seconds(duration_count);
    let mut order = json!({
        "instId": inst_id,
        "delivery": [{ "id": "3003", "type": "MATERIAL", "count": count }],
        "type": "O_GOLD",
        "gain": {
            "id": "4001",
            "type": "GOLD",
            "count": count * constants.gold_rate + gain_bonus,
        },
        "buff": [],
    });
    if let Some(special) = special {
        order["special"] = json!(special);
    }
    order
}

fn pending_path(slot: &str) -> [&str; 3] {
    ["building", "pendingTrade", slot]
}

fn fixed_order(state: &mut PlayerState, slot: &str, id: i64) -> Option<Value> {
    if !fixed_orders_enabled(state) {
        return None;
    }
    crate::ext::ext_get(state, &pending_path(slot))
        .filter(|order| order["instId"].as_i64() == Some(id))
}

/// At a same-time, unaccelerated Gold reassignment, this pending job
/// prevents the outgoing crew from locking a *distinct* next job. The
/// caller must not allow sales or strategy changes before the visit ends.
pub fn has_blocking_opening_lock(state: &mut PlayerState, slot: &str, start: i64) -> bool {
    if !crate::accrue::building_clock(state).is_some_and(|clock| clock >= start) {
        return false;
    }
    let Some(room) = state.get(&["building", "rooms", "TRADING", slot]) else { return false; };
    if room["strategy"].as_str() != Some("O_GOLD") ||
        !room["lastUpdateTime"].as_i64().is_some_and(|clock| clock >= start)
    {
        return false;
    }
    let next = &room["next"];
    let Some(id) = next["order"].as_i64().filter(|&id| (0..i64::MAX).contains(&id)) else { return false; };
    let Some(max) = next["maxPoint"].as_i64().filter(|&value| value > 0) else { return false; };
    if !next["processPoint"].as_f64().is_some_and(|p| p.is_finite() && p > 0.0 && p <= max as f64) {
        return false;
    }
    trading_order_ids(state, slot).0 == id
        && fixed_order(state, slot, id).is_some_and(|o| o["type"].as_str() == Some("O_GOLD"))
}

#[cfg(test)]
mod opening_lock_tests {
    use super::*;

    #[test]
    fn only_a_matching_positive_clock_blocks_the_transient_lock() {
        let mut state = PlayerState::from_save_str(r#"{"building":{"rooms":{"TRADING":{
            "a":{"strategy":"O_GOLD","lastUpdateTime":15,"stock":[],"next":{"order":12,"processPoint":3000,"maxPoint":8640}},
            "b":{"stock":[],"next":{"order":13}}
        }}}}"#).unwrap();
        crate::ext::ext_set_i64(&mut state, &["building", "elapsedThrough"], 10).unwrap();
        enable_fixed_orders(&mut state, 10).unwrap();
        crate::ext::ext_set(&mut state, &pending_path("a"), json!({"instId":12,"type":"O_GOLD"})).unwrap();
        assert!(has_blocking_opening_lock(&mut state, "a", 10));
        assert!(!has_blocking_opening_lock(&mut state, "a", 11));
        state.set_i64(&["building", "rooms", "TRADING", "b", "next", "order"], 12).unwrap();
        assert!(!has_blocking_opening_lock(&mut state, "a", 10));
        state.set_i64(&["building", "rooms", "TRADING", "b", "next", "order"], 13).unwrap();
        state.set_i64(&["building", "rooms", "TRADING", "a", "next", "processPoint"], 0).unwrap();
        assert!(!has_blocking_opening_lock(&mut state, "a", 10));
    }
}


fn order_rate(order: Option<&Value>, bonus: f64) -> f64 {
    if order.is_some_and(|order| order["special"].as_str() == Some("pepe")) {
        1.0
    } else {
        (1.0 + bonus).max(0.01)
    }
}

pub fn current_order_rate(state: &mut PlayerState, slot: &str, bonus: f64) -> f64 {
    let pending = state.get_i64(&["building", "rooms", "TRADING", slot, "next", "order"]);
    let order = pending.and_then(|id| fixed_order(state, slot, id));
    order_rate(order.as_ref(), bonus)
}

/// Under the versioned clock, only a locked, in-production long gold order qualifies.
pub(crate) fn long_order_mood_applies(state: &mut PlayerState, slot: &str) -> bool {
    if state.get_i64(&tr_path(slot, "state")) != Some(1) {
        return false;
    }
    let Some(stock) = state.array_len(&tr_path(slot, "stock")) else {
        return false;
    };
    let level = state.get_i64(&["building", "roomSlots", slot, "level"]).unwrap_or(1);
    let limit = state.get_i64(&tr_path(slot, "stockLimit"))
        .unwrap_or_else(|| TradingConstants::default().order_limit(level))
        .max(1);
    if stock as i64 >= limit {
        return false;
    }
    let pending = state.get_i64(&tr_next_path(slot, "order"));
    pending.and_then(|id| fixed_order(state, slot, id)).is_some_and(|order| {
        order["type"].as_str() == Some("O_GOLD")
            && order.get("special").is_none()
            && order["delivery"].as_array().is_some_and(|items| {
                items.iter().any(|item| {
                    item["id"].as_str() == Some("3003")
                        && item["count"].as_i64().is_some_and(|count| count > 3)
                })
            })
    })
}

const PRODUCTION_IDLE: &[&str] = &["building", "productionIdleSince"];

pub fn production_idle_enabled(state: &mut PlayerState) -> bool {
    crate::ext::ext_get_i64(state, PRODUCTION_IDLE).is_some()
}

pub fn enable_production_idle(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    crate::ext::ext_set_i64(state, PRODUCTION_IDLE, now)?;
    Ok(())
}

// PRTS《贸易站》：进驻后才开始获取订单。换班前按旧速率推进，换班后
// 只改变计时状态与时间锚，保留已确定的订单、剩余工作量和已有库存。
fn refresh_staffing(state: &mut PlayerState, slot: &str, now: i64) -> Result<bool, RuleError> {
    let Some(current @ (0 | 1)) = state.get_i64(&tr_path(slot, "state")) else {
        return Ok(false);
    };
    let Some(row) = state.get(&["building", "roomSlots", slot]) else { return Ok(false) };
    if row["roomId"].as_str() != Some("TRADING") {
        return Ok(false);
    }
    let level = crate::construction::completed_slot_level(
        row["state"].as_i64().unwrap_or_default(), row["level"].as_i64().unwrap_or_default(),
    );
    let running = level > 0 && row["charInstIds"].as_array().into_iter().flatten()
        .any(|id| id.as_i64().is_some_and(|id| id > 0));
    if !running {
        state.set_i64(&tr_path(slot, "completeWorkTime"), -1)?;
        if state.contains(&tr_next_path(slot, "speed")) {
            state.set_f64(&tr_next_path(slot, "speed"), 0.0)?;
        }
    }
    if current == i64::from(running) {
        return Ok(false);
    }
    let anchor = state.get_i64(&tr_path(slot, "lastUpdateTime")).unwrap_or(now).max(now);
    state.set_i64(&tr_path(slot, "lastUpdateTime"), anchor)?;
    state.set_i64(&tr_path(slot, "state"), i64::from(running))?;
    Ok(true)
}

pub(crate) fn idle(state: &mut PlayerState, slot: &str) -> bool {
    if state.get_i64(&tr_path(slot, "state")) != Some(1) {
        return true;
    }
    state.get_i64(&tr_path(slot, "stockLimit"))
        .zip(state.array_len(&tr_path(slot, "stock")))
        .is_some_and(|(limit, len)| len as i64 >= limit.max(1))
}

/// 建成并进驻的空白贸易站从当前时刻开始首单；已有订单在生效阵容确定后锁定。
pub fn prepare_fixed_orders(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    if !fixed_orders_enabled(state) {
        return Ok(());
    }
    let constants = load_trading_constants(package);
    let uid = state.get_i64(&status_path("uid")).unwrap_or(0);
    let mut slots = state
        .object_keys(&["building", "rooms", "TRADING"])
        .unwrap_or_default();
    slots.sort_unstable();
    let initialize = now > 0 && trade_init_enabled(state);
    let mut started = Vec::new();
    let staffing = production_idle_enabled(state);
    for slot in slots {
        let switched = staffing && refresh_staffing(state, &slot, now)?;
        if switched {
            started.push(slot.clone());
        }
        if state.get_i64(&tr_path(&slot, "state")) != Some(1) {
            continue;
        }
        let level = state
            .get_i64(&["building", "roomSlots", &slot, "level"])
            .unwrap_or(1);
        if initialize
            && state.get_str(&["building", "roomSlots", &slot, "roomId"]).as_deref()
                == Some("TRADING")
            && state.get_i64(&["building", "roomSlots", &slot, "state"]) == Some(2)
            && !state.contains(&tr_path(&slot, "next"))
            && !state.contains(&tr_path(&slot, "stock"))
        {
            let strategy = tr_path(&slot, "strategy");
            if state.get_str(&strategy).is_none() {
                state.set_value(&strategy, json!("O_GOLD"))?;
            }
            let limit = tr_path(&slot, "stockLimit");
            if state.get_i64(&limit).is_none() {
                state.set_i64(&limit, constants.order_limit(level))?;
            }
            state.set_value(&tr_path(&slot, "stock"), Value::Array(Vec::new()))?;
            state.set_i64(&tr_path(&slot, "lastUpdateTime"), now)?;
            state.set_i64(&tr_next_path(&slot, "maxPoint"), DEFAULT_ORDER_SECONDS)?;
            state.set_i64(&tr_next_path(&slot, "processPoint"), DEFAULT_ORDER_SECONDS)?;
            if !switched {
                started.push(slot.clone());
            }
        }
        let Some(room) = state.get(&["building", "rooms", "TRADING", &slot]) else {
            continue;
        };
        let limit = room["stockLimit"]
            .as_i64()
            .unwrap_or_else(|| constants.order_limit(level))
            .max(1);
        let Some(stock) = room["stock"].as_array() else {
            continue;
        };
        let Some(max_point) = room["next"]["maxPoint"]
            .as_i64()
            .filter(|points| *points > 0)
        else {
            continue;
        };
        let (pending, _) = trading_order_ids(state, &slot);
        let mut plan = fixed_order(state, &slot, pending);
        let point = stored_trading_remaining(
            room["next"]["processPoint"].as_f64().unwrap_or(0.0),
            max_point,
        );
        if plan.is_none() && point == max_point as f64 && (stock.len() as i64) < limit {
            let mut work = max_point;
            let traits = trade_order_traits(state, Some(package), &slot);
            let strategy = room["strategy"].as_str().unwrap_or("O_GOLD");
            let order = generate_order(
                uid, pending, level, strategy, traits, &constants, &mut work, true,
            );
            state.set_i64(&tr_next_path(&slot, "order"), pending)?;
            state.set_i64(&tr_next_path(&slot, "processPoint"), work)?;
            state.set_i64(&tr_next_path(&slot, "maxPoint"), work)?;
            crate::ext::ext_set(state, &pending_path(&slot), order.clone())?;
            plan = Some(order);
        }
        let bonus = room["buff"]["speed"].as_f64().unwrap_or(0.0);
        state.set_f64(
            &tr_next_path(&slot, "speed"),
            order_rate(plan.as_ref(), bonus),
        )?;
    }
    if !started.is_empty() {
        refresh_trading_timeline(state, &constants, &started, now)?;
    }
    Ok(())
}

/// 从描述中解析订单上限的带符号增量（`订单上限+5` / `订单上限-6`）。
fn direct_order_limit_points(description: &str) -> Option<i64> {
    let (_, rest) = description.split_once("订单上限")?;
    let tag = rest
        .find("<@cc.vup>")
        .map(|p| (p, "<@cc.vup>"))
        .or_else(|| rest.find("<@cc.vdown>").map(|p| (p, "<@cc.vdown>")));
    if let Some((start, tag)) = tag {
        let tail = &rest[start + tag.len()..];
        tail[..tail.find('<')?].trim().parse().ok()
    } else {
        first_signed_number(rest)
    }
}

pub(crate) fn named_order_limit(buff: &ActiveBuff) -> Option<(&str, i64)> {
    if !buff.buff_id.starts_with("control_meeting&ord") {
        return None;
    }
    let (_, clause) = buff.description.split_once("；当<@cc.kw>")?;
    let (name, _) = clause.split_once("</>入驻贸易站时")?;
    Some((name, direct_order_limit_points(clause)?))
}

pub(crate) fn static_order_limit(buff: &ActiveBuff, level: i64) -> Option<i64> {
    let id = buff.buff_id.as_str();
    let desc = buff.description.as_str();
    if id.starts_with("trade_ord_limit_count")
        || id.starts_with("trade_ord_limit_diff")
        || id.starts_with("trade_ord_spd_variable")
        || !desc.contains("订单上限")
    {
        None
    } else if id.starts_with("trade_ord_limit&trade&lv") {
        Some(number_after(desc, "每级").unwrap_or(0).saturating_mul(level))
    } else {
        Some(direct_order_limit_points(desc).unwrap_or(0))
    }
}

/// 固定站级、座位和干员练度时，任意合法排班的订单上限及新单龙门币收益上界。
/// 使用已启用业务时钟的技能选档。导入的库存、已锁定订单和未刷新上限由调用者另计。
pub fn order_envelope(
    package: &Package,
    state: &mut PlayerState,
    constants: &TradingConstants,
    level: i64,
    seats: usize,
) -> Option<(i64, i64)> {
    crate::accrue::building_clock(state)?;
    if !(1..=3).contains(&level) || constants.gold_rate <= 0 {
        return None;
    }
    let mut traders = Vec::new();
    let mut control = Vec::new();
    let mut gains = TradeOrderTraits::default();
    for inst in state.object_keys(&["troop", "chars"])? {
        let id = state.get_str(&["troop", "chars", &inst, "charId"])?;
        let lv = state
            .get_i64(&["troop", "chars", &inst, "level"])
            .unwrap_or(1);
        let phase = state
            .get_i64(&["troop", "chars", &inst, "evolvePhase"])
            .unwrap_or(0);
        let skills = |room| {
            active_buffs_with_slot_selection(package, &id, lv, phase, room, false, true)
        };
        // 放宽同站条件和同组互斥，动态降上限与负加成均不计。
        let mut bonus = 0_i64;
        for buff in skills("TRADING") {
            gains.apply_gain_buff(&buff);
            bonus = bonus.checked_add(static_order_limit(&buff, level).unwrap_or(0).max(0))?;
        }
        control.extend(skills("CONTROL").into_iter().filter(|buff| {
            named_order_limit(buff).is_some() || crate::mood::control_trade_limit(buff) > 0
        }));
        traders.push((id, bonus));
    }
    // 假设所有正向中枢技能可同时启用。指定干员的全房最大值也可按匹配人数累加。
    for (id, bonus) in &mut traders {
        for buff in &control {
            if let Some((name, value)) = named_order_limit(buff) {
                if room_has_name(package, std::slice::from_ref(id), name) {
                    *bonus = bonus.checked_add(value.max(0))?;
                }
            } else if crate::mood::matches_described_faction(package, id, &buff.description) {
                *bonus = bonus.checked_add(crate::mood::control_trade_limit(buff))?;
            }
        }
    }
    traders.sort_unstable_by_key(|&(_, bonus)| std::cmp::Reverse(bonus));
    let limit = traders.into_iter().take(seats).try_fold(
        constants.order_limit(level),
        |sum, (_, bonus)| sum.checked_add(bonus),
    )?;

    // 导入的计时中订单可能走非固定分支，特殊单同时覆盖固定收益和按汇率结算。
    let rate = constants.gold_rate;
    let mut gain = PEPE_FIXED_GAIN
        .max(CLOSURE_FIXED_GAIN)
        .max(rate.checked_mul(3)?);
    for &(count, _) in DISTRIBUTION
        .into_iter()
        .chain([
            WARMUP_ALPHA_DISTRIBUTION,
            WARMUP_ALPHA_ALPHA_DISTRIBUTION,
            WARMUP_BETA_DISTRIBUTION,
        ])
        .flatten()
    {
        let value = if count < 4 {
            count.checked_add(gains.against_extra)?.checked_mul(rate)?
        } else {
            count.checked_mul(rate)?.checked_add(gains.long_bonus)?
        };
        gain = gain.max(value);
    }
    Some((limit, gain))
}

/// 按当前贸易站排班重算订单上限：基础站级上限 + 技能增量，并写 `buff.limit` / `stockLimit`。
///
/// 只消费可静态求值的订单上限增量。`trade_ord_limit_count` / `trade_ord_limit_diff` 的
/// 实时降上限与订单效率由 `room_speed` 在固定效率汇总后求值；`trade_ord_spd_variable*` 消费最终 `buff.limit`。
pub(crate) fn apply_trade_limit_projection(
    state: &mut PlayerState,
    slots: &[(String, String, i64, Vec<i64>)],
    active: &HashMap<i64, Vec<ActiveBuff>>,
    char_ids: &HashMap<i64, String>,
    package: &Package,
    control: Option<&crate::mood::ControlProjection>,
) -> Result<usize, RuleError> {
    let constants = load_trading_constants(package);
    let central_order_buffs: Vec<_> = if crate::accrue::building_clock(state).is_some()
        || crate::mood::control_static_skill_scope_enabled(state)
    {
        slots
            .iter()
            .filter(|(_, room, _, _)| room == "CONTROL")
            .flat_map(|(_, _, _, members)| members)
            .filter_map(|inst| active.get(inst))
            .flatten()
            .filter_map(named_order_limit)
            .collect()
    } else {
        Vec::new()
    };
    let mut written = 0;
    for (slot_id, room_type, level, members) in slots {
        if room_type != "TRADING" {
            continue;
        }
        let room_chars: Vec<String> = members
            .iter()
            .filter_map(|inst| char_ids.get(inst).cloned())
            .collect();
        let mut bonus = central_order_buffs
            .iter()
            .filter(|(name, _)| room_has_name(package, &room_chars, name))
            .map(|(_, bonus)| *bonus)
            .max()
            .unwrap_or(0);
        bonus = bonus.saturating_add(
            control
                .and_then(|projection| projection.room_products.get(slot_id))
                .map_or(0, |room| room.order_limit),
        );
        for inst in members {
            let Some(buffs) = active.get(inst) else {
                continue;
            };
            // 同组取最高只在单名干员内生效；不同干员的同族 +5 必须跨人求和。
            let mut best: BTreeMap<String, i64> = BTreeMap::new();
            for buff in buffs {
                let id = buff.buff_id.as_str();
                let desc = buff.description.as_str();
                let Some(mut value) = static_order_limit(buff, *level) else {
                    continue;
                };
                if desc.contains("当与") {
                    let matched = keyword_after(desc, "当与")
                        .is_some_and(|name| room_has_name(package, &room_chars, name));
                    if !matched {
                        value = 0;
                    }
                }
                let group = buff_group_key(id).to_string();
                let entry = best.entry(group).or_insert(i64::MIN);
                // 同组多档（如锏 +20%/-2 与 +25%/-6）按绝对增量取最高档；
                // 若按有符号最大值会比较成 -2，反而选错低档。
                if *entry == i64::MIN || value.abs() > entry.abs() {
                    *entry = value;
                }
            }
            bonus = bonus.saturating_add(
                best.values()
                    .copied()
                    .filter(|value| *value != i64::MIN)
                    .sum::<i64>(),
            );
        }
        let limit = constants.order_limit(*level).saturating_add(bonus).max(1);
        let base = ["building", "rooms", "TRADING", slot_id.as_str(), "buff"];
        let limit_path: Vec<&str> = base.iter().copied().chain(["limit"]).collect();
        if state.get_i64(&limit_path).unwrap_or(i64::MIN) != bonus {
            state.set_i64(&limit_path, bonus)?;
            written += 1;
        }
        let stock_path = tr_path(slot_id, "stockLimit");
        if state.get_i64(&stock_path).unwrap_or(i64::MIN) != limit {
            state.set_i64(&stock_path, limit)?;
            written += 1;
        }
    }
    Ok(written)
}

/// 推进所有在岗贸易站的订单时间模型（对应参考实现 _accrueTrading）。
///
/// 每 tick 走「只读写标量叶子」的快路径：房间对象（stock 队列 + next）的
/// serde_json 克隆/重建约 15-25µs/间，而绝大多数 tick 只推进 processPoint 与
/// lastUpdateTime。只有真的需要生成新订单（进度到阈值且库存未满）时才回落到
/// 对象级慢路径，最终状态与旧实现一致。
/// 生成订单时可从内容包读取特殊订单技能。
pub fn accrue_trading_with_package(
    state: &mut PlayerState,
    constants: &TradingConstants,
    package: Option<&Package>,
    now: i64,
) -> Result<TradingAccrual, RuleError> {
    let mut out = TradingAccrual::default();
    let Some(mut slots) = state.object_keys(&["building", "rooms", "TRADING"]) else {
        return Ok(out);
    };
    let fixed = fixed_orders_enabled(state);
    if fixed {
        slots.sort_unstable();
    }
    let uid = state.get_i64(&status_path("uid")).unwrap_or(0);
    let staffing = production_idle_enabled(state);
    for slot_id in slots {
        let slot = slot_id.as_str();
        if staffing && refresh_staffing(state, slot, now)? {
            out.rooms_advanced += 1;
        }
        if state.get_str(&["building", "roomSlots", slot, "roomId"]).as_deref() != Some("TRADING") {
            continue;
        }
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
            .unwrap_or_else(|| constants.order_limit(level))
            .max(1);
        // stockLimit 是站级有效上限（基础 + 干员订单上限加成），不能逐 tick 钳回基础值，
        // 否则订单上限技能和官服导入档会在下一次 tick 被抹掉。
        let limit = stored_limit;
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
        let stored_point = state
            .get_f64(&["building", "rooms", "TRADING", slot, "next", "processPoint"])
            .unwrap_or(0.0);
        let process_point = stored_trading_remaining(stored_point, max_point);
        let mut normalized = false;
        if stored_point != process_point {
            normalized |= state.set_f64(
                &["building", "rooms", "TRADING", slot, "next", "processPoint"],
                process_point,
            )?;
        }
        let (pending, _) = trading_order_ids(state, slot);
        normalized |= state.set_i64(
            &["building", "rooms", "TRADING", slot, "next", "order"],
            pending,
        )?;
        let last_update = state
            .get_i64(&["building", "rooms", "TRADING", slot, "lastUpdateTime"])
            .unwrap_or(now);
        let eff_speed = current_order_rate(state, slot, buff_speed);
        let elapsed = now.saturating_sub(last_update);
        if stock_len as i64 >= limit {
            // 满队列时停工；更新时间基线，交付后不能兑现满仓期间的时间。
            if process_point <= 0.0 {
                normalized |= state.set_f64(
                    &["building", "rooms", "TRADING", slot, "next", "processPoint"],
                    max_point as f64,
                )?;
            }
            normalized |= state.set_i64(&tr_path(slot, "lastUpdateTime"), now.max(last_update))?;
            normalized |= state.set_i64(&tr_path(slot, "completeWorkTime"), -1)?;
            normalized |= state.set_f64(
                &["building", "rooms", "TRADING", slot, "next", "speed"],
                eff_speed,
            )?;
            if normalized {
                out.rooms_advanced += 1;
            }
            continue;
        }
        if elapsed > 0 || process_point <= 0.0 {
            let progressed = stable_points(process_point - elapsed.max(0) as f64 * eff_speed, max_point as f64);
            if progressed <= 0.0
                || (fixed
                    && process_point == max_point as f64
                    && fixed_order(state, slot, pending).is_none())
            {
                // 要生成新订单：走对象级慢路径（重读房间并重建 next/stock）。
                accrue_trading_slot_objects(
                    state, constants, package, now, uid, slot, 0.0, &mut out,
                )?;
                continue;
            }
            state.set_f64(
                &["building", "rooms", "TRADING", slot, "next", "processPoint"],
                progressed,
            )?;
            state.set_i64(
                &["building", "rooms", "TRADING", slot, "lastUpdateTime"],
                now,
            )?;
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
            normalized |= state.set_f64(
                &["building", "rooms", "TRADING", slot, "next", "speed"],
                eff_speed,
            )?;
        }
        if normalized && elapsed <= 0 {
            out.rooms_advanced += 1;
        }
    }
    Ok(out)
}

/// 贸易站对象级结算（生成新订单时才走）：整对象读改，语义对齐参考实现。
fn accrue_trading_slot_objects(
    state: &mut PlayerState,
    constants: &TradingConstants,
    package: Option<&Package>,
    now: i64,
    uid: i64,
    slot_id: &str,
    additional_point: f64,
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
        .unwrap_or_else(|| constants.order_limit(level))
        .max(1);
    let limit = stored_limit;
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
    let stored_point = next
        .get("processPoint")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let mut process_point = stored_trading_remaining(stored_point, max_point);
    let last_update = obj
        .get("lastUpdateTime")
        .and_then(Value::as_i64)
        .unwrap_or(now);
    let strategy = obj
        .get("strategy")
        .and_then(Value::as_str)
        .unwrap_or("O_GOLD")
        .to_string();
    let (mut pending, mut id_ceiling) = trading_order_ids(state, slot_id);
    let fixed = fixed_orders_enabled(state);
    let mut plan = fixed_order(state, slot_id, pending);
    let mut eff_speed = order_rate(plan.as_ref(), buff_speed);
    let mut changed =
        stored_point != process_point || next.get("order").and_then(Value::as_i64) != Some(pending);
    if next.get("speed").and_then(Value::as_f64) != Some(eff_speed) {
        next.insert("speed".to_string(), json!(eff_speed));
        changed = true;
    }
    let elapsed = now.saturating_sub(last_update);
    if elapsed > 0 || additional_point > 0.0 || process_point <= 0.0 {
        changed = true;
        if (stock.len() as i64) < limit && !fixed {
            process_point -= elapsed.max(0) as f64 * eff_speed + additional_point;
            let traits = trade_order_traits(state, package, slot_id);
            while process_point <= 0.0 && (stock.len() as i64) < limit {
                stock.push(generate_order(
                    uid,
                    pending,
                    level,
                    &strategy,
                    traits,
                    constants,
                    &mut max_point,
                    false,
                ));
                out.orders_generated += 1;
                process_point += max_point as f64;
                id_ceiling = id_ceiling.saturating_add(1);
                pending = id_ceiling;
            }
            if stock.len() as i64 >= limit {
                process_point = max_point as f64;
            }
        } else if (stock.len() as i64) < limit {
            let traits = trade_order_traits(state, package, slot_id);
            if plan.is_none() && process_point == max_point as f64 {
                plan = Some(generate_order(
                    uid,
                    pending,
                    level,
                    &strategy,
                    traits,
                    constants,
                    &mut max_point,
                    true,
                ));
                process_point = max_point as f64;
                eff_speed = order_rate(plan.as_ref(), buff_speed);
            }
            let mut seconds_left = elapsed.max(0) as f64;
            process_point -= additional_point;
            while (stock.len() as i64) < limit {
                let left = stable_points(process_point - seconds_left * eff_speed, max_point as f64);
                if left > 0.0 {
                    process_point = left;
                    break;
                }
                seconds_left -= work_ratio(process_point, eff_speed).max(0.0).ceil();
                stock.push(plan.take().unwrap_or_else(|| {
                    // 导入时已在计时的旧单没有锁定内容，仍沿用旧生成规则。
                    generate_order(
                        uid,
                        pending,
                        level,
                        &strategy,
                        traits,
                        constants,
                        &mut max_point,
                        false,
                    )
                }));
                out.orders_generated += 1;
                id_ceiling = id_ceiling.saturating_add(1);
                pending = id_ceiling;
                process_point = max_point as f64;
                if seconds_left > 0.0 && (stock.len() as i64) < limit {
                    plan = Some(generate_order(
                        uid,
                        pending,
                        level,
                        &strategy,
                        traits,
                        constants,
                        &mut max_point,
                        true,
                    ));
                    eff_speed = order_rate(plan.as_ref(), buff_speed);
                    process_point = max_point as f64;
                } else {
                    // 下一段先重算心情和暖机，再锁定下一单。
                    break;
                }
            }
            if stock.len() as i64 >= limit {
                // 达到订单上限后停工，不能保留此后离线/无人机时间作为隐形订单。
                process_point = max_point as f64;
            }
        }
        state.set_value(
            &tr_path(slot_id, "lastUpdateTime"),
            json!(now.max(last_update)),
        )?;
        out.rooms_advanced += 1;
    }
    if changed {
        if fixed {
            if let Some(plan) = plan {
                crate::ext::ext_set(state, &pending_path(slot_id), plan)?;
            } else {
                crate::ext::ext_remove(state, &pending_path(slot_id))?;
            }
            next.insert("speed".to_string(), json!(eff_speed));
        }
        next.insert("order".to_string(), json!(pending));
        next.insert("processPoint".to_string(), json!(process_point));
        next.insert("maxPoint".to_string(), json!(max_point));
        state.set_value(&tr_path(slot_id, "next"), Value::Object(next))?;
        state.set_value(&tr_path(slot_id, "stock"), Value::Array(stock))?;
    }
    Ok(())
}

/// 加速 next.order 所指的生产订单；调用方先按 now 推进自然生产。
/// 无人机最多扣到完成当前订单所需的数量，产成品留在 stock 等待正常交付。
pub fn accelerate_production(
    state: &mut PlayerState,
    constants: &TradingConstants,
    slot_id: &str,
    order_id: i64,
    cost: Option<i64>,
    now: i64,
    package: Option<&dtnext_data::Package>,
) -> Result<AccelerateOutcome, RuleError> {
    let Some(room) = state.get(&["building", "rooms", "TRADING", slot_id]) else {
        return Ok(AccelerateOutcome::default());
    };
    let Some(stock) = room.get("stock").and_then(Value::as_array) else {
        return Ok(AccelerateOutcome::default());
    };
    let level = state
        .get_i64(&["building", "roomSlots", slot_id, "level"])
        .unwrap_or(1);
    let limit = room
        .get("stockLimit")
        .and_then(Value::as_i64)
        .unwrap_or_else(|| constants.order_limit(level))
        .max(1);
    if room.get("state").and_then(Value::as_i64) != Some(1) || stock.len() as i64 >= limit {
        return Ok(AccelerateOutcome::default());
    }
    let Some(next) = room.get("next").and_then(Value::as_object) else {
        return Ok(AccelerateOutcome::default());
    };
    if next.get("order").and_then(Value::as_i64) != Some(order_id) {
        return Ok(AccelerateOutcome::default());
    }
    let max_point = next.get("maxPoint").and_then(Value::as_i64).unwrap_or(0);
    if max_point <= 0 {
        return Ok(AccelerateOutcome::default());
    }
    let Some(requested) = cost.filter(|value| *value > 0) else {
        return Ok(AccelerateOutcome::default());
    };
    let speed = 1.0
        + room
            .get("buff")
            .and_then(|buff| buff.get("speed"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
    if !speed.is_finite() || speed <= 0.0 {
        return Ok(AccelerateOutcome::default());
    }
    let remaining = stored_trading_remaining(
        next.get("processPoint")
            .and_then(Value::as_f64)
            .unwrap_or(0.0),
        max_point,
    );
    // 原生无人机页按基础工作量除以 TradingReduceTimeUnit 计算需求；
    // 干员效率只影响自然流逝，不能再次乘到无人机贡献上。
    let per_drone = constants.drone_unit() as f64;
    let needed = work_ratio(remaining, per_drone).ceil().max(1.0) as i64;
    let drone_cost = requested.min(needed);
    let labor = state
        .get_i64(&["building", "status", "labor", "value"])
        .unwrap_or(0);
    if labor < drone_cost {
        return Ok(AccelerateOutcome {
            applied: false,
            drone_cost,
            gains: Vec::new(),
        });
    }
    let uid = state.get_i64(&status_path("uid")).unwrap_or(0);
    let extra = if drone_cost == needed {
        remaining
    } else {
        drone_cost as f64 * per_drone
    };
    let mut accrual = TradingAccrual::default();
    accrue_trading_slot_objects(
        state,
        constants,
        package,
        now,
        uid,
        slot_id,
        extra,
        &mut accrual,
    )?;
    state.set_i64(
        &["building", "status", "labor", "value"],
        labor - drone_cost,
    )?;
    Ok(AccelerateOutcome {
        applied: true,
        drone_cost,
        gains: Vec::new(),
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


fn strategy_locked(
    state: &mut PlayerState,
    constants: &TradingConstants,
    slot_id: &str,
    strategy: &str,
) -> bool {
    let level = state.get_i64(&["building", "roomSlots", slot_id, "level"]).unwrap_or(0);
    let completed = state.get_i64(&["building", "roomSlots", slot_id, "state"])
        .map_or(level, |status| crate::construction::completed_slot_level(status, level));
    !matches!(strategy, "O_GOLD" | "O_DIAMOND")
        || (strategy == "O_DIAMOND" && completed < constants.strategy_unlock_level.max(1))
}

/// Offline callers without a content package use the default unlock level.
pub fn change_strategy(
    state: &mut PlayerState,
    slot_id: &str,
    strategy: &str,
) -> Result<StrategyOutcome, RuleError> {
    change_strategy_with_constants(state, &TradingConstants::default(), slot_id, strategy)
}

/// Native negotiation selects the strategy for subsequently generated orders.
/// Do not change the already planned order or the stored queue.
pub fn change_strategy_with_constants(
    state: &mut PlayerState,
    constants: &TradingConstants,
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
    if strategy_locked(state, constants, slot_id, strategy) {
        return Ok(out);
    }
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
        if strategy_locked(state, constants, slot_id, strategy) {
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveredOrder {
    pub inst_id: Option<i64>,
    pub delivery: Vec<Bundle>,
    pub gain: Option<Bundle>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeliveryOutcome {
    pub rooms: BTreeMap<String, Vec<DeliveredOrder>>,
}

impl DeliveryOutcome {
    pub fn count(&self) -> usize {
        self.rooms.values().map(Vec::len).sum()
    }

    fn record(
        &self,
        state: &mut PlayerState,
        package: Option<&Package>,
        now: i64,
    ) -> Result<(), RuleError> {
        let mut by_item = BTreeMap::new();
        let mut report_totals = BTreeMap::<&str, (i64, i64)>::new();
        for order in self.rooms.values().flatten() {
            // 零交付的特殊订单也推进“任意订单”；指定货物任务按原生订单首项。
            let item = order.delivery.first().map_or("", |cost| cost.id.as_str());
            *by_item.entry(item).or_insert(0i64) += 1;
            if let Some(gain) = &order.gain {
                // 与实际货币入账采用同一物品类型；合成玉没有第二次折算。
                if matches!(gain.ty.as_str(), "GOLD" | "DIAMOND_SHD") && !gain.id.is_empty() {
                    let (count, orders) = report_totals.entry(&gain.id).or_default();
                    *count = count.saturating_add(gain.count.max(0));
                    *orders = orders.saturating_add(1);
                }
            }
        }
        if let Some(package) = package {
            // 单笔、批量与整站结算共用成功交付凭据，回归订单任务与周期任务按同一批入账。
            crate::backflow::advance(state, package, now, crate::backflow::Progress::Trade, self.count() as i64)?;
            for (item, count) in by_item {
                crate::mission::on_delivery_order(state, package, now, item, count)?;
            }
        }
        let report_totals: Vec<_> = report_totals.into_iter()
            .map(|(item_id, (count, orders))| (item_id, count, orders)).collect();
        crate::building_report::assist_report_add_trading(state, now, &report_totals);
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum DeliveryMode {
    Sale,
    Batch,
    Single(Option<i64>),
}

fn order_resource(bundle: &Bundle) -> crate::item::Resource<'_> {
    match bundle.ty.as_str() {
        "GOLD" | "DIAMOND_SHD" => crate::item::Resource::of(&bundle.ty, &bundle.id, None),
        _ => crate::item::Resource::Inventory(&bundle.id),
    }
}

fn order_costs(order: &Value) -> Option<Vec<Bundle>> {
    order
        .get("delivery")?
        .as_array()?
        .iter()
        .map(|item| {
            Some(Bundle {
                id: item.get("id")?.as_str()?.to_owned(),
                ty: item
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("MATERIAL")
                    .to_owned(),
                count: item.get("count")?.as_i64()?,
            })
            .filter(|cost| !cost.id.is_empty() && cost.count >= 0)
        })
        .collect()
}

fn settle_one(
    state: &mut PlayerState,
    order: &Value,
    event: Option<(&Package, i64)>,
) -> Result<Option<DeliveredOrder>, RuleError> {
    let Some(delivery) = order_costs(order) else {
        return Ok(None);
    };
    let costs = delivery.iter().map(|cost| (order_resource(cost), cost.count));
    let Some(totals) = crate::item::Resource::totals(costs) else {
        return Ok(None);
    };
    if totals.iter().any(|(resource, count)| resource.balance(state) < *count) {
        return Ok(None);
    }
    for (resource, count) in totals {
        resource.debit(state, event, "订单材料", count)?;
    }
    let gain = order.get("gain").and_then(|gain| {
        let id = gain.get("id")?.as_str()?.to_owned();
        (!id.is_empty()).then(|| Bundle {
            id,
            ty: gain
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("MATERIAL")
                .to_owned(),
            count: gain.get("count").and_then(Value::as_i64).unwrap_or(0),
        })
    });
    if let Some(bundle) = &gain {
        order_resource(bundle).credit(state, bundle.count)?;
    }
    Ok(Some(DeliveredOrder {
        inst_id: order.get("instId").and_then(Value::as_i64),
        delivery,
        gain,
    }))
}

pub fn settle_sale(
    state: &mut PlayerState,
    package: Option<&Package>,
    _constants: &TradingConstants,
    slot_ids: &[String],
    now: i64,
) -> Result<DeliveryOutcome, RuleError> {
    deliver(
        state,
        package,
        now,
        slot_ids.iter().map(String::as_str),
        DeliveryMode::Sale,
    )
}

pub fn delivery_order(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    slot_id: &str,
    order_id: Option<i64>,
) -> Result<DeliveryOutcome, RuleError> {
    deliver(
        state,
        package,
        now,
        std::iter::once(slot_id),
        DeliveryMode::Single(order_id),
    )
}

pub fn delivery_batch(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    slot_ids: &[String],
) -> Result<DeliveryOutcome, RuleError> {
    deliver(
        state,
        package,
        now,
        slot_ids.iter().map(String::as_str),
        DeliveryMode::Batch,
    )
}

fn deliver<'a>(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    slots: impl Iterator<Item = &'a str>,
    mode: DeliveryMode,
) -> Result<DeliveryOutcome, RuleError> {
    let mut outcome = DeliveryOutcome::default();
    for slot in slots {
        if outcome.rooms.contains_key(slot) {
            continue;
        }
        // 批量协议保留每个请求房间，未知或无可交订单时回空列表。
        let receipts = outcome.rooms.entry(slot.to_owned()).or_default();
        let Some(Value::Array(stock)) = state.get(&tr_path(slot, "stock")) else {
            continue;
        };
        let selected = match mode {
            DeliveryMode::Single(Some(id)) => {
                let Some(index) = stock
                    .iter()
                    .position(|order| order.get("instId").and_then(Value::as_i64) == Some(id))
                else {
                    continue;
                };
                Some(index)
            }
            DeliveryMode::Single(None) => Some(0),
            DeliveryMode::Sale | DeliveryMode::Batch => None,
        };
        let mut remaining = Vec::new();
        for (index, order) in stock.into_iter().enumerate() {
            if selected.is_none_or(|want| index == want) {
                if let Some(receipt) = settle_one(state, &order, package.map(|pkg| (pkg, now)))? {
                    receipts.push(receipt);
                    continue;
                }
            }
            remaining.push(order);
        }
        if !receipts.is_empty() {
            if matches!(mode, DeliveryMode::Sale) {
                state.set_i64(&tr_path(slot, "lastUpdateTime"), now)?;
            }
            state.set_value(&tr_path(slot, "stock"), Value::Array(remaining))?;
        }
    }
    outcome.record(state, package, now)?;
    Ok(outcome)
}

/// 加速 next.order 所指的生产订单；调用方先按 now 推进自然生产。
/// 无人机最多扣到完成当前订单所需的数量，产成品留在 stock 等待正常交付。
pub fn accelerate_order(
    state: &mut PlayerState,
    constants: &TradingConstants,
    slot_id: &str,
    order_id: i64,
    cost: Option<i64>,
    now: i64,
    package: Option<&dtnext_data::Package>,
) -> Result<AccelerateOutcome, RuleError> {
    let outcome = accelerate_production(state, constants, slot_id, order_id, cost, now, package)?;
    if let (true, Some(package)) = (outcome.applied, package) {
        crate::mission::on_accelerate_order(state, package)?;
    }
    Ok(outcome)
}
