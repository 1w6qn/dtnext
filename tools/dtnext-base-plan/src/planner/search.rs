//! 按访问班次扩展并筛选排班候选，原排班同时作为比较基线。

use anyhow::Result;
use std::collections::{BTreeSet, HashSet};

use super::{Model, Node, Options, Shift, candidates::Candidates, orundum};

pub(super) struct SearchResult {
    pub(super) baseline: Node,
    pub(super) best: Node,
    pub(super) evaluated: usize,
}

pub(super) fn run(
    model: &mut Model<'_>,
    mut baseline: Node,
    shifts: Vec<Shift>,
    finish: i64,
    budget: i64,
) -> Result<SearchResult> {
    let options = model.options;
    let mut frontier = vec![baseline.fork()];
    let mut evaluated = 0;
    let last_visit = shifts.iter().rev().find(|s| s.visit_at_end).map(|s| s.end);
    let goal = options.end_gold_reserve.unwrap_or(0).max(model.reserve);
    for (i, period) in shifts.into_iter().enumerate() {
        let shift = i + 1;
        let end = period.end;
        // 末次上线后不再收货或交单；离线尾段不能用来补库存。
        let terminal = end == finish || last_visit == Some(end);
        model.delivery_floor = model.reserve;
        baseline = model
            .evaluate(&baseline, &[], period, 0, false, None)?
            .ok_or_else(|| {
                anyhow::anyhow!("existing assignment violates the opening gold reserve")
            })?;
        let mut candidates = Candidates::new();
        let modes: &[Option<bool>] = if options.orundum.is_some() {
            &[Some(false), Some(true)]
        } else {
            &[None]
        };
        // 允许先交单再补产，同时保留一条暂缓交单的路线，避免被高现金候选挤掉。
        let protect = !terminal && period.visit_at_end && goal > model.reserve;
        let ordinary = if terminal { goal } else { model.reserve };
        let mut protected: Option<Node> = None;
        for floor in std::iter::once(ordinary).chain(protect.then_some(goal)) {
            model.delivery_floor = floor;
            let mut keep = |child: Node| {
                if protect {
                    let key = |n: &Node| (n.bars.min(goal), model.rank(n, false));
                    if protected.as_ref().is_none_or(|old| key(&child) > key(old)) {
                        protected = Some(child.fork());
                    }
                }
                candidates.push(child, model, terminal);
            };
            for parent in &mut frontier {
                if !period.can_plan() {
                    evaluated += 1;
                    if let Some(child) = model.evaluate(parent, &[], period, budget, true, None)? {
                        keep(child);
                    }
                } else if options.refine_rounds == 0 {
                    let actions = model.actions(&mut parent.state, options.branches);
                    for &mode in modes {
                        for plan in &actions {
                            evaluated += 1;
                            if let Some(child) =
                                model.evaluate(parent, plan, period, budget, true, mode)?
                            {
                                keep(child);
                            }
                        }
                    }
                } else {
                    for &mode in modes {
                        for child in model.search_shift(
                            parent.fork(),
                            period,
                            options,
                            &mut evaluated,
                            mode,
                            terminal,
                        )? {
                            keep(child);
                        }
                    }
                }
            }
        }
        // 与强制配方冲突的原始排班只作对照，不能返回为规划结果。
        if (!options.drain_natural_drones || candidates.is_empty())
            && options.orundum.is_none()
            && !model.rooms.iter().any(|r| r.production.mandatory.is_some())
        {
            candidates.push(baseline.fork(), model, terminal);
        }
        let mut candidates = candidates.finish(shift)?;
        if options.orundum.is_some() && !terminal {
            candidates.sort_by_key(|n| std::cmp::Reverse(model.rank(n, false)));
            let mut seen = HashSet::new();
            candidates.retain(|node| seen.insert(node.steps.clone()));
        }
        if let Some(o) = &options.orundum {
            if !terminal {
                orundum::retain_frontier(&mut candidates, options.beam, o.min, model);
            } else {
                candidates.truncate(options.beam);
            }
        } else {
            candidates.truncate(options.beam);
        }
        if let Some(node) = protected {
            if !candidates.iter().any(|n| n.steps.same_actions(&node.steps)) {
                candidates.push(node);
            }
        }
        frontier = candidates;
    }
    let best = frontier
        .into_iter()
        .next()
        .expect("search retains a feasible candidate");
    Ok(SearchResult {
        baseline,
        best,
        evaluated,
    })
}

impl Model<'_> {
    // 在一个班次开始前组合多个房间的改动；候选仍从同一份班初存档重新执行。
    fn search_shift(
        &self,
        mut parent: Node,
        shift: Shift,
        options: &Options,
        evaluated: &mut usize,
        orundum_active: Option<bool>,
        terminal: bool,
    ) -> Result<Vec<Node>> {
        let budget = if options.drain_natural_drones {
            i64::MAX
        } else {
            options.max_drones
        };
        let mut seen = BTreeSet::new();
        let mut plans = self.actions(&mut parent.state, options.branches);
        let mut finalists = Vec::new();
        for round in 0..=options.refine_rounds {
            let mut found = false;
            for plan in plans {
                if !seen.insert(plan.clone()) {
                    continue;
                }
                *evaluated += 1;
                if let Some(scored) =
                    self.evaluate(&parent, &plan, shift, budget, true, orundum_active)?
                {
                    found = true;
                    let key = |node: &Node| {
                        let progress = self
                            .options
                            .orundum
                            .as_ref()
                            .filter(|_| orundum_active == Some(true))
                            .map_or(0, |o| node.orundum.min(o.min));
                        (
                            terminal
                                && self
                                    .targets(node)
                                    .iter()
                                    .any(|(_, target, got)| got < target),
                            std::cmp::Reverse(progress),
                            std::cmp::Reverse(self.rank(node, true)),
                        )
                    };
                    let score = key(&scored);
                    let at = finalists.partition_point(|(_, node)| key(node) <= score);
                    let limit = options.beam.max(3);
                    if at < limit {
                        finalists.insert(at, (plan, scored));
                        finalists.truncate(limit);
                    }
                }
            }
            if !found {
                break;
            }
            if round == options.refine_rounds {
                break;
            }
            plans = Vec::new();
            for (prefix, _) in finalists.iter().take(3) {
                let mut start_state = parent.state.fork();
                if self
                    .apply_actions(&mut start_state, prefix, shift.start)?
                    .is_none()
                {
                    continue;
                }
                for extra in self.actions(&mut start_state, options.branches.min(32)) {
                    if extra.is_empty() {
                        continue;
                    }
                    let mut combined = prefix.clone();
                    combined.extend(extra);
                    plans.push(combined);
                }
            }
        }
        Ok(finalists.into_iter().map(|(_, node)| node).collect())
    }
}
