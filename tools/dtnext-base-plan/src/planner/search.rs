//! 按访问班次扩展并筛选排班候选，原排班同时作为比较基线。

use anyhow::{bail, ensure, Result};
use std::collections::BTreeSet;

use super::{orundum, Model, Node, Options, Shift};

pub(super) struct SearchResult {
    pub(super) baseline: Node,
    pub(super) best: Node,
    pub(super) evaluated: usize,
}

pub(super) fn run(
    model: &Model<'_>,
    mut baseline: Node,
    shifts: Vec<Shift>,
    finish: i64,
    budget: i64,
) -> Result<SearchResult> {
    let options = model.options;
    let mut frontier = vec![baseline.fork()];
    let mut evaluated = 0;
    for (i, period) in shifts.into_iter().enumerate() {
        let shift = i + 1;
        let end = period.end;
        baseline = model
            .evaluate(&baseline, &[], period, 0, false, None)?
            .ok_or_else(|| {
                anyhow::anyhow!("existing assignment violates the opening gold reserve")
            })?;
        let mut candidates = Vec::new();
        let modes: &[Option<bool>] = if options.orundum.is_some() {
            &[Some(false), Some(true)]
        } else {
            &[None]
        };
        for mut parent in frontier {
            if !period.can_plan() {
                evaluated += 1;
                if let Some(child) = model.evaluate(&parent, &[], period, budget, true, None)? {
                    candidates.push(child);
                }
            } else if options.refine_rounds == 0 {
                let actions = model.actions(&mut parent.state, options.branches);
                for &mode in modes {
                    for plan in &actions {
                        evaluated += 1;
                        if let Some(child) =
                            model.evaluate(&parent, plan, period, budget, true, mode)?
                        {
                            candidates.push(child);
                        }
                    }
                }
            } else {
                for &mode in modes {
                    candidates.extend(model.search_shift(
                        parent.fork(),
                        period,
                        options,
                        &mut evaluated,
                        mode,
                    )?);
                }
            }
        }
        // 与强制配方冲突的原始排班只作对照，不能返回为规划结果。
        if (!options.drain_natural_drones || candidates.is_empty())
            && options.orundum.is_none()
            && !model.rooms.iter().any(|r| r.production.mandatory.is_some())
        {
            candidates.push(baseline.fork());
        }
        ensure!(
            !candidates.is_empty(),
            "no feasible plan found at shift {shift}: no candidate satisfies the operating constraints (including any material budget); check the configuration or increase search width"
        );
        if end == finish {
            let goal = options.orundum.as_ref().map_or(0, |o| o.min);
            let gold = options.end_gold_reserve.unwrap_or(0);
            let gaps = |n: &Node| {
                [
                    ("orundum", goal, n.orundum),
                    ("net LMD", options.min_lmd, n.lmd),
                    ("EXP", options.min_exp, n.exp),
                    ("ending gold bars", gold, n.bars),
                ]
            };
            let meets_targets = |n: &Node| gaps(n).iter().all(|(_, target, got)| got >= target);
            if !candidates.iter().any(meets_targets) {
                // 只展示同一候选的缺口，不将不同候选的各项最高值拼成一个方案。
                let closest = candidates
                    .iter()
                    .min_by_key(|n| {
                        let values = gaps(n);
                        let missing = values
                            .iter()
                            .filter(|(_, target, got)| got < target)
                            .count();
                        let [jade, lmd, exp, bars] =
                            values.map(|(_, target, got)| target.saturating_sub(got).max(0));
                        (
                            missing,
                            jade,
                            lmd,
                            exp,
                            bars,
                            std::cmp::Reverse(model.rank(n, true)),
                        )
                    })
                    .expect("non-empty candidate list");
                let deficits = gaps(closest)
                    .into_iter()
                    .filter(|(_, target, got)| got < target)
                    .map(|(name, target, got)| {
                        format!(
                            "{name} {got}/{target} (short by {})",
                            target.saturating_sub(got)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("; ");
                bail!(
                    "no feasible plan found at shift {shift}; closest sampled candidate: {deficits}. This does not prove infeasibility"
                );
            }
            candidates.retain(meets_targets);
        }
        candidates.sort_by_key(|n| std::cmp::Reverse(model.rank(n, end == finish)));
        let mut seen = BTreeSet::new();
        candidates.retain(|node| {
            seen.insert(
                node.steps
                    .iter()
                    .map(|step| {
                        (
                            step["actionsAtStart"].to_string(),
                            step["operationsAtEnd"].to_string(),
                        )
                    })
                    .collect::<Vec<_>>(),
            )
        });
        if let Some(o) = &options.orundum {
            if end < finish {
                orundum::retain_frontier(&mut candidates, options.beam, o.min, model);
            } else {
                candidates.truncate(options.beam);
            }
        } else {
            candidates.truncate(options.beam);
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
            let mut next = Vec::new();
            for plan in plans {
                if !seen.insert(plan.clone()) {
                    continue;
                }
                *evaluated += 1;
                if let Some(scored) =
                    self.evaluate(&parent, &plan, shift, budget, true, orundum_active)?
                {
                    next.push((plan, scored));
                }
            }
            if next.is_empty() {
                break;
            }
            finalists.extend(next);
            finalists.sort_by_key(|(_, node)| {
                let progress = self
                    .options
                    .orundum
                    .as_ref()
                    .filter(|_| orundum_active == Some(true))
                    .map_or(0, |o| node.orundum.min(o.min));
                (
                    std::cmp::Reverse(progress),
                    std::cmp::Reverse(self.rank(node, true)),
                )
            });
            finalists.truncate(options.beam.max(3));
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
