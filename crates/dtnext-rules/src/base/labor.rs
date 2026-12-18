//! 无人机购买按中枢等级选择货币。
//! - 控制中枢等级 >= building_data.ApToLaborUnlockLevel（官方 4）时用理智兑换：
//!   \`buyCount = costAp × ApToLaborRatio\`（官方 2，即 1 理智 = 2 架），反算 \`apCost = ceil(buyCount / ratio)\`；
//! - 中枢未达解锁等级（或 ratio <= 0）时走旧口径：1 源石（androidDiamond）= 10 架；
//! 先结算自然充能，兑换超出库存上限时不扣费。

use dtnext_data::Package;
use dtnext_rules_core::tables::{BUILDING_ROOT_CLASS, BUILDING_TABLE};
use dtnext_state::PlayerState;

use crate::RuleError;

/// 官方缺省：1 理智兑换 2 架无人机。
const DEFAULT_AP_TO_LABOR_RATIO: i64 = 2;
/// 官方缺省：控制中枢 4 级解锁理智兑换。
const DEFAULT_AP_TO_LABOR_UNLOCK_LEVEL: i64 = 4;
/// 未解锁时的旧口径：1 源石换 10 架。
const DIAMOND_TO_LABOR: i64 = 10;

/// 购买被拒绝的原因（不写状态，空 delta）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuyLaborReject {
    /// 手数非正 / 请求里 buyCount 与 costAp 都缺失。
    InvalidCount,
    /// 理智（或源石）不足。
    NotEnoughResource,
    /// 结算自然充能后，兑换量超过剩余容量。
    Capacity,
    /// 存档里没有 \`building.status.labor\`（fail-closed）。
    NoLabor,
}

/// 一次购买的结果（费用与实际到账）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BuyLaborOutcome {
    pub applied: bool,
    pub reject: Option<BuyLaborReject>,
    /// 消耗的理智。
    pub ap_spent: i64,
    /// 消耗的源石（未解锁路径）。
    pub diamond_spent: i64,
    /// 实际到账的无人机数（封顶后的差值）。
    pub labor_gained: i64,
    /// 购买后的 labor.value。
    pub labor_value: i64,
}

/// building_data 根记录里的兑换常数。
#[derive(Debug, Clone, Copy)]
struct LaborConstants {
    ratio: i64,
    unlock_level: i64,
}

fn load_constants(package: Option<&Package>) -> LaborConstants {
    let Some(package) = package else {
        return LaborConstants {
            ratio: DEFAULT_AP_TO_LABOR_RATIO,
            unlock_level: DEFAULT_AP_TO_LABOR_UNLOCK_LEVEL,
        };
    };
    let Some(root) = package.root_record(BUILDING_TABLE, BUILDING_ROOT_CLASS) else {
        return LaborConstants {
            ratio: DEFAULT_AP_TO_LABOR_RATIO,
            unlock_level: DEFAULT_AP_TO_LABOR_UNLOCK_LEVEL,
        };
    };
    LaborConstants {
        ratio: root
            .i64("ApToLaborRatio")
            .filter(|value| *value > 0)
            .unwrap_or(DEFAULT_AP_TO_LABOR_RATIO),
        unlock_level: root
            .i64("ApToLaborUnlockLevel")
            .filter(|value| *value > 0)
            .unwrap_or(DEFAULT_AP_TO_LABOR_UNLOCK_LEVEL),
    }
}

/// 控制中枢当前等级（多个 CONTROL 档位取最高；没有则 0）。
fn control_level(state: &mut PlayerState, completed_only: bool) -> i64 {
    let Some(slots) = state.object_keys(&["building", "roomSlots"]) else {
        return 0;
    };
    let mut level = 0;
    for slot in slots {
        let room = state
            .get_str(&["building", "roomSlots", slot.as_str(), "roomId"])
            .unwrap_or_default();
        if room == "CONTROL" {
            let target = state.get_i64(&["building", "roomSlots", &slot, "level"]).unwrap_or(0);
            let current = if completed_only {
                let status = state.get_i64(&["building", "roomSlots", &slot, "state"]).unwrap_or_default();
                crate::construction::completed_slot_level(status, target)
            } else {
                target
            };
            level = level.max(current);
        }
    }
    level
}

/// 制造和贸易共用无人机协助门槛；正在升级的中枢只计已完工等级。
pub fn assist_unlocked(state: &mut PlayerState, package: Option<&Package>) -> bool {
    package
        .and_then(|pkg| pkg.root_record(BUILDING_TABLE, BUILDING_ROOT_CLASS))
        .and_then(|root| root.i64("LaborAssistUnlockLevel"))
        .is_some_and(|required| required >= 0 && control_level(state, true) >= required)
}

/// /building/buyLabor：理智（或源石）兑换无人机。
///
/// \`buy_count\` 与 \`cost_ap\` 都是可选的（客户端只发 \`costAp\`）；两者都缺 → 拒绝。
pub fn buy_labor(
    state: &mut PlayerState,
    package: Option<&Package>,
    buy_count: Option<i64>,
    cost_ap: Option<i64>,
) -> Result<BuyLaborOutcome, RuleError> {
    buy_labor_inner(state, package, buy_count, cost_ap, false, None)
}

