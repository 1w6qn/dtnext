//! 取仓容、赤金收支与生产工时松弛的交集。
use super::*;

pub(super) struct Envelope {
    lmd: i64,
    exp: i64,
    bars: i64,
    premium: i64,
    imported: i64,
    price: i64,
    long_bonus: Option<i64>,
    pub(super) long_orders: Option<rules::trading::LongOrderBound>,
    production: i128,
    weights: (i128, i128),
    pub(super) work: Option<work::Work>,
}

pub(super) struct Ceiling {
    pub(super) top: Node,
    pub(super) rank: candidates::Rank,
    pub(super) capacity: Option<Value>,
    pub(super) possible: bool,
    pub(super) station_frontier: bool,
}

impl Envelope {
    pub(super) fn new(
        model: &Model<'_>,
        state: &mut PlayerState,
        shifts: &[Shift],
    ) -> Option<Self> {
        let start = shifts.first()?.start;
        let opts = model.options;
        if opts.orundum.is_some() || opts.max_drones > 0 || opts.drain_natural_drones {
            return None;
        }
        let mut occupants = BTreeSet::new();
        for slot in state.object_keys(&["building", "roomSlots"])? {
            if state
                .get_i64(&["building", "roomSlots", &slot, "completeConstructTime"])
                .is_some_and(|t| t > start)
                || room_ids(state, &slot)
                    .into_iter()
                    .any(|i| i > 0 && !occupants.insert(i))
            {
                return None;
            }
        }
        let warehouse = rules::ext::ext_get_i64(state, &["building", "manufactureWarehouseAt"])
            .is_some_and(|t| t <= start);
        let mut factory = BTreeMap::new();
        let mut trade = BTreeMap::new();
        let mut stock_limit = 0;
        let rate = model.tick.trading.gold_rate;
        // 放宽等级条件覆盖已解锁的所有档位。没有零交付技能时，可直接给每根赤金定价。
        let mut free_orders = false;
        let mut two_bar_special = false;
        for key in state.object_keys(&["troop", "chars"])? {
            let id = state.get_str(&["troop", "chars", &key, "charId"])?;
            let phase = state
                .get_i64(&["troop", "chars", &key, "evolvePhase"])
                .unwrap_or(0);
            for b in rules::building_skills::active_buffs(
                model.package,
                &id,
                i64::MAX,
                phase,
                "TRADING",
                false,
            ) {
                free_orders |= b.buff_id.starts_with("trade_ord_pepe");
                two_bar_special |= b.buff_id.starts_with("trade_ord_closure");
            }
        }
        let mut alternatives = Vec::new();
        let weights = match opts.objective {
            Objective::Lmd => (1, 0),
            Objective::Experience => (0, 1),
            Objective::Balanced => (i128::from(opts.lmd_weight), i128::from(opts.exp_weight)),
        };
        let mut bounds = Self {
            lmd: 0,
            exp: 0,
            bars: 0,
            premium: 0,
            imported: 0,
            price: rate,
            long_orders: None,
            long_bonus: (!free_orders
                && !two_bar_special
                && rate >= rules::trading::DEFAULT_GOLD_RATE)
                .then_some(0),
            production: 0,
            weights,
            work: None,
        };
        for r in &model.rooms {
            let id = r.id.as_str();
            match r.kind.as_str() {
                "MANUFACTURE" => {
                    if rules::ext::ext_get(state, &["building", "manufactureReservations", id])
                        .is_some()
                    {
                        return None;
                    }
                    let room = state.get(&["building", "rooms", "MANUFACTURE", id])?;
                    let capacity = room["capacity"].as_i64().unwrap_or(0);
                    let extra = factory.entry(r.seats).or_insert_with(|| {
                        rules::room_speed::manufacture_capacity_bonus_bound(
                            model.package,
                            state,
                            r.seats,
                        )
                    });
                    let input = model
                        .input_capacity
                        .max(room["remainSolutionCnt"].as_i64().unwrap_or(0));
                    let mut exp = 0;
                    let mut bars = 0;
                    for recipe in current_formula(state, id)
                        .iter()
                        .chain(&r.production.options)
                        .chain(&r.production.mandatory)
                    {
                        let f = model.formulas.get(recipe)?;
                        if !free_formula(f) {
                            return None;
                        }
                        // 无法界定仓容时仍受排产份数限制。一次换方会先结清旧库存。
                        let mut batches = input;
                        if warehouse && capacity > 0 && f.output_weight > 0 {
                            if let Some(bonus) = *extra {
                                let bonus =
                                    bonus.max(room["buff"]["capacity"].as_i64().unwrap_or(0));
                                batches =
                                    batches.min(capacity.saturating_add(bonus) / f.output_weight);
                            }
                        }
                        let count = batches.saturating_mul(f.count.max(0));
                        exp = exp.max(
                            count.saturating_mul(*model.exp_items.get(&f.item_id).unwrap_or(&0)),
                        );
                        if f.item_id == GOLD_BAR {
                            bars = bars.max(count);
                        }
                    }
                    bounds.exp = bounds.exp.saturating_add(exp);
                    bounds.bars = bounds.bars.saturating_add(bars);
                    alternatives.push((bars, exp));
                }
                "TRADING" => {
                    let level = state.get_i64(&["building", "roomSlots", id, "level"])?;
                    let &(limit, gain) = trade
                        .entry((level, r.seats))
                        .or_insert_with(|| {
                            rules::trading::order_envelope(
                                model.package,
                                state,
                                model.tick.trading,
                                level,
                                r.seats,
                            )
                        })
                        .as_ref()?;
                    let room = state.get(&["building", "rooms", "TRADING", id])?;
                    let stock = room["stock"].as_array()?;
                    let pending = rules::ext::ext_get(state, &["building", "pendingTrade", id]);
                    let mut imported = 0;
                    for order in stock.iter().chain(pending.iter()) {
                        if let Some(o) = gold_order(id, order) {
                            imported = imported.max(o.lmd);
                            bounds.imported = bounds.imported.checked_add(o.lmd)?;
                        }
                    }
                    let peak = gain.max(imported);
                    if let Some(bonus) = &mut bounds.long_bonus {
                        *bonus = (*bonus).max(gain - rate.checked_mul(4)?);
                    }
                    let slots = limit
                        .max(room["stockLimit"].as_i64().unwrap_or(0))
                        .max(stock.len() as i64);
                    stock_limit = stock_limit.max(slots);
                    bounds.lmd = bounds.lmd.saturating_add(slots.saturating_mul(peak));
                    // 普通/违约订单按实耗赤金计价，长单至少耗四根。两根赤金的
                    // 特殊单至多支付三根的价值。低汇率下固定收益可能更高，放弃折价。
                    let premium = if rate < rules::trading::DEFAULT_GOLD_RATE {
                        peak
                    } else if free_orders {
                        rate.checked_mul(2)?.max(gain - rate.checked_mul(4)?)
                    } else {
                        bounds.price = bounds.price.max(gain.checked_add(3)? / 4);
                        if two_bar_special {
                            bounds.price =
                                bounds.price.max(rate.checked_mul(3)?.checked_add(1)? / 2);
                        }
                        0
                    };
                    bounds.premium = bounds.premium.checked_add(slots.checked_mul(premium)?)?;
                }
                _ => {}
            }
        }
        // 每班每站最多使用一种配方，赤金和经验不能各取一次最大值。
        for (bars, exp) in alternatives {
            bounds.production += (weights.0 * i128::from(bars.checked_mul(bounds.price)?))
                .max(weights.1 * i128::from(exp));
        }
        bounds.work = work::Work::new(model, state);
        if bounds.work.is_some() && bounds.long_bonus.is_some_and(|b| b > 0) {
            if let Some(last) = shifts.iter().rposition(|s| s.visit_at_end) {
                let durations: Vec<_> = shifts[..=last].iter().map(|s| s.end - s.start).collect();
                bounds.long_orders = rules::trading::LongOrderBound::new(
                    model.package,
                    state,
                    start,
                    &durations,
                    stock_limit,
                );
            }
        }
        Some(bounds)
    }

