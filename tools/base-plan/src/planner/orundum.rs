use super::*;

const SHARD: &str = "3141";
const ORUNDUM: &str = "4003";

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OrundumPlan {
    pub min: i64,
    pub manufacture_slot: String,
    pub trade_slot: String,
    pub formula: String,
    #[serde(default)]
    pub accelerate_orders: bool,
    #[serde(default)]
    pub material_budget: BTreeMap<String, i64>,
}

pub(super) fn balance(state: &mut PlayerState) -> i64 {
    state
        .get_i64(&["status", "diamondShard"])
        .unwrap_or_default()
}

pub(super) fn validate(
    plan: &OrundumPlan,
    options: &Options,
    rooms: &[Room],
    formulas: &std::collections::HashMap<String, rules::ManufactFormula>,
    state: &mut PlayerState,
    trading: &rules::TradingConstants,
) -> Result<()> {
    ensure!(plan.min > 0, "orundum.min must be positive");
    ensure!(
        rooms
            .iter()
            .any(|r| r.id == plan.manufacture_slot && r.kind == "MANUFACTURE"),
        "orundum.manufacture_slot must be a finished manufacturing room"
    );
    ensure!(
        rooms
            .iter()
            .any(|r| r.id == plan.trade_slot && r.kind == "TRADING")
            && state
                .get_i64(&["building", "roomSlots", &plan.trade_slot, "level"])
                .is_some_and(|lv| lv >= trading.strategy_unlock_level.max(1)),
        "orundum.trade_slot must be a finished trading room with the orundum strategy unlocked"
    );
    ensure!(
        !options.room_production.contains_key(&plan.manufacture_slot),
        "orundum.manufacture_slot conflicts with room_production"
    );
    ensure!(
        formulas.get(&plan.formula).is_some_and(|f| {
            f.item_id == SHARD
                && f.count > 0
                && f.cost_point > 0
                && !free_formula(f)
                && rules::formula_unlock::requirements_satisfied(
                    state,
                    &f.require_rooms,
                    &f.require_stages,
                )
        }),
        "orundum.formula must be an unlocked, paid originium-shard recipe"
    );
    let recipe = &formulas[&plan.formula];
    for (id, &limit) in &plan.material_budget {
        ensure!(
            limit >= 0,
            "orundum.material_budget[{id}] must be nonnegative"
        );
        ensure!(
            recipe
                .costs
                .iter()
                .any(|c| c.id == *id && c.count > 0 && c.ty != "GOLD"),
            "orundum.material_budget[{id}] is not a material in the selected recipe"
        );
    }
    Ok(())
}

// 库存中的实际订单已覆盖目标时，可按缺口排产，避免为整条队列预付无用材料。
fn queued_shards(state: &mut PlayerState, slot: &str, mut goal: i64) -> Option<i64> {
    if goal == 0 {
        return Some(0);
    }
    let stock = state.get(&["building", "rooms", "TRADING", slot, "stock"])?;
    let mut needed = 0_i64;
    for order in stock.as_array()? {
        let gain = &order["gain"];
        if gain["id"].as_str() != Some(ORUNDUM) || gain["type"].as_str() != Some("DIAMOND_SHD") {
            continue;
        }
        let value = gain["count"].as_i64().filter(|n| *n > 0)?;
        for cost in order["delivery"].as_array()? {
            if cost["id"].as_str() != Some(SHARD) {
                return None;
            }
            needed = needed.checked_add(cost["count"].as_i64().filter(|n| *n > 0)?)?;
        }
        goal = goal.saturating_sub(value);
        if goal <= 0 {
            return Some(needed);
        }
    }
    None
}

