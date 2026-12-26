use super::*;
use candidates::Rank;
use super::trade::TradeBudget;

pub(super) fn collect_completed(model: &Model<'_>, top: &mut Node) {
    // 已完工未领取的批次独立于剩余排产，换方和上线都可能将其收入库存。
    for room in model.rooms.iter().filter(|r| r.kind == "MANUFACTURE") {
        let Some(formula) = current_formula(&mut top.state, &room.id)
            .and_then(|k| model.formulas.get(&k))
        else { continue };
        let count = top.state
            .get_i64(&["building", "rooms", "MANUFACTURE", &room.id, "outputSolutionCnt"])
            .unwrap_or(0)
            .max(0)
            .saturating_mul(formula.count.max(0));
        top.exp = top.exp.saturating_add(
            count.saturating_mul(*model.exp_items.get(&formula.item_id).unwrap_or(&0)),
        );
        if formula.item_id == GOLD_BAR {
            top.bars = top.bars.saturating_add(count);
        }
    }
}

pub(super) struct Production<'a> {
    plan: &'a CeilingPlan<'a>,
    opening_bars: i64,
    opening_exp: i64,
    bars: i64,
    exp: i64,
    joint: i128,
    trade: TradeBudget,
    quantum: i64,
    pairs: Option<RefCell<PairEvidence>>,
    qualified_stock: Cell<Option<i64>>,
}

impl CeilingPlan<'_> {
    pub(super) fn production(&self, top: &mut Node) -> Production<'_> {
        let rate = self.envelope.price;
        let (wl, we) = self.envelope.weights;
        let mut joint = wl
            * (i128::from(self.node.lmd)
                + i128::from(self.extra)
                + i128::from(top.bars.saturating_sub(self.keep)) * i128::from(rate))
            + we * i128::from(top.exp);
        let mut exp = 0_i64;
        let mut bars = 0_i64;
        for factory in &self.envelope.factories {
            let (gold, xp) = factory.limit(&mut top.state, self.visits, self.model.input_capacity);
            // 每次上线每站至多领取一种配方，固定配方还受队列余量限制。
            joint = joint.saturating_add(
                (wl * i128::from(gold.saturating_mul(rate))).max(we * i128::from(xp)),
            );
            exp = exp.saturating_add(xp);
            bars = bars.saturating_add(gold);
        }
        let trade = self.trade_budget(&mut top.state);
        // 每帧只缓存与排班后缀无关的配方排名。
        let pairs = (self.report || self.opening_actions.is_none())
            .then(|| RefCell::new(PairEvidence::default()));
        Production {
            plan: self,
            opening_bars: top.bars,
            opening_exp: top.exp,
            bars,
            exp,
            joint,
            trade,
            pairs,
            quantum: self.envelope.experience_quantum(self.model),
            qualified_stock: Cell::new(None),
        }
    }
}

// 二分依赖松弛收益的单调性，实际交单不具备这一保证。
fn minimum_gold(mut high: i64, sufficient: impl Fn(i64) -> bool) -> i64 {
    let mut low = 0;
    while low < high {
        let mid = low + (high - low) / 2;
        if sufficient(mid) {
            high = mid;
        } else {
            low = mid + 1;
        }
    }
    low
}

