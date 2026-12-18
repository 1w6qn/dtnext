//! Costs that already left the player's spendable balance for one manufacture plan.

use dtnext_state::{PlayerState, WalletCurrency};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::RuleError;
use super::{ManufactCost, ManufactFormula, path};

const VERSION: u8 = 1;

fn key(slot: &str) -> [&str; 4] {
    [crate::ext::EXT, "building", "manufactureReservations", slot]
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Reservation {
    version: u8,
    pub(super) formula_id: String,
    pub(super) item_id: String,
    pub(super) item_count: i64,
    cost_point: i64,
    output_weight: i64,
    pub(super) costs: Vec<ManufactCost>,
    pub(super) remaining: i64,
    pub(super) ready: i64,
}

impl Reservation {
    pub(super) fn new(formula: &ManufactFormula, remaining: i64) -> Result<Self, RuleError> {
        let entry = Self {
            version: VERSION,
            formula_id: formula.formula_id.clone(),
            item_id: formula.item_id.clone(),
            item_count: formula.count,
            cost_point: formula.cost_point,
            output_weight: formula.output_weight,
            costs: super::merged_costs(formula.costs.iter().cloned())?,
            remaining,
            ready: 0,
        };
        entry.validate()?;
        Ok(entry)
    }

    fn validate(&self) -> Result<(), RuleError> {
        if self.version != VERSION
            || self.formula_id.is_empty()
            || self.item_id.is_empty()
            || self.item_count <= 0
            || self.cost_point <= 0
            || self.output_weight < 0
            || self.remaining < 0
            || self.ready < 0
            || self.costs.is_empty()
            || self.costs.iter().any(|cost| cost.id.is_empty() || cost.count <= 0)
        {
            return Err(RuleError::internal("制造原料预留记录无效"));
        }
        Ok(())
    }

    pub(super) fn formula(&self) -> ManufactFormula {
        ManufactFormula {
            formula_id: self.formula_id.clone(),
            item_id: self.item_id.clone(),
            count: self.item_count,
            cost_point: self.cost_point,
            output_weight: self.output_weight,
            costs: self.costs.clone(),
            require_rooms: Vec::new(),
            require_stages: Vec::new(),
        }
    }
}

pub(crate) fn exists(state: &mut PlayerState, slot: &str) -> bool {
    state.get(&key(slot)).is_some()
}

pub(super) fn read(state: &mut PlayerState, slot: &str) -> Result<Option<Reservation>, RuleError> {
    let Some(wire) = state.get(&key(slot)) else { return Ok(None); };
    let entry: Reservation = serde_json::from_value(wire)
        .map_err(|_| RuleError::internal("制造原料预留记录无法读取"))?;
    entry.validate()?;
    if state.get_str(&path(slot, "formulaId")).as_deref() != Some(entry.formula_id.as_str())
        || state.get_i64(&path(slot, "remainSolutionCnt")).unwrap_or(0) != entry.remaining
        || state.get_i64(&path(slot, "outputSolutionCnt")).unwrap_or(0) != entry.ready
    {
        return Err(RuleError::internal("制造排产与原料预留记录不一致"));
    }
    Ok(Some(entry))
}

pub(super) fn write(
    state: &mut PlayerState, slot: &str, entry: &Reservation,
) -> Result<(), RuleError> {
    state.set_value(&key(slot), serde_json::to_value(entry)
        .map_err(|_| RuleError::internal("制造原料预留记录无法编码"))?)?;
    Ok(())
}

pub(super) fn clear(state: &mut PlayerState, slot: &str) -> Result<(), RuleError> {
    state.remove_value(&key(slot))?;
    Ok(())
}

pub(super) fn mark_ready(
    state: &mut PlayerState, slot: &str, produced: i64,
) -> Result<(), RuleError> {
    if produced <= 0 {
        return Ok(());
    }
    let Some(mut entry) = read(state, slot)? else { return Ok(()); };
    entry.remaining = entry.remaining.checked_sub(produced).filter(|n| *n >= 0)
        .ok_or_else(|| RuleError::internal("制造完成份数超过预留"))?;
    entry.ready = entry.ready.checked_add(produced)
        .ok_or_else(|| RuleError::internal("制造预留份数溢出"))?;
    write(state, slot, &entry)
}

#[derive(Debug, Ord, PartialOrd, Eq, PartialEq)]
enum Balance<'a> {
    Gold,
    Item(&'a str),
}

/// Release the unfinished portion of the old plan and book the new one in a
/// single balance calculation. No wallet changes on rejection.
pub(super) fn exchange(
    state: &mut PlayerState,
    old: Option<&Reservation>,
    new: Option<&Reservation>,
) -> Result<bool, RuleError> {
    let mut net = BTreeMap::new();
    for (entry, sign) in [(old, 1i128), (new, -1i128)] {
        if let Some(entry) = entry {
            for cost in &entry.costs {
                let key = if cost.ty == "GOLD" { Balance::Gold } else { Balance::Item(&cost.id) };
                let amount = i128::from(cost.count) * i128::from(entry.remaining);
                let current = net.entry(key).or_insert(0i128);
                *current = current.checked_add(sign * amount)
                    .ok_or_else(|| RuleError::internal("制造原料预留收支溢出"))?;
            }
        }
    }
    let mut balances = Vec::new();
    for (key, diff) in net {
        if diff == 0 {
            continue;
        }
        let balance = match key {
            Balance::Gold => state.wallet_balance(WalletCurrency::Gold),
            Balance::Item(item) => state.inventory_count(item),
        };
        let next = i128::from(balance).checked_add(diff)
            .ok_or_else(|| RuleError::internal("制造原料预留余额溢出"))?;
        if next < 0 {
            return Ok(false);
        }
        balances.push((key, i64::try_from(next)
            .map_err(|_| RuleError::internal("制造原料预留余额溢出"))?));
    }
    for (key, balance) in balances {
        match key {
            Balance::Gold => { state.wallet_set(WalletCurrency::Gold, balance)?; }
            Balance::Item(item) => { state.inventory_set(item, balance)?; }
        }
    }
    Ok(true)
}