pub fn buy_labor_at(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    buy_count: Option<i64>,
    cost_ap: Option<i64>,
) -> Result<BuyLaborOutcome, RuleError> {
    crate::construction::apply_timed_change(
        state,
        package,
        now,
        |candidate| buy_labor_inner(candidate, package, buy_count, cost_ap, true, Some(now)),
        |outcome| outcome.applied,
    )
}

#[doc(hidden)]
pub fn replay_pre_ap_clock_buy_labor_at(
    state: &mut PlayerState, package: Option<&Package>, now: i64,
    buy_count: Option<i64>, cost_ap: Option<i64>,
) -> Result<BuyLaborOutcome, RuleError> {
    crate::construction::apply_timed_change(
        state, package, now,
        |candidate| buy_labor_inner(candidate, package, buy_count, cost_ap, true, None),
        |outcome| outcome.applied,
    )
}

fn buy_labor_inner(
    state: &mut PlayerState,
    package: Option<&Package>,
    buy_count: Option<i64>,
    cost_ap: Option<i64>,
    strict_capacity: bool,
    ap_clock: Option<i64>,
) -> Result<BuyLaborOutcome, RuleError> {
    let constants = load_constants(package);
    let Some(value) = state.get(&["building", "status", "labor"]) else {
        return Ok(BuyLaborOutcome {
            reject: Some(BuyLaborReject::NoLabor),
            ..BuyLaborOutcome::default()
        });
    };
    let Some(labor) = value.as_object() else {
        return Ok(BuyLaborOutcome {
            reject: Some(BuyLaborReject::NoLabor),
            ..BuyLaborOutcome::default()
        });
    };
    let current = labor
        .get("value")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(0);
    let max_value = labor
        .get("maxValue")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(current);
    let count = buy_count.or_else(|| cost_ap.map(|ap| ap.saturating_mul(constants.ratio)));
    let Some(count) = count.filter(|count| *count > 0) else {
        return Ok(BuyLaborOutcome {
            reject: Some(BuyLaborReject::InvalidCount),
            labor_value: current,
            ..BuyLaborOutcome::default()
        });
    };

    let replay = strict_capacity && ap_clock.is_none();
    let with_ap = control_level(state, !replay) >= constants.unlock_level && constants.ratio > 0;
    // 原生请求以 costAp 报价，不能在未解锁时把同一请求当成旧版源石购买，
    // 也不能按与报价不符的 buyCount 另扣更多理智。
    if !replay && cost_ap.is_some_and(|ap| {
        !with_ap || ap <= 0 || ap.checked_mul(constants.ratio) != Some(count)
    }) {
        return Ok(BuyLaborOutcome {
            reject: Some(BuyLaborReject::InvalidCount),
            labor_value: current,
            ..BuyLaborOutcome::default()
        });
    }
    let units = if with_ap { count } else { count.saturating_mul(DIAMOND_TO_LABOR) };
    if strict_capacity && units > max_value.saturating_sub(current) {
        return Ok(BuyLaborOutcome {
            reject: Some(BuyLaborReject::Capacity),
            labor_value: current,
            ..BuyLaborOutcome::default()
        });
    }
    if with_ap {
        let ap_cost = (count - 1) / constants.ratio + 1;
        let paid = if let Some(now) = ap_clock {
            dtnext_rules_core::item::debit_ap(state, now, ap_cost)?
        } else {
            let ap = state.get_i64(&["status", "ap"]).unwrap_or(0);
            if ap >= ap_cost {
                state.wallet_set(dtnext_state::WalletCurrency::Ap, ap - ap_cost)?;
                true
            } else {
                false
            }
        };
        if !paid {
            return Ok(BuyLaborOutcome {
                reject: Some(BuyLaborReject::NotEnoughResource),
                labor_value: current,
                ..BuyLaborOutcome::default()
            });
        }
        let next = current.saturating_add(count).min(max_value);
        if next != current {
            state.set_i64(&["building", "status", "labor", "value"], next)?;
        }
        return Ok(BuyLaborOutcome {
            applied: true,
            ap_spent: ap_cost,
            labor_gained: next - current,
            labor_value: next,
            ..BuyLaborOutcome::default()
        });
    }

    // 未解锁：1 源石 = 10 架。
    let diamonds = state.get_i64(&["status", "androidDiamond"]).unwrap_or(0);
    if diamonds < count {
        return Ok(BuyLaborOutcome {
            reject: Some(BuyLaborReject::NotEnoughResource),
            labor_value: current,
            ..BuyLaborOutcome::default()
        });
    }
    dtnext_rules_core::item::Resource::Wallet(dtnext_state::WalletCurrency::AndroidDiamond)
        .debit(state, None, "至纯源石", count)?;
    let next = current
        .saturating_add(units)
        .min(max_value);
    if next != current {
        state.set_i64(&["building", "status", "labor", "value"], next)?;
    }
    Ok(BuyLaborOutcome {
        applied: true,
        diamond_spent: count,
        labor_gained: next - current,
        labor_value: next,
        ..BuyLaborOutcome::default()
    })
}
