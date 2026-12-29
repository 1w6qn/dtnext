use dtnext_rules_core::prelude::*;
use dtnext_rules_core::tables::BUILDING_TABLE;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuyLaborReject {
    Locked,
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
    pub labor_gained: i64,
    pub labor_value: i64,
}

#[derive(Debug, Clone, Copy)]
struct LaborConstants {
    ratio: i64,
    unlock_level: i64,
}

fn load_constants(package: &Package) -> RuleResult<LaborConstants> {
    let root = package.root(BUILDING_TABLE)
        .or_internal("内容包缺少无人机兑换规则")?;
    let positive = |key| root.i64(key).filter(|n| *n > 0)
        .ok_or_else(|| RuleError::internal(format!("内容包无人机兑换参数无效：{key}")));
    Ok(LaborConstants {
        ratio: positive("ApToLaborRatio")?,
        unlock_level: positive("ApToLaborUnlockLevel")?,
    })
}

/// 制造和贸易共用无人机协助门槛；正在升级的中枢只计已完工等级。
pub fn assist_unlocked(state: &mut PlayerState, package: Option<&Package>) -> bool {
    package
        .and_then(|pkg| pkg.root(BUILDING_TABLE))
        .and_then(|root| root.i64("LaborAssistUnlockLevel"))
        .is_some_and(|required| required >= 0 && crate::construction::highest_level(state, "CONTROL") >= required)
}

pub fn buy_labor_at(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    cost_ap: Option<i64>,
) -> RuleResult<BuyLaborOutcome> {
    crate::construction::apply_timed_change(
        state,
        package,
        now,
        |candidate| buy_labor_inner(candidate, package, cost_ap, now),
        |outcome| outcome.applied,
    )
}

fn buy_labor_inner(
    state: &mut PlayerState,
    package: Option<&Package>,
    cost_ap: Option<i64>,
    now: i64,
) -> RuleResult<BuyLaborOutcome> {
    let package = package.or_internal("无人机兑换缺少内容包")?;
    let constants = load_constants(package)?;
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
    if crate::construction::highest_level(state, "CONTROL") < constants.unlock_level {
        return rejected(BuyLaborReject::Locked, current);
    }
    let Some(ap_spent) = cost_ap.filter(|cost| *cost > 0) else {
        return rejected(BuyLaborReject::InvalidCount, current);
    };
    let units = ap_spent.saturating_mul(constants.ratio);
    if units > max_value.saturating_sub(current) {
        return rejected(BuyLaborReject::Capacity, current);
    }
    if !dtnext_rules_core::item::debit_ap(state, Some(package), now, ap_spent)? {
        return rejected(BuyLaborReject::NotEnoughResource, current);
    }
    let next = current + units;
    state.set_i64(&["building", "status", "labor", "value"], next)?;
    crate::mission::progress::on_cost_ap(state, package, ap_spent)?;
    Ok(BuyLaborOutcome {
        applied: true,
        ap_spent,
        labor_gained: units,
        labor_value: next,
        reject: None,
    })
}