impl Production<'_> {
    fn lmd(&self, stock: i64, batches: bool) -> i64 {
        self.plan.node.lmd.saturating_add(self.trade.cash(self.plan, stock, batches))
    }

    pub(super) fn rank_pair(&self, gold: i64, xp: i64, lane: work::PairLane) -> Option<Rank> {
        let plan = self.plan;
        let stock = self.opening_bars.saturating_add(gold.min(self.bars));
        let lmd = self.lmd(stock, true);
        let xp = round_experience_upper(self.opening_exp.saturating_add(xp.min(self.exp)), self.quantum);
        if stock < plan.keep || lmd < plan.model.options.min_lmd || xp < plan.model.options.min_exp {
            return None;
        }
        // 满足硬性目标的最大总库存仅作独立上界，不参与排名或现金区间计算。
        if matches!(lane, work::PairLane::Work) {
            self.qualified_stock.set(self.qualified_stock.get().max(Some(stock)));
        }
        if let Some(pairs) = &self.pairs {
            let mut pairs = pairs.borrow_mut();
            let bucket = match lane {
                work::PairLane::Work => &mut pairs.work,
                work::PairLane::Recipe(mask) => pairs.recipe_masks.entry(mask).or_default(),
            };
            keep_best_cash(bucket, xp, lmd);
        }
        let least = minimum_gold(stock.saturating_sub(plan.keep), |spent| {
            self.lmd(plan.keep.saturating_add(spent), true) >= lmd
        });
        Some(plan.model.terminal_rank(
            lmd, xp, plan.node.drones, plan.node.changes, stock.saturating_sub(least),
        ))
    }

    pub(super) fn hard_target(&self) -> Option<work::ProductionTarget> {
        let plan = self.plan;
        let options = plan.model.options;
        let target_window = plan.shifts.len() == 1 || (plan.report && plan.shifts.len() == 2);
        if plan.opening_actions.is_some() || !target_window {
            return None;
        }
        if options.min_lmd <= plan.node.lmd && options.min_exp <= self.opening_exp
            && plan.keep <= self.opening_bars
        {
            return None;
        }
        let gold_ok = |extra: i64| {
            let stock = self.opening_bars.saturating_add(extra);
            stock >= plan.keep && self.lmd(stock, true) >= options.min_lmd
        };
        let last = self.bars.max(0);
        if !gold_ok(last) {
            return None;
        }
        Some(work::ProductionTarget {
            gold: minimum_gold(last, gold_ok),
            experience: options.min_exp.saturating_sub(self.opening_exp).max(0),
        })
    }

    fn capacity_report(&self) -> Value {
        let (wl, we) = self.plan.envelope.weights;
        let stock = self.opening_bars.saturating_add(self.bars);
        let lmd = self.lmd(stock, false);
        let xp = self.opening_exp.saturating_add(self.exp);
        let objective = (wl * i128::from(lmd) + we * i128::from(xp)).min(self.joint);
        json!({"objective":objective,"lmd":lmd,"exp":xp,"goldBars":stock})
    }

    pub(super) fn finish(self, mut top: Node, output: Option<work::Output>) -> Ceiling {
        let plan = self.plan;
        let capacity = (output.is_some() && plan.report).then(|| self.capacity_report());
        let (exp, bars) = match &output {
            Some(work) => (self.exp.min(work.exp), self.bars.min(work.bars)),
            None => (self.exp, self.bars),
        };
        top.exp = round_experience_upper(top.exp.saturating_add(exp), self.quantum);
        top.bars = top.bars.saturating_add(bars);
        top.lmd = self.lmd(top.bars, output.is_some());
        let mut ceiling = Ceiling::from_node(plan.model, top);
        ceiling.rank.0 = ceiling.rank.0.min(self.joint);
        ceiling.capacity = capacity;
        ceiling.opening_trade_premium_reduction = self.trade.opening_reduction;
        ceiling.terminal_trade_premium_reduction = self.trade.terminal_reduction;

        let Some(output) = output else { return ceiling };
        ceiling.station_frontier = output.station_frontier;
        ceiling.product_frontier_size = output.product_frontier_size;
        ceiling.recipe_cases = output.recipe_cases;
        ceiling.possible = output.rank.is_some();
        if let Some(coupled) = output.rank {
            ceiling.rank = ceiling.rank.min(coupled);
        }
        if let Some(pairs) = self.pairs {
            pairs.into_inner().tighten(plan, self.quantum, &mut ceiling);
        }
        if plan.opening_actions.is_none() {
            ceiling.qualified_gold_upper = self.qualified_stock.get()
                .map_or(ceiling.top.bars, |stock| stock.min(ceiling.top.bars));
        }
        ceiling
    }
}

impl PairEvidence {
    fn tighten(self, plan: &CeilingPlan<'_>, quantum: i64, ceiling: &mut Ceiling) {
        let floor = plan.model.options.min_exp;
        let best_band = |bands: &[CashBand]| bands.iter().filter_map(|band| {
            let exp = round_experience_upper(band.max_exp, quantum);
            (exp >= band.min_exp).then(|| plan.model.terminal_rank(
                band.lmd_upper, exp, plan.node.drones, plan.node.changes, ceiling.top.bars,
            ))
        }).max();
        if let Some(cases) = ceiling.recipe_cases.as_mut() {
            for (&mask, lane) in &self.recipe_masks {
                if let Some((prior, tightened)) = cases.ranks.get(mask).copied().flatten()
                    .zip(cash_bands(&self.work, Some(lane), floor).and_then(|bands| best_band(&bands)))
                {
                    cases.ranks[mask] = Some(prior.min(tightened));
                }
            }
            if let Some(tightened) = cases.ranks.iter().flatten().max().copied() {
                ceiling.rank = ceiling.rank.min(tightened);
            }
        }
        let (wl, we) = plan.envelope.weights;
        if plan.report || (plan.shifts.len() == 1 && plan.opening_actions.is_none() && wl > 0 && we > 0) {
            let mut recipes = BTreeMap::new();
            for lane in self.recipe_masks.into_values() {
                for (xp, lmd) in lane {
                    keep_best_cash(&mut recipes, xp, lmd);
                }
            }
            ceiling.cash_bands = cash_bands(
                &self.work, ceiling.recipe_cases.as_ref().map(|_| &recipes), floor,
            );
            if let Some(banded) = ceiling.cash_bands.as_deref().and_then(best_band) {
                ceiling.rank = ceiling.rank.min(banded);
            }
        }
    }
}
