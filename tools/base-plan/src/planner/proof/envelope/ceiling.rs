use super::*;

#[derive(Default)]
pub(super) struct PairEvidence {
    pub(super) work: BTreeMap<i64, i64>,
    pub(super) recipe_masks: BTreeMap<usize, BTreeMap<i64, i64>>,
}

/// 只能用主目标仍能打平的区间估算经验上限，避免用无效区间抵扣溢价需求。
pub(super) fn highest_experience_for_primary(
    bands: &[CashBand], weights: (i128, i128), incumbent: i128, quantum: i64,
) -> Option<i64> {
    let (wl, we) = weights;
    if wl <= 0 || we <= 0 { return None; }
    let mut best = None;
    for band in bands {
        let experience = round_experience_upper(band.max_exp, quantum);
        if experience < band.min_exp { continue; }
        let score = wl.checked_mul(i128::from(band.lmd_upper))?
            .checked_add(we.checked_mul(i128::from(experience))?)?;
        if score >= incumbent { best = best.max(Some(experience)); }
    }
    best
}

pub(super) fn keep_best_cash(lane: &mut BTreeMap<i64, i64>, xp: i64, lmd: i64) {
    lane.entry(xp).and_modify(|v| *v = (*v).max(lmd)).or_insert(lmd);
}

pub(in super::super) struct Ceiling {
    pub(in super::super) top: Node,
    pub(in super::super) rank: candidates::Rank,
    pub(in super::super) capacity: Option<Value>,
    pub(in super::super) possible: bool,
    pub(in super::super) station_frontier: bool,
    pub(in super::super) product_frontier_size: Option<usize>,
    pub(in super::super) recipe_cases: Option<work::RecipeCases>,
    pub(in super::super) cash_bands: Option<Vec<CashBand>>,
    pub(in super::super) qualified_gold_upper: i64,
    pub(in super::super) opening_trade_premium_reduction: i64,
    pub(in super::super) terminal_trade_premium_reduction: i64,
}

impl Ceiling {
    pub(super) fn from_node(model: &Model<'_>, top: Node) -> Self {
        Self {
            rank: model.rank(&top, true),
            qualified_gold_upper: top.bars,
            opening_trade_premium_reduction: 0,
            terminal_trade_premium_reduction: 0,
            capacity: None,
            possible: true,
            station_frontier: false,
            product_frontier_size: None,
            recipe_cases: None,
            cash_bands: None,
            top,
        }
    }
}

pub(super) struct CeilingPlan<'a> {
    pub(super) envelope: &'a Envelope,
    pub(super) model: &'a Model<'a>,
    pub(super) node: &'a Node,
    pub(super) visits: i64,
    pub(super) shifts: &'a [Shift],
    pub(super) seconds: i64,
    pub(super) report: bool,
    pub(super) opening_actions: Option<work::OpeningConstraint<'a>>,
    pub(super) keep: i64,
    pub(super) extra: i64,
}

impl Envelope {
    pub(in super::super) fn ceiling(
        &self,
        model: &Model<'_>,
        node: &Node,
        visits: i64,
        shifts: &[Shift],
        seconds: i64,
        report: bool,
        opening_actions: Option<work::OpeningConstraint<'_>>,
    ) -> Ceiling {
        self.ceiling_against(model, node, visits, shifts, seconds, report, opening_actions, None)
    }

    pub(in super::super) fn ceiling_against(
        &self, model: &Model<'_>, node: &Node, visits: i64, shifts: &[Shift],
        seconds: i64, report: bool, opening_actions: Option<work::OpeningConstraint<'_>>,
        comparison: Option<candidates::Rank>,
    ) -> Ceiling {
        let mut top = node.fork();
        if visits == 0 {
            return Ceiling::from_node(model, top);
        }
        production::collect_completed(model, &mut top);
        let plan = CeilingPlan {
            envelope: self,
            model,
            node,
            visits,
            shifts,
            seconds,
            report,
            opening_actions,
            keep: model.reserve.max(model.options.end_gold_reserve.unwrap_or(0)),
            extra: self.premium.saturating_mul(visits).saturating_add(self.imported_premium),
        };
        let production = plan.production(&mut top);
        let hard_target = production.hard_target();
        let output = self.work.as_ref().and_then(|work| {
            work.output(
                model,
                &mut top.state,
                shifts,
                seconds,
                opening_actions,
                hard_target,
                comparison,
                |gold, xp, lane| production.rank_pair(gold, xp, lane),
            )
        });
        production.finish(top, output)
    }
}
