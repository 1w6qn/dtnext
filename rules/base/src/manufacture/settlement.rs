use super::solution::write_plan;
use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
struct ManufacturedProduct {
    batches: i64,
    item_id: String,
    count: i64,
    costs: Vec<ManufactCost>,
    seconds: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettleOutcome {
    pub rooms: usize,
    /// 实际补满计划的制造站数量；客户端用正值决定是否显示补货提示。
    pub supplemented_rooms: usize,
    products: Vec<ManufacturedProduct>,
}

impl SettleOutcome {
    pub fn batches(&self) -> i64 {
        self.products
            .iter()
            .fold(0i64, |sum, product| sum.saturating_add(product.batches))
    }

    pub(super) fn record(&self, state: &mut PlayerState, package: Option<&Package>, now: i64) -> RuleResult {
        let batches = self.batches();
        if batches == 0 {
            return Ok(());
        }
        crate::medal::record_manufacture(state, batches)?;
        if let Some(package) = package {
            let spent_gold = self
                .products
                .iter()
                .flat_map(|product| &product.costs)
                .filter(|cost| cost.ty == "GOLD")
                .fold(0i64, |sum, cost| sum.saturating_add(cost.count));
            crate::mission::mission_only::record_gold(state, package, now, spent_gold)?;
            let gained = self
                .products
                .iter()
                .map(|product| (product.item_id.clone(), product.count))
                .collect::<Vec<_>>();
            crate::mission::on_manufacture_settle(state, package, now, &gained, batches)?;
            crate::medal::settle_manufacture_medals(state, package, now)?;
        }
        for product in &self.products {
            if let Some(seconds) = product.seconds {
                crate::report::assist_report_add_manufacture(
                    state,
                    now,
                    &product.item_id,
                    product.count,
                    seconds,
                )?;
            }
        }
        Ok(())
    }
}

pub fn settle_manufacture(
    state: &mut PlayerState,
    package: Option<&Package>,
    formulas: &HashMap<String, ManufactFormula>,
    room_slot_ids: &[String],
    supplement: i64,
    input_capacity: i64,
    ts: i64,
) -> RuleResult<SettleOutcome> {
    let mut out = SettleOutcome {
        rooms: room_slot_ids.len(),
        ..SettleOutcome::default()
    };
    for slot_id in room_slot_ids {
        if state.get(&path(slot_id, "state")).is_none() {
            continue;
        }
        let harvested = collect_room(state, formulas, slot_id, ts, &mut out)?;
        if reset_room_after_settle(
            state,
            formulas,
            slot_id,
            supplement,
            harvested,
            input_capacity.max(1),
            ts,
        )? {
            out.supplemented_rooms += 1;
        }
    }
    out.record(state, package, ts)?;
    Ok(out)
}

pub(super) fn merged_costs(costs: impl IntoIterator<Item = ManufactCost>) -> RuleResult<Vec<ManufactCost>> {
    let mut merged: Vec<ManufactCost> = Vec::new();
    for cost in costs.into_iter().filter(|cost| cost.count > 0) {
        // 预留记录保留同一资源首次出现的原始类型、物品 ID 和顺序。
        let previous = merged.iter_mut().find(|previous| previous.resource() == cost.resource());
        if let Some(previous) = previous {
            previous.count = previous
                .count
                .checked_add(cost.count).or_internal("制造配方成本溢出")?;
        } else {
            merged.push(cost);
        }
    }
    Ok(merged)
}

pub(super) fn collect_room(
    state: &mut PlayerState,
    formulas: &HashMap<String, ManufactFormula>,
    slot_id: &str,
    now: i64,
    out: &mut SettleOutcome,
) -> RuleResult<i64> {
    accrue_manufacture(state, formulas, slot_id, now)?;
    let harvested = state.get_i64_or_zero(&path(slot_id, "outputSolutionCnt"));
    if harvested <= 0 {
        return Ok(harvested);
    }
    let formula = some_or!(formula_for(state, formulas, slot_id)?, return Ok(harvested));
    let mut costs = merged_costs(formula.costs)?;
    let mut prepaid = reservation::read(state, slot_id)?;
    let batches = if prepaid.is_some() {
        harvested
    } else {
        crate::formula::affordable_batches(state, harvested, costs.iter().map(|cost| (cost.resource(), cost.count)))
    };
    let count = formula
        .count
        .max(0).checked_mul(batches).or_internal("制造产出数量溢出")?;
    for cost in &mut costs {
        cost.count = cost.count.checked_mul(batches).or_internal("制造消耗数量溢出")?;
    }
    let product = Resource::Inventory(&formula.item_id);
    let product_input = if prepaid.is_some() {
        0
    } else {
        costs.iter()
            .find(|cost| cost.resource() == product)
            .map_or(0, |cost| cost.count)
    };
    product.balance(state)
        .checked_sub(product_input)
        .and_then(|balance| balance.checked_add(count)).or_internal("制造产出库存溢出")?;
    if batches < harvested {
        // 普通收货继续排产未支付的批次。换方与取消按新计划覆盖剩余份数。
        let remain = state.get_i64_or_zero(&path(slot_id, "remainSolutionCnt"));
        let remain = remain.checked_add(harvested - batches).or_internal("制造排产份数溢出")?;
        set_field(state, slot_id, "remainSolutionCnt", remain)?;
    }
    if batches > 0 {
        if let Some(entry) = prepaid.as_mut() {
            entry.ready = 0;
            reservation::write(state, slot_id, entry)?;
            set_field(state, slot_id, "outputSolutionCnt", 0)?;
        } else {
            crate::item::pay_materials(
                state, None,
                costs.iter().map(|cost| (cost.id.as_str(), cost.ty == "GOLD", cost.count)),
            )?;
        }
        let speed = production_speed(state, slot_id);
        // 副手报告按旧配方和收货时的有效速度，累计各生产线实际投入的秒数。
        let seconds = (count > 0 && formula.cost_point > 0 && speed > 0.0)
            .then(|| (batches as f64 * formula.cost_point as f64 / speed).round() as i64);
        product.credit(state, count)?;
        out.products.push(ManufacturedProduct {
            batches,
            item_id: formula.item_id,
            count,
            costs,
            seconds,
        });
    } else {
        // 首次收货即使材料不足，已接管的产物库存会记录零余额。
        product.credit(state, 0)?;
    }
    Ok(harvested)
}

fn reset_room_after_settle(
    state: &mut PlayerState,
    formulas: &HashMap<String, ManufactFormula>,
    slot_id: &str,
    supplement: i64,
    harvested: i64,
    input_capacity: i64,
    ts: i64,
) -> RuleResult<bool> {
    let remain = state.get_i64_or_zero(&path(slot_id, "remainSolutionCnt"));
    let restocked = harvested > 0
        && supplement > 0
        && remain < input_capacity
        && formula_for(state, formulas, slot_id)?
            .is_some_and(|formula| !formula.has_costs());
    if restocked {
        set_field(state, slot_id, "remainSolutionCnt", input_capacity)?;
        if remain <= 0 {
            set_process_point(state, slot_id, 0.0)?;
            set_field(state, slot_id, "completeWorkTime", -1)?;
        }
    }
    if restocked || remain > 0 {
        set_field(state, slot_id, "outputSolutionCnt", 0)?;
        set_field(state, slot_id, "lastUpdateTime", ts)?;
        return Ok(restocked);
    }
    write_plan(state, slot_id, ts, None, false)?;
    if has_manufacture_reservation(state, slot_id) {
        reservation::clear(state, slot_id)?;
    }
    Ok(false)
}
