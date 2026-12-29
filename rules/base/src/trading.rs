//! 原生 TradingGainOrderSnapshot 用剩余工作量除以有效速度计算倒计时。
//! 官服存档中交付 2、3、4 赤金对应的 maxPoint 分别为 8640、12600、16560 秒。

mod capacity;
mod delivery;
mod opening;
mod orders;
mod work;

pub use capacity::order_envelope;
pub(crate) use capacity::{apply_trade_limit_projection, named_order_limit, static_order_limit};
pub use delivery::{DeliveredOrder, delivery_batch, delivery_order, DeliveryOutcome};
use opening::{blocking_opening_order, fixed_order, GoldOpeningWork, pending_path};
pub use opening::{has_blocking_opening_lock, prepare_fixed_orders};
use orders::{order_seconds, pick_count, roll, TradeOrderTraits};
use work::TradeWork;
pub use work::{accelerate_order, accelerate_production, accrue_trading_with_package};
pub(crate) use work::next_order_completion;

use crate::timeline::{ActivationFlag, ProductionTables};
use std::collections::{BTreeMap, HashMap};
use dtnext_rules_core::character::GAME_DATA_TABLE;
use super::skill_text::{first_signed_number, keyword_after, number_after, room_has_name};
use crate::skills::{Operator, buff_group_key, ActiveBuff};
use dtnext_rules_core::prelude::*;
use crate::room::RoomSlot;
use crate::room::speed::{stable_points, work_ratio};

mod long_bound;
pub use long_bound::{CrewOrderClock, CrewSeatCatalog, LongOrderBound};

pub use dtnext_rules_core::tables::BUILDING_TABLE;

/// 普通订单各档交付数权重；2.7.91 内容包仅给档位，权重取 PRTS 贸易站 r448466。
const DISTRIBUTION: [&[(i64, i64)]; 3] = [
    &[(2, 100)],
    &[(2, 60), (3, 40)],
    &[(2, 30), (3, 50), (4, 20)],
];

const WARMUP_ALPHA_SECONDS: i64 = 3 * 3600;
const WARMUP_BETA_SECONDS: i64 = 5 * 3600;
/// PRTS r448466 实测暖机峰值分布：α、α+α 与 α+β。α+β 的具体叠加模型未确认，按实测分布采样。
const WARMUP_ALPHA_DISTRIBUTION: &[(i64, i64)] = &[(4, 55), (3, 30), (2, 15)];
const WARMUP_ALPHA_ALPHA_DISTRIBUTION: &[(i64, i64)] = &[(4, 65), (3, 22), (2, 13)];
const WARMUP_BETA_DISTRIBUTION: &[(i64, i64)] = &[(4, 85), (3, 10), (2, 5)];

const ORDER_SECONDS: [(i64, i64); 3] = [(2, 8640), (3, 12600), (4, 16560)];
const DEFAULT_ORDER_SECONDS: i64 = 12600;
const DIAMOND_ORDER_SECONDS: i64 = 7200;
const PEPE_ORDER_SECONDS: i64 = 16200;
const PEPE_FIXED_GAIN: i64 = 1000;
const CLOSURE_FIXED_GAIN: i64 = 1200;
const PENDING_ORDER_ENABLED: &[&str] = &["building", "fixedTradeOrders"];
pub const TRADE_INIT: ActivationFlag = ActivationFlag(&["building", "initTradeOrders"]);
pub const LONG_ORDER_MOOD: ActivationFlag = ActivationFlag(&["building", "tradeLongOrderMood"]);
pub const TRADE_ORDER_RARITY: ActivationFlag = ActivationFlag(&["building", "tradeOrderRarity"]);

activation_switch!(PENDING_ORDER_ENABLED, fixed_orders_enabled, enable_fixed_orders);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TradingConstants {
    pub gold_rate: i64,
    diamond_rate: Option<i64>,
    pub reduce_time_unit: i64,
    pub order_limits: [i64; 3],
    order_rarities: [i64; 3],
    pub strategy_unlock_level: i64,
}

impl TradingConstants {
    pub fn order_limit(&self, level: i64) -> i64 {
        let idx = (level.clamp(1, 3) - 1) as usize;
        self.order_limits[idx].max(1)
    }

    fn order_rarity(&self, level: i64) -> i64 {
        self.order_rarities[(level.clamp(1, 3) - 1) as usize]
    }