// 同时保留收益高的班表和尚未结成订单但有玉/碎片进度的班表。
pub(super) fn retain_frontier(nodes: &mut Vec<Node>, beam: usize, goal: i64, model: &Model<'_>) {
    let mut all: Vec<Option<Node>> = std::mem::take(nodes).into_iter().map(Some).collect();
    let mut ready = all
        .iter()
        .enumerate()
        .filter_map(|(i, n)| n.as_ref().filter(|n| n.orundum >= goal).map(|_| i))
        .take(beam)
        .collect::<Vec<_>>();
    let plan = model.options.orundum.as_ref().expect("orundum search");
    let mut emerging: Vec<_> = all
        .iter_mut()
        .enumerate()
        .filter_map(|(i, n)| {
            let n = n.as_mut()?;
            if n.orundum >= goal {
                return None;
            }
            let shards = n.state.inventory_count(SHARD);
            let active = current_formula(&mut n.state, &plan.manufacture_slot).as_ref()
                == Some(&plan.formula);
            // 库存不是交付，但可用于识别尚未交单的候选。
            Some((i, (n.orundum, active, shards, model.rank(n, false))))
        })
        .collect();
    emerging.sort_by_key(|(_, score)| std::cmp::Reverse(*score));
    ready.extend(emerging.into_iter().take(beam).map(|(i, _)| i));
    // 另外保留高现金路线，允许先攒钱再开玉站。
    for n in all.iter_mut().take(beam) {
        if let Some(node) = n.take() {
            nodes.push(node);
        }
    }
    for i in ready {
        if let Some(node) = all[i].take() {
            nodes.push(node);
        }
    }
}