    fn remaining_premiums(
        &self,
        model: &Model<'_>,
        state: &mut PlayerState,
        shifts: &[Shift],
    ) -> Option<i64> {
        let bound = self.long_orders.as_ref()?;
        let periods = shifts.iter().rposition(|s| s.visit_at_end)? + 1;
        let first = bound.full_orders.len().checked_sub(periods)?;
        if first == 0 {
            return Some(bound.max_orders);
        }
        // 前面班次的工时不能转移。只保留已成单、锁单和可能尚在计时的导入单。
        let mut remaining = bound.full_orders[first..].iter().sum::<i64>() + periods as i64 - 1;
        let mut legacy = 0;
        let rate = model.tick.trading.gold_rate;
        for r in model.rooms.iter().filter(|r| r.kind == "TRADING") {
            let room = state.get(&["building", "rooms", "TRADING", &r.id])?;
            if room["lastUpdateTime"].as_i64()? < shifts[0].start {
                return None;
            }
            let pending = rules::ext::ext_get(state, &["building", "pendingTrade", &r.id]);
            for order in room["stock"].as_array()?.iter().chain(pending.iter()) {
                if gold_order(&r.id, order).is_some_and(|o| o.lmd > o.cost.saturating_mul(rate)) {
                    remaining += 1;
                }
            }
            let next = &room["next"];
            if pending.is_none() && next["processPoint"].as_f64()? < next["maxPoint"].as_f64()? {
                legacy += 1;
            }
            // 换人前还可能以旧班人员锁一单。
            if room_ids(state, &r.id).contains(&bound.holder) {
                remaining += 1;
            }
        }
        Some(remaining + legacy.min(bound.imported_clocks))
    }

