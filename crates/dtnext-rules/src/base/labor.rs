// 中枢等级决定无人机兑换币种，容量按自然充能结算后的库存判断。

use dtnext_data::Package;
use dtnext_rules_core::tables::{BUILDING_ROOT_CLASS, BUILDING_TABLE};
use dtnext_state::PlayerState;

use crate::RuleError;

const DEFAULT_AP_TO_LABOR_RATIO: i64 = 2;
const DEFAULT_AP_TO_LABOR_UNLOCK_LEVEL: i64 = 4;
/// 未解锁时的旧口径：1 源石换 10 架。
const DIAMOND_TO_LABOR: i64 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuyLaborReject {
    InvalidCount,
    NotEnoughResource,
    Capacity,
    NoLabor,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BuyLaborOutcome {
    pub applied: bool,
    pub reject: Option<BuyLaborReject>,
    pub ap_spent: i64,
    pub diamond_spent: i64,
    pub labor_gained: i64,
    pub labor_value: i64,
}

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

fn control_level(state: &mut PlayerState) -> i64 {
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
            let status = state.get_i64(&["building", "roomSlots", &slot, "state"]).unwrap_or_default();
            level = level.max(crate::construction::completed_slot_level(status, target));
        }
    }
    level
}

/// 制造和贸易共用无人机协助门槛；正在升级的中枢只计已完工等级。
pub fn assist_unlocked(state: &mut PlayerState, package: Option<&Package>) -> bool {
    package
        .and_then(|pkg| pkg.root_record(BUILDING_TABLE, BUILDING_ROOT_CLASS))
        .and_then(|root| root.i64("LaborAssistUnlockLevel"))
        .is_some_and(|required| required >= 0 && control_level(state) >= required)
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
        |candidate| buy_labor_inner(candidate, package, buy_count, cost_ap, now),
        |outcome| outcome.applied,
    )
}

fn buy_labor_inner(
    state: &mut PlayerState,
    package: Option<&Package>,
    buy_count: Option<i64>,
    cost_ap: Option<i64>,
    now: i64,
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

    let with_ap = control_level(state) >= constants.unlock_level && constants.ratio > 0;
    // 原生 costAp 是理智报价，不能折成源石或按冲突的 buyCount 多扣理智。
    if cost_ap.is_some_and(|ap| {
        !with_ap || ap <= 0 || ap.checked_mul(constants.ratio) != Some(count)
    }) {
        return Ok(BuyLaborOutcome {
            reject: Some(BuyLaborReject::InvalidCount),
            labor_value: current,
            ..BuyLaborOutcome::default()
        });
    }
    let units = if with_ap { count } else { count.saturating_mul(DIAMOND_TO_LABOR) };
    if units > max_value.saturating_sub(current) {
        return Ok(BuyLaborOutcome {
            reject: Some(BuyLaborReject::Capacity),
            labor_value: current,
            ..BuyLaborOutcome::default()
        });
    }
    if with_ap {
        let ap_cost = (count - 1) / constants.ratio + 1;
        if !dtnext_rules_core::item::debit_ap(state, package, now, ap_cost)? {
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
        if let Some(pkg) = package {
            crate::mission_progress::on_cost_ap(state, pkg, ap_cost)?;
        }
        return Ok(BuyLaborOutcome {
            applied: true,
            ap_spent: ap_cost,
            labor_gained: next - current,
            labor_value: next,
            ..BuyLaborOutcome::default()
        });
    }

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