impl Model<'_> {
    pub(super) fn orundum_start_actions(
        &self,
        state: &mut PlayerState,
        active: bool,
        spent: &BTreeMap<String, i64>,
        delivered: i64,
        actions: &mut Vec<Action>,
    ) {
        let Some(plan) = &self.options.orundum else {
            return;
        };
        let factory = &plan.manufacture_slot;
        let current = current_formula(state, factory);
        let same_paid_recipe = current.as_ref() == Some(&plan.formula);
        let running =
            state.get_i64(&["building", "rooms", "MANUFACTURE", factory, "state"]) == Some(1);
        let remaining = state
            .get_i64(&[
                "building",
                "rooms",
                "MANUFACTURE",
                factory,
                "remainSolutionCnt",
            ])
            .unwrap_or_default()
            .max(0);
        let prepaid = same_paid_recipe
            && dtnext_rules_core::ext::ext_get_i64(
                state,
                &["building", "manufactureReservations", factory, "remaining"],
            ) == Some(remaining);
        let unsettled = if same_paid_recipe && !prepaid {
            state
                .get_i64(&[
                    "building",
                    "rooms",
                    "MANUFACTURE",
                    factory,
                    "outputSolutionCnt",
                ])
                .unwrap_or_default()
                .max(0)
        } else {
            0
        };
        let recipe = &self.formulas[&plan.formula];
        // 服务端换方时对整队列预扣。仅看预算上限会在仓库或钱包不足时丢掉整条可行路线。
        let mut units = BTreeMap::<Option<&str>, i64>::new();
        for c in recipe.costs.iter().filter(|c| c.count > 0) {
            let id = (c.ty != "GOLD").then_some(c.id.as_str());
            let cost = units.entry(id).or_default();
            *cost = cost.saturating_add(c.count);
        }
        let mut budget_runs = i64::MAX;
        for (id, cost) in units {
            let available = if let Some(id) = id {
                let stock = state.inventory_count(id);
                plan.material_budget.get(id).map_or(stock, |limit| {
                    stock.min(limit.saturating_sub(spent.get(id).copied().unwrap_or(0)))
                })
            } else {
                state.get_i64(&["status", "gold"]).unwrap_or_default()
            };
            budget_runs = budget_runs.min(available.max(0) / cost);
        }
        let funded = if prepaid { remaining } else { 0 };
        let mut queue = self.input_capacity.min(
            budget_runs
                .saturating_sub(unsettled)
                .max(0)
                .saturating_add(funded),
        );
        if active {
            let goal = plan.min.saturating_sub(delivered).max(0);
            if let Some(shards) = queued_shards(state, &plan.trade_slot, goal) {
                let missing = shards.saturating_sub(state.inventory_count(SHARD)).max(0);
                let runs = missing.saturating_add(recipe.count - 1) / recipe.count;
                queue = queue.min(runs.saturating_sub(unsettled).max(0));
            }
        }
        if active && queue > 0 {
            let refill = remaining <= self.input_capacity / 3 && queue > remaining;
            let trim = remaining > queue;
            if !running || !same_paid_recipe || refill || trim {
                actions.push(Action::Formula(
                    factory.clone(),
                    plan.formula.clone(),
                    Some(queue),
                ));
            }
        } else if let Some(gold) = self
            .gold_formula
            .as_ref()
            .filter(|gold| !running || current.as_ref() != Some(*gold))
        {
            // 没有新的预算时仍可开玉贸易，用期初库存/已支付的碎片交单。
            actions.push(Action::Formula(factory.clone(), gold.clone(), None));
        }
        let trade = &plan.trade_slot;
        let strategy = if active { "O_DIAMOND" } else { "O_GOLD" };
        if state
            .get_str(&["building", "rooms", "TRADING", trade, "strategy"])
            .as_deref()
            != Some(strategy)
        {
            actions.push(if active {
                Action::TradeOrundum(trade.clone())
            } else {
                Action::TradeGold(trade.clone())
            });
        }
    }

    pub(super) fn deliver_orundum(
        &self,
        state: &mut PlayerState,
        now: i64,
        only_order: Option<i64>,
    ) -> Result<Vec<Value>> {
        let Some(plan) = &self.options.orundum else {
            return Ok(vec![]);
        };
        let slot = &plan.trade_slot;
        let orders = state
            .get(&["building", "rooms", "TRADING", slot, "stock"])
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default();
        let mut deliveries = Vec::new();
        for order in orders {
            if order["gain"]["id"].as_str() != Some(ORUNDUM) {
                continue;
            }
            let Some(id) = order["instId"].as_i64() else {
                continue;
            };
            if only_order.is_some_and(|expected| expected != id) {
                continue;
            }
            let Some(receipt) = self.deliver_order(state, now, slot, id)? else {
                continue;
            };
            let gain = receipt
                .gain
                .filter(|gain| gain.id == ORUNDUM)
                .map_or(0, |gain| gain.count);
            deliveries.push(json!({
                "slotId": slot, "orderId": receipt.inst_id, "goldBars": 0, "lmd": 0, "orundum": gain,
            }));
        }
        Ok(deliveries)
    }

    pub(super) fn boost_orundum_orders(
        &self,
        state: &mut PlayerState,
        now: i64,
        budget: i64,
        opening_orundum: i64,
        actions: &mut Vec<Value>,
        deliveries: &mut Vec<Value>,
    ) -> Result<i64> {
        let Some(plan) = self
            .options
            .orundum
            .as_ref()
            .filter(|p| p.accelerate_orders)
        else {
            return Ok(0);
        };
        let slot = &plan.trade_slot;
        let mut spent = 0;
        while spent < budget && balance(state).saturating_sub(opening_orundum) < plan.min {
            let Some(id) = state.get_i64(&["building", "rooms", "TRADING", slot, "next", "order"])
            else {
                break;
            };
            let locked = dtnext_rules_core::ext::ext_get(state, &["building", "pendingTrade", slot])
                .filter(|o| o["instId"].as_i64() == Some(id));
            let jade_order = locked.as_ref().map_or_else(
                || {
                    state
                        .get_str(&["building", "rooms", "TRADING", slot, "strategy"])
                        .as_deref()
                        == Some("O_DIAMOND")
                },
                |o| o["type"].as_str() == Some("O_DIAMOND"),
            );
            if !jade_order {
                break;
            }
            let mut trial = state.fork();
            let outcome = self.accelerate_trade(&mut trial, slot, id, budget - spent, now)?;
            if !outcome.applied || outcome.drone_cost <= 0 || outcome.drone_cost > budget - spent {
                break;
            }
            let delivered = self.deliver_orundum(&mut trial, now, Some(id))?;
            if delivered.is_empty() {
                break;
            }
            spent += outcome.drone_cost;
            *state = trial;
            actions.push(json!({"route":"/building/accelerateOrder",
                "body":{"slotId":slot,"orderId":id,"cost":outcome.drone_cost}}));
            actions.extend(delivered.iter().map(delivery_action));
            deliveries.extend(delivered);
        }
        Ok(spent)
    }
}

