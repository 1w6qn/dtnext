// 中枢等级决定无人机兑换币种，容量按自然充能结算后的库存判断。

use dtnext_rules_core::prelude::*;
use dtnext_rules_core::tables::{BUILDING_ROOT_CLASS, BUILDING_TABLE};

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
    let root = package.and_then(|pkg| pkg.root_record(BUILDING_TABLE, BUILDING_ROOT_CLASS));
    let positive = |key, fallback| root.and_then(|row| row.i64(key)).filter(|n| *n > 0).unwrap_or(fallback);
    LaborConstants {
        ratio: positive("ApToLaborRatio", DEFAULT_AP_TO_LABOR_RATIO),
        unlock_level: positive("ApToLaborUnlockLevel", DEFAULT_AP_TO_LABOR_UNLOCK_LEVEL),
    }
}

fn control_level(state: &mut PlayerState) -> i64 {
    let slots = some_or!(state.object_rows(&["building", "roomSlots"]), return 0);
    slots.filter(|(_, slot)| slot.get_str("roomId").as_deref() == Some("CONTROL"))
        .map(|(_, slot)| crate::construction::completed_slot_level(
            slot.get_i64("state").unwrap_or_default(),
            slot.get_i64("level").unwrap_or_default(),
        ))
        .max()
        .unwrap_or_default()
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
) -> RuleResult<BuyLaborOutcome> {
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
) -> RuleResult<BuyLaborOutcome> {
    let constants = load_constants(package);
    let rejected = |reason, labor_value| Ok(BuyLaborOutcome {
        reject: Some(reason),
        labor_value,
        ..Default::default()
    });
    let Some(Value::Object(labor)) = state.get(&["building", "status", "labor"]) else {
        return rejected(BuyLaborReject::NoLabor, 0);
    };
    let current = labor.field_i64("value").unwrap_or_default();
    let max_value = labor.field_i64("maxValue").unwrap_or(current);
    let count = buy_count.or_else(|| cost_ap.map(|ap| ap.saturating_mul(constants.ratio)));
    let Some(count) = count.filter(|count| *count > 0) else {
        return rejected(BuyLaborReject::InvalidCount, current);
    };
    let with_ap = control_level(state) >= constants.unlock_level;
    // costAp 是理智报价，不能折成源石或按冲突的 buyCount 多扣理智。
    if cost_ap.is_some_and(|ap| {
        !with_ap || ap <= 0 || ap.checked_mul(constants.ratio) != Some(count)
    }) {
        return rejected(BuyLaborReject::InvalidCount, current);
    }
    let units = if with_ap { count } else { count.saturating_mul(DIAMOND_TO_LABOR) };
    if units > max_value.saturating_sub(current) {
        return rejected(BuyLaborReject::Capacity, current);
    }
    let (ap_spent, diamond_spent) = if with_ap {
        let cost = (count - 1) / constants.ratio + 1;
        if !dtnext_rules_core::item::debit_ap(state, package, now, cost)? {
            return rejected(BuyLaborReject::NotEnoughResource, current);
        }
        (cost, 0)
    } else {
        if state.get_i64_or_zero(&["status", "androidDiamond"]) < count {
            return rejected(BuyLaborReject::NotEnoughResource, current);
        }
        dtnext_rules_core::item::Resource::Wallet(dtnext_state::WalletCurrency::AndroidDiamond)
            .debit(state, None, "至纯源石", count)?;
        (0, count)
    };
    let next = current.saturating_add(units).min(max_value);
    if next != current {
        state.set_i64(&["building", "status", "labor", "value"], next)?;
    }
    if let Some(pkg) = package.filter(|_| with_ap) {
        crate::mission_progress::on_cost_ap(state, pkg, ap_spent)?;
    }
    Ok(BuyLaborOutcome {
        applied: true,
        ap_spent,
        diamond_spent,
        labor_gained: next - current,
        labor_value: next,
        reject: None,
    })
}
