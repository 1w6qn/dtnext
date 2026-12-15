//! 按访问班次扩展并筛选排班候选，原排班同时作为比较基线。

use anyhow::Result;
use std::collections::BTreeSet;

use super::{
    Action, Model, Node, Shift,
    candidates::{Candidates, Rank, trim_orundum},
};

struct Seed {
    plan: Vec<Action>,
    priority: (bool, i64, Rank),
    gaps: [i64; 4],
    outcome: (i64, i64, i64, i64),
}

// 只对未达标的部分计进度，达标后按主目标择优。
struct Milestone {
    value: fn(&Node) -> i64,
    target: i64,
    best: Option<Node>,
}

impl Milestone {
    fn new(value: fn(&Node) -> i64, target: i64) -> Self {
        Self {
            value,
            target,
            best: None,
        }
    }

    fn consider(&mut self, node: &Node, model: &Model<'_>) {
        let key = |n: &Node| ((self.value)(n).min(self.target), model.rank(n, false));
        if self.best.as_ref().is_none_or(|old| key(node) > key(old)) {
            self.best = Some(node.fork());
        }
    }
}

pub(super) struct SearchResult {
    pub(super) baseline: Node,
    pub(super) best: Node,
    pub(super) evaluated: usize,
}

pub(super) fn run(
    model: &mut Model<'_>,
    mut baseline: Node,
    shifts: &[Shift],
    finish: i64,
    budget: i64,
) -> Result<SearchResult> {
    let options = model.options;
    let mut frontier = vec![baseline.fork()];
    let mut evaluated = 0;
    let last_visit = shifts.iter().rev().find(|s| s.visit_at_end).map(|s| s.end);
    let goal = options.end_gold_reserve.unwrap_or(0).max(model.reserve);
    for (i, &period) in shifts.iter().enumerate() {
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
        // 同时跟踪提前达标和按时间进度达标的路线，避免两个极端挤掉混产方案。
        let mut milestones = Vec::new();
        if protect {
            milestones.push(Milestone::new(|n| n.bars, goal));
        }
        if !terminal {
            // 本班换人虽能提产，却可能提前耗尽下一班的主力心情。
            if period.can_plan() && options.change_staff {
                milestones.push(Milestone::new(|n| i64::from(n.steps.kept_staff()), 1));
            }
            let elapsed = i128::from(end - shifts[0].start);
            let horizon = i128::from(last_visit.unwrap_or(finish) - shifts[0].start);
            let mut track = |value: fn(&Node) -> i64, target: i64| {
                if target > 0 {
                    milestones.push(Milestone::new(value, target));
                    let pace = ((i128::from(target) * elapsed + horizon - 1) / horizon) as i64;
                    if pace < target {
                        milestones.push(Milestone::new(value, pace));
                    }
                }
            };
            track(|n| n.lmd, options.min_lmd);
            track(|n| n.exp, options.min_exp);
        }
        for floor in std::iter::once(ordinary).chain(protect.then_some(goal)) {
            model.delivery_floor = floor;
            let mut keep = |child: Node| {
                for milestone in &mut milestones {
                    milestone.consider(&child, model);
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
                        model.search_shift(
                            parent,
                            period,
                            &mut evaluated,
                            mode,
                            terminal,
                            &mut keep,
                        )?;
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
        if let Some(o) = options.orundum.as_ref().filter(|_| !terminal) {
            trim_orundum(&mut candidates, model, o.min);
        }
        for node in milestones.into_iter().filter_map(|m| m.best) {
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
    // 精修只决定下一轮从哪里继续；已评估的方案全部进入跨班筛选。
    fn search_shift(
        &self,
        parent: &mut Node,
        shift: Shift,
        evaluated: &mut usize,
        orundum_active: Option<bool>,
        terminal: bool,
        mut keep: impl FnMut(Node),
    ) -> Result<()> {
        let options = self.options;
        let budget = if options.drain_natural_drones {
            i64::MAX
        } else {
            options.max_drones
        };
        let mut seen = BTreeSet::new();
        let mut plans = self.actions(&mut parent.state, options.branches);
        for round in 0..=options.refine_rounds {
            let mut seeds = Vec::new();
            for plan in plans {
                if !seen.insert(plan.clone()) {
                    continue;
                }
                *evaluated += 1;
                let Some(node) =
                    self.evaluate(parent, &plan, shift, budget, true, orundum_active)?
                else {
                    continue;
                };
                if round < options.refine_rounds && !plan.is_empty() {
                    let progress = options
                        .orundum
                        .as_ref()
                        .filter(|_| orundum_active == Some(true))
                        .map_or(0, |o| node.orundum.min(o.min));
                    let deficits = self
                        .targets(&node)
                        .map(|(_, goal, got)| goal.saturating_sub(got).max(0));
                    let priority = (
                        !terminal || deficits == [0; 4],
                        progress,
                        self.rank(&node, terminal),
                    );
                    seeds.push(Seed {
                        plan,
                        priority,
                        gaps: deficits,
                        outcome: (node.lmd, node.exp, node.bars, node.orundum),
                    });
                }
                keep(node);
            }
            if seeds.is_empty() {
                break;
            }
            // 每轮仅扩展新前缀，同一收益组合先取一个，保留接近达标的路线。
            seeds.sort_by_key(|s| std::cmp::Reverse(s.priority));
            let round_budget = (2 * options.branches).min(96);
            let width = options.beam.clamp(2, 6).min(seeds.len()).min(round_budget);
            let mut selected = vec![0];
            let closest = (0..seeds.len())
                .min_by_key(|&i| {
                    let gaps = seeds[i].gaps;
                    (gaps.iter().filter(|&&v| v > 0).count(), gaps)
                })
                .unwrap();
            if closest != 0 {
                selected.push(closest);
            }
            let mut outcomes: BTreeSet<_> = selected.iter().map(|&i| seeds[i].outcome).collect();
            for i in 1..seeds.len() {
                if selected.len() >= width {
                    break;
                }
                if outcomes.insert(seeds[i].outcome) {
                    selected.push(i);
                }
            }
            for i in 1..seeds.len() {
                if selected.len() >= width {
                    break;
                }
                if !selected.contains(&i) {
                    selected.push(i);
                }
            }
            plans = Vec::new();
            for i in selected {
                let prefix = &seeds[i].plan;
                let mut start_state = parent.state.fork();
                if self
                    .apply_actions(&mut start_state, prefix, shift.start)?
                    .is_none()
                {
                    continue;
                }
                // 同一次上线不在同一制造站来回切配方。先过滤再分配额度，给换人留出位置。
                let changed = |slot: &String| {
                    prefix
                        .iter()
                        .any(|a| matches!(a, Action::Formula(id, ..) if id == slot))
                };
                for extra in self
                    .actions(&mut start_state, options.branches)
                    .into_iter()
                    .filter(|extra| {
                        !extra.is_empty()
                            && !extra
                                .iter()
                                .any(|a| matches!(a, Action::Formula(id, ..) if changed(id)))
                    })
                    .take(round_budget / width)
                {
                    let mut combined = prefix.clone();
                    combined.extend(extra);
                    plans.push(combined);
                }
            }
        }
        Ok(())
    }
}