impl Model<'_> {
    pub(super) fn orundum_catalog(&self, opening: &PlayerState, best: &Node) -> Value {
        let mut start = opening.fork();
        let mut end = best.state.fork();
        let factories = self
            .rooms
            .iter()
            .filter(|r| r.kind == "MANUFACTURE")
            .map(|r| r.id.as_str())
            .collect::<Vec<_>>();
        let trades = self
            .rooms
            .iter()
            .filter(|r| {
                r.kind == "TRADING"
                    && start
                        .get_i64(&["building", "roomSlots", &r.id, "level"])
                        .is_some_and(|level| {
                            level >= self.tick.trading.strategy_unlock_level.max(1)
                        })
            })
            .map(|r| r.id.as_str())
            .collect::<Vec<_>>();
        let mut recipes = Vec::new();
        for recipe in self
            .formulas
            .values()
            .filter(|f| f.item_id == SHARD && f.count > 0 && f.cost_point > 0 && !free_formula(f))
        {
            if !rules::formula_unlock::requirements_satisfied(
                &mut start,
                &recipe.require_rooms,
                &recipe.require_stages,
            ) {
                continue;
            }
            let mut materials = Vec::new();
            let mut wallet = 0_i64;
            for cost in recipe.costs.iter().filter(|cost| cost.count > 0) {
                if cost.ty == "GOLD" {
                    wallet = wallet.saturating_add(cost.count);
                    continue;
                }
                let id = cost.id.as_str();
                let item = self.package.record("item_table", "Items", id);
                let title = item.as_ref().and_then(|row| row.str("Name")).unwrap_or(id);
                let sources = item
                    .into_iter()
                    .flat_map(|row| row.records("StageDropList"))
                    .filter_map(|source| source.str("StageId"))
                    .filter_map(|stage| self.package.record("stage_table", "Stages", stage))
                    .filter_map(|stage| stage.str("Code"))
                    .filter(|code| !code.is_empty())
                    .take(4)
                    .collect::<Vec<_>>();
                materials.push(json!({
                    "id":id, "name":title, "perBatch":cost.count, "stageCodes":sources,
                    "opening":start.inventory_count(id), "closing":end.inventory_count(id),
                    "reserved":self.options.daily.material_floor.get(id),
                    "spent":best.orundum_materials_spent.get(id).copied().unwrap_or(0)
                }));
            }
            recipes.push(json!({
                "formula":recipe.formula_id, "partsPerBatch":recipe.count, "lmdPerBatch":wallet,
                "materials":materials
            }));
        }
        let mut prepaid = BTreeMap::new();
        for slot in &factories {
            if current_formula(&mut start, slot)
                .and_then(|id| self.formulas.get(&id))
                .is_some_and(|f| f.item_id == SHARD)
            {
                if let Some(count) = dtnext_rules_core::ext::ext_get_i64(
                    &mut start,
                    &["building", "manufactureReservations", slot, "remaining"],
                )
                .filter(|count| *count > 0)
                {
                    prepaid.insert(*slot, count);
                }
            }
        }
        json!({
            "factories":factories, "trades":trades, "recipes":recipes, "prepaidBatches":prepaid,
            "openingShards":start.inventory_count(SHARD), "closingShards":end.inventory_count(SHARD),
            "openingLmd":start.get_i64(&["status","gold"]).unwrap_or_default()
        })
    }
}