    pub(crate) fn station_level_and_limit(&self, state: &mut PlayerState, slot: &str) -> (i64, i64) {
        // 存档中的 stockLimit 已含干员加成。
        let level = crate::construction::completed_room_level(state, slot, "TRADING").unwrap_or_default();
        let limit = state.get_i64(&tr_path(slot, "stockLimit"))
            .unwrap_or_else(|| self.order_limit(level)).max(1);
        (level, limit)
    }

    pub fn drone_unit(&self) -> i64 {
        self.reduce_time_unit.max(1)
    }

    pub fn fixed_order_payouts_fit_bar_values(&self) -> bool {
        self.gold_rate.saturating_mul(2) >= PEPE_FIXED_GAIN
            && self.gold_rate.saturating_mul(3) >= CLOSURE_FIXED_GAIN
    }
}

pub(crate) fn load_trading_constants(package: &Package) -> Option<TradingConstants> {
    let root = package.root(BUILDING_TABLE)?;
    let phases = root.table("TradingData")?.list("Phases")?;
    let mut order_limits = [0; 3];
    let mut order_rarities = [0; 3];
    for i in 0..order_limits.len() {
        let phase = phases.table(i)?;
        order_limits[i] = phase.i64("OrderLimit").filter(|value| *value > 0)?;
        order_rarities[i] = phase.i64("OrderRarity")
            .filter(|value| (1..=DISTRIBUTION.len() as i64).contains(value))?;
    }
    let mut gold = root.records("GoldItems").filter(|row| row.str("Key") == Some("3003"));
    let gold_rate = gold.next()?.i64("Value").filter(|value| *value > 0)?;
    if gold.next().is_some() { return None; }
    Some(TradingConstants {
        gold_rate,
        diamond_rate: package.root(GAME_DATA_TABLE)
            .and_then(|row| row.i64("DiamondMaterialToShardExchangeRatio"))
            .filter(|&n| (1..=i64::from(i32::MAX) / 2).contains(&n)),
        reduce_time_unit: root.i64("TradingReduceTimeUnit").filter(|value| *value > 0)?,
        order_limits,
        order_rarities,
        strategy_unlock_level: root.i64("TradingStrategyUnlockLevel").filter(|value| *value > 0)?,
    })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TradingAccrual {
    pub orders_generated: usize,
    pub rooms_advanced: usize,
}

impl TradingAccrual {
    pub fn changed(&self) -> bool {
        self.orders_generated > 0 || self.rooms_advanced > 0
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AccelerateOutcome {
    pub applied: bool,
    pub drone_cost: i64,
    pub gains: Vec<RewardBundle>,
}

pub fn tr_path<'a>(slot_id: &'a str, field: &'a str) -> [&'a str; 5] {
    ["building", "rooms", "TRADING", slot_id, field]
}

pub(crate) fn tr_next_path<'a>(slot_id: &'a str, field: &'a str) -> [&'a str; 6] {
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
    let current = state.get_i64(&tr_next_path(slot_id, "order")).unwrap_or(-1);
    let mut ceiling = current.max(0);
    let mut collision = current < 0;
    for slot in state.object_keys(&["building", "rooms", "TRADING"]).unwrap_or_default() {
        if let Some(other) = state.get_i64(&tr_next_path(&slot, "order")) {
            ceiling = ceiling.max(other);
            collision |= slot != slot_id && other == current;
        }
        if let Some(Value::Array(stock)) = state.get(&tr_path(&slot, "stock")) {
            for id in stock.iter().filter_map(|order| order.field_i64("instId")) {
                ceiling = ceiling.max(id);
                collision |= id == current;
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

pub(crate) fn countdown_seconds(next: &Value, point: f64) -> i64 {
    let speed = next["speed"].as_f64().filter(|speed| *speed > 0.0).unwrap_or(1.0);
    work_ratio(point.max(0.0), speed).floor() as i64
}

pub fn refresh_trading_timeline(
    state: &mut PlayerState,
    constants: &TradingConstants,
    slot_ids: &[impl AsRef<str>],
    now: i64,
) -> RuleResult {
    for slot in slot_ids {
        let slot = slot.as_ref();
        let room = some_or!(state.get(&["building", "rooms", "TRADING", slot]), continue);
        let next = &room["next"];
        let complete = if TradeWork::read(state, constants, slot).is_some_and(|work| !work.full())
            && room["stock"].is_array()
        {
            let point = next["processPoint"].as_f64().unwrap_or_default();
            now.saturating_add(countdown_seconds(next, point))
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
                if complete > now || (complete == now && room_type == "TRADING"
                    && state.get_f64(&tr_next_path(&slot, "processPoint")) == Some(0.0))
                {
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
    let Some(limit) = state.get_i64(&tr_path(slot, "stockLimit")).filter(|&limit| limit > 0)
    else { return false; };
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

pub const PRODUCTION_IDLE: ActivationFlag = ActivationFlag(&["building", "productionIdleSince"]);

// PRTS《贸易站》：进驻后才开始获取订单。换班前按旧速率推进，换班后
// 只改变计时状态与时间锚，保留已确定的订单、剩余工作量和已有库存。
fn refresh_staffing(state: &mut PlayerState, slot: &str, now: i64) -> RuleResult<bool> {
    let Some(current @ (0 | 1)) = state.get_i64(&tr_path(slot, "state")) else {
        return Ok(false);
    };
    let Some(row) = state.get(&["building", "roomSlots", slot]) else { return Ok(false) };
    if row["roomId"].as_str() != Some("TRADING") {
        return Ok(false);
    }
    let level = crate::construction::completed_slot_level(
        row["state"].i64_or_zero(), row["level"].i64_or_zero(),
    );
    let running = level > 0 && row["charInstIds"].array_items()
        .any(|id| id.as_i64().is_some_and(|id| id > 0));
    if !running {
        state.set_i64(&tr_path(slot, "completeWorkTime"), -1)?;
        if state.contains(&tr_next_path(slot, "speed")) {
            let bonus = state.get_f64(&["building", "rooms", "TRADING", slot, "buff", "speed"]).unwrap_or_default();
            let speed = current_order_rate(state, slot, bonus);
            state.set_f64(&tr_next_path(slot, "speed"), speed)?;
        }
    }
    if running && current == 1 {
        return Ok(false);
    }
    let anchor = state.get_i64(&tr_path(slot, "lastUpdateTime")).unwrap_or(now).max(now);
    state.set_i64(&tr_path(slot, "lastUpdateTime"), anchor)?;
    Ok(state.set_i64(&tr_path(slot, "state"), i64::from(running))?)
}

pub(crate) fn idle(state: &mut PlayerState, slot: &str) -> bool {
    if state.get_i64(&tr_path(slot, "state")) != Some(1) {
        return true;
    }
    state.get_i64(&tr_path(slot, "stockLimit"))
        .zip(state.array_len(&tr_path(slot, "stock")))
        .is_some_and(|(limit, len)| len as i64 >= limit.max(1))
}

#[derive(Debug, Clone, PartialEq)]
pub struct StrategyOutcome {
    pub room_found: bool,
    pub changed: bool,
    pub strategy: String,
}

fn strategy_locked(
    state: &mut PlayerState,
    constants: &TradingConstants,
    slot_id: &str,
    strategy: &str,
) -> bool {
    let completed = crate::construction::completed_room_level(state, slot_id, "TRADING").unwrap_or_default();
    !matches!(strategy, "O_GOLD" | "O_DIAMOND")
        || (strategy == "O_DIAMOND" && (constants.diamond_rate.is_none()
            || completed < constants.strategy_unlock_level.max(1)))
}

/// Native negotiation selects the strategy for subsequently generated orders.
/// Do not change the already planned order or the stored queue.
pub fn change_strategy_with_constants(
    state: &mut PlayerState,
    constants: &TradingConstants,
    slot_id: &str,
    strategy: &str,
) -> RuleResult<StrategyOutcome> {
    let room_found = !slot_id.is_empty() && state.contains(&["building", "rooms", "TRADING", slot_id]);
    let changed = room_found
        && !strategy_locked(state, constants, slot_id, strategy)
        && state.set_value(&tr_path(slot_id, "strategy"), Value::from(strategy))?;
    Ok(StrategyOutcome {
        room_found,
        changed,
        strategy: strategy.to_owned(),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeleteOrderOutcome {
    pub room_found: bool,
    pub removed: bool,
    pub remaining: usize,
}

pub fn delete_order(
    state: &mut PlayerState,
    slot_id: &str,
    order_id: i64,
) -> RuleResult<DeleteOrderOutcome> {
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
    let Some(stock) = room.field_array("stock") else {
        out.room_found = true;
        return Ok(out);
    };
    out.room_found = true;
    out.remaining = stock.len();
    let Some(index) = stock
        .iter()
        .position(|order| order.field_i64("instId") == Some(order_id))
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