    pub(super) fn ceiling(
        &self,
        model: &Model<'_>,
        node: &Node,
        visits: i64,
        shifts: &[Shift],
        seconds: i64,
        report: bool,
    ) -> Ceiling {
        let mut top = node.fork();
        if visits == 0 {
            return Ceiling {
                rank: model.rank(&top, true),
                capacity: None,
                possible: true,
                station_frontier: false,
                top,
            };
        }
        // 已完工未领取的批次独立于剩余排产，换方和上线都可能将其收入库存。
        for r in model.rooms.iter().filter(|r| r.kind == "MANUFACTURE") {
            if let Some(f) =
                current_formula(&mut top.state, &r.id).and_then(|k| model.formulas.get(&k))
            {
                let n = top
                    .state
                    .get_i64(&[
                        "building",
                        "rooms",
                        "MANUFACTURE",
                        &r.id,
                        "outputSolutionCnt",
                    ])
                    .unwrap_or(0)
                    .max(0)
                    .saturating_mul(f.count.max(0));
                top.exp = top.exp.saturating_add(
                    n.saturating_mul(*model.exp_items.get(&f.item_id).unwrap_or(&0)),
                );
                if f.item_id == GOLD_BAR {
                    top.bars = top.bars.saturating_add(n);
                }
            }
        }
        let keep = model
            .reserve
            .max(model.options.end_gold_reserve.unwrap_or(0));
        let rate = self.price;
        let (wl, we) = self.weights;
        let extra = self
            .premium
            .saturating_mul(visits)
            .saturating_add(self.imported);
        let opening = wl
            * (i128::from(node.lmd)
                + i128::from(extra)
                + i128::from(top.bars.saturating_sub(keep)) * i128::from(rate))
            + we * i128::from(top.exp);
        let mut joint = opening + i128::from(visits) * self.production;
        let mut exp = self.exp.saturating_mul(visits);
        let mut bars = self.bars.saturating_mul(visits);
        let order_budget = self.long_orders.as_ref().map_or(i64::MAX, |bound| {
            let remaining = self
                .remaining_premiums(model, &mut top.state, shifts)
                .unwrap_or(bound.max_orders)
                .min(bound.max_orders);
            // 导入收益另计，无法区分其来源时不扣次。没有明细的步骤同样放宽。
            if self.imported != 0 {
                return remaining;
            }
            let used = node
                .steps
                .iter()
                .filter_map(|step| step.details.as_ref())
                .flat_map(|s| &s.deliver_at_end)
                .filter(|o| {
                    o["goldBars"]
                        .as_i64()
                        .zip(o["lmd"].as_i64())
                        .is_some_and(|(n, v)| v > n.saturating_mul(model.tick.trading.gold_rate))
                })
                .count();
            remaining.min((bound.max_orders - used as i64).max(0))
        });
        let cash = |bars: i64, batches: bool| {
            let available = bars.saturating_sub(keep).max(0);
            // 只有长单能溢价时，每领取一次加成至少需要四根。
            let gain = match self.long_bonus {
                Some(bonus) if batches => {
                    let unit = i128::from(model.tick.trading.gold_rate);
                    let bonus = i128::from(bonus);
                    let count = (available / 4).min(order_budget);
                    let mut payout = i128::from(available) * unit + i128::from(count) * bonus;
                    // 普通单最少两根。余一根时只能放弃这根，或少领一笔溢价。
                    if available - count * 4 == 1 {
                        payout -= if available == 1 {
                            unit
                        } else {
                            unit.min(bonus)
                        };
                    }
                    payout.min(i128::from(i64::MAX)) as i64
                }
                _ => available.saturating_mul(rate),
            };
            gain.saturating_add(extra)
                .min(self.lmd.saturating_mul(visits))
        };
        let value = |gold: i64, xp: i64| {
            let stock = top.bars.saturating_add(gold.min(bars));
            let lmd = top.lmd.saturating_add(cash(stock, true));
            let xp = top.exp.saturating_add(xp.min(exp));
            (stock >= keep && lmd >= model.options.min_lmd && xp >= model.options.min_exp)
                .then(|| wl * i128::from(lmd) + we * i128::from(xp))
        };
        let mut capacity = None;
        let mut possible = true;
        let mut station_frontier = false;
        let mut applied = false;
        if let Some(output) = self
            .work
            .as_ref()
            .and_then(|w| w.output(model, &mut top.state, shifts, seconds, value))
        {
            applied = true;
            if report {
                let stock = top.bars.saturating_add(bars);
                let lmd = top.lmd.saturating_add(cash(stock, false));
                let xp = top.exp.saturating_add(exp);
                let objective = (wl * i128::from(lmd) + we * i128::from(xp)).min(joint);
                capacity = Some(json!({"objective":objective,"lmd":lmd,"exp":xp,"goldBars":stock}));
            }
            exp = exp.min(output.exp);
            bars = bars.min(output.bars);
            station_frontier = output.station_frontier;
            if let Some(objective) = output.objective {
                joint = joint.min(objective);
            } else {
                possible = false;
            }
        }
        top.exp = top.exp.saturating_add(exp);
        top.bars = top.bars.saturating_add(bars);
        top.lmd = top.lmd.saturating_add(cash(top.bars, applied));
        let mut rank = model.rank(&top, true);
        rank.0 = rank.0.min(joint);
        Ceiling {
            top,
            rank,
            capacity,
            possible,
            station_frontier,
        }
    }
}
