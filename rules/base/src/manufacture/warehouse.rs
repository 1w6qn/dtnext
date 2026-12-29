use super::*;

/// 未启用施工仓容规则时仍按存档等级补齐。
pub fn backfill_warehouse_capacity(state: &mut PlayerState, package: &Package) -> RuleResult {
    fill_warehouse_capacity(state, package, false)
}

pub(super) fn fill_warehouse_capacity(state: &mut PlayerState, package: &Package, construction: bool) -> RuleResult {
    for slot in state.object_keys(&["building", "rooms", "MANUFACTURE"]).unwrap_or_default() {
        if state.get_str(&["building", "roomSlots", &slot, "roomId"]).as_deref() != Some("MANUFACTURE") {
            continue;
        }
        let cap = path(&slot, "capacity");
        let stored = state.get_i64(&cap).filter(|&value| value > 0);
        let level = state.get_i64_or_zero(&["building", "roomSlots", &slot, "level"]);
        let completed = if construction {
            let status = state.get_i64_or_zero(&["building", "roomSlots", &slot, "state"]);
            if status != 1 || level <= 1 {
                continue;
            }
            // v43 可能已经写入目标级默认值；保留其它显式配置和已入库产物。
            if stored.is_some() && stored != manufact_capacity(package, level) {
                continue;
            }
            crate::construction::completed_slot_level(status, level)
        } else if stored.is_none() {
            level
        } else {
            continue;
        };
        if let Some(value) = manufact_capacity(package, completed).filter(|&n| n > 0 && Some(n) != stored) {
            state.set_i64(&cap, value)?;
        }
    }
    Ok(())
}

/// 预计还能容纳的完整配方份数；旧存档语义或缺配置时不设仓容限制。
pub fn warehouse_available(
    state: &mut PlayerState,
    formula: &ManufactFormula,
    slot: &str,
    timestamp: i64,
) -> Option<i64> {
    warehouse_by_weight(state, slot, timestamp, formula.output_weight)
}

pub(super) fn warehouse_by_weight(
    state: &mut PlayerState, slot: &str, timestamp: i64, weight: i64,
) -> Option<i64> {
    if crate::ext::ext_get_i64(state, WAREHOUSE_ENABLED_AT)? > timestamp
        || weight <= 0
    {
        return None;
    }
    let base = state
        .get_i64(&path(slot, "capacity"))
        .filter(|capacity| *capacity > 0)?;
    let bonus = state.get_i64_or_zero(&["building", "rooms", "MANUFACTURE", slot, "buff", "capacity"]);
    let stored = state.get_i64_or_zero(&path(slot, "outputSolutionCnt"))
        .max(0);
    Some(
        (base.saturating_add(bonus).max(0) / weight)
            .saturating_sub(stored)
            .max(0),
    )
}

pub(crate) fn manufact_input_capacity(package: &Package) -> Option<i64> {
    package.root(BUILDING_TABLE)?
        .i64("ManufactInputCapacity").filter(|value| *value > 0)
}
