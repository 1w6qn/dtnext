mod candidates {
    use super::{Model, Node, orundum};
    use anyhow::{Result, bail, ensure};
    use std::cmp::Reverse;
    use std::collections::HashSet;

    pub(super) type Rank = (i128, i64, i64, i64, i128, i64, i128);
    type ClosestRank = (usize, i64, i64, i64, i64, Reverse<Rank>);
    impl Model<'_> {
        pub(super) fn meets_targets(&self, node: &Node) -> bool {
            self.targets(node).iter().all(|(_, goal, got)| got >= goal)
        }

        pub(super) fn targets(&self, node: &Node) -> [(&'static str, i64, i64); 4] {
            let options = self.options;
            [
                (
                    "orundum",
                    options.orundum.as_ref().map_or(0, |o| o.min),
                    node.orundum,
                ),
                ("net LMD", options.min_lmd, node.lmd),
                ("EXP", options.min_exp, node.exp),
                (
                    "ending gold bars",
                    options.end_gold_reserve.unwrap_or(0),
                    node.bars,
                ),
            ]
        }
    }

    pub(super) struct Candidates {
        nodes: Vec<Node>,
        seen_feasible: bool,
        closest: Option<(ClosestRank, [(&'static str, i64, i64); 4])>,
    }
    impl Candidates {
        pub(super) fn new() -> Self {
            Self {
                nodes: Vec::new(),
                seen_feasible: false,
                closest: None,
            }
        }
        pub(super) fn has_feasible_evaluation(&self) -> bool {
            self.seen_feasible
        }

        pub(super) fn push(&mut self, node: Node, model: &Model<'_>, terminal: bool) {
            self.seen_feasible = true;
            let options = model.options;
            if terminal {
                let gaps = model.targets(&node);
                if !gaps.iter().all(|(_, target, got)| got >= target) {
                    let missing = gaps.iter().filter(|(_, target, got)| got < target).count();
                    let [jade, lmd, exp, bars] =
                        gaps.map(|(_, target, got)| target.saturating_sub(got).max(0));
                    let rank = (
                        missing,
                        jade,
                        lmd,
                        exp,
                        bars,
                        Reverse(model.rank(&node, true)),
                    );
                    if self.closest.as_ref().is_none_or(|(old, _)| rank < *old) {
                        self.closest = Some((rank, gaps));
                    }
                    return;
                }
            }
            // 每个分组只需保留前 beam 名，分批合并避免精修时持有所有分支的存档。
            if let Some(goal) = options.orundum.as_ref().filter(|_| !terminal) {
                self.nodes.push(node);
                if self.nodes.len() >= 8 * options.beam {
                    trim_orundum(&mut self.nodes, model, goal.min);
                }
                return;
            }
            let rank = model.rank(&node, terminal);
            if let Some(index) = self.nodes.iter().position(|old| old.steps == node.steps) {
                if model.rank(&self.nodes[index], terminal) >= rank {
                    return;
                }
                self.nodes.remove(index);
            }
            let after_ties = self
                .nodes
                .partition_point(|old| model.rank(old, terminal) >= rank);
            // 同收支的排班可能有不同心情和在制进度。
            let diversify = !terminal
                && (options.min_exp > 0
                    || options.min_lmd > 0
                    || options
                        .end_gold_reserve
                        .is_some_and(|goal| goal > model.reserve));
            if !diversify && after_ties >= options.beam {
                return;
            }
            self.nodes.insert(after_ties, node);
            if self.nodes.len() <= options.beam {
                return;
            }
            let mut discard = options.beam;
            if diversify {
                let protected_count = options.beam.div_ceil(2);
                for i in (protected_count..=options.beam).rev() {
                    let outcome = |n: &Node| (n.lmd, n.exp, n.bars, n.drones);
                    if self.nodes[..i]
                        .iter()
                        .any(|n| outcome(n) == outcome(&self.nodes[i]))
                    {
                        discard = i;
                        break;
                    }
                }
            }
            self.nodes.remove(discard);
        }

        pub(super) fn finish(self, shift: usize) -> Result<Vec<Node>> {
            ensure!(
                self.seen_feasible,
                "no feasible plan found at shift {shift}: no candidate satisfies the operating constraints (including any material budget); check the configuration or increase search width"
            );
            if self.nodes.is_empty() {
                let (_, gaps) = self
                    .closest
                    .expect("feasible candidates failed final targets");
                let deficits = gaps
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
            Ok(self.nodes)
        }
    }

    pub(super) fn trim_orundum(nodes: &mut Vec<Node>, model: &Model<'_>, goal: i64) {
        nodes.sort_by_key(|n| Reverse(model.rank(n, false)));
        let mut seen = HashSet::new();
        nodes.retain(|n| seen.insert(n.steps.clone()));
        orundum::retain_frontier(nodes, model.options.beam, goal, model);
    }
}

mod schedule {
    //! 固定上线间隔与按本地星期安排上线。计划起终点不自动视为上线。

    use super::*;

    const HOUR: i64 = 3600;
    const DAY: i128 = 24 * HOUR as i128;

    #[derive(Clone, Debug, Deserialize, Serialize)]
    #[serde(untagged)]
    pub enum VisitSchedule {
        Interval(VisitInterval),
        Weekly(WeeklyVisits),
        Explicit(ExplicitVisits),
    }

    #[derive(Clone, Debug, Deserialize, Serialize)]
    #[serde(deny_unknown_fields)]
    pub struct VisitInterval {
        pub interval_hours: i64,
    }

    #[derive(Clone, Debug, Deserialize, Serialize)]
    #[serde(deny_unknown_fields)]
    pub struct WeeklyVisits {
        pub weekdays: BTreeSet<Weekday>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub time: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pub times: Vec<String>,
        pub utc_offset_minutes: i16,
    }

    #[derive(Clone, Debug, Deserialize, Serialize)]
    #[serde(deny_unknown_fields)]
    pub struct ExplicitVisits {
        pub timestamps: Vec<i64>,
    }

    #[derive(Clone, Copy, Debug, Deserialize, Serialize, Eq, Ord, PartialEq, PartialOrd)]
    #[serde(rename_all = "snake_case")]
    pub enum Weekday {
        Mon,
        Tue,
        Wed,
        Thu,
        Fri,
        Sat,
        Sun,
    }

    impl WeeklyVisits {
        fn timepoints(&self) -> Result<BTreeSet<i128>> {
            ensure!(
                !self.weekdays.is_empty(),
                "visit_schedule.weekdays cannot be empty"
            );
            ensure!(
                (-720..=840).contains(&self.utc_offset_minutes),
                "visit_schedule.utc_offset_minutes must be between -720 and 840",
            );
            let parse = |unit: &str| {
                (unit.len() == 2 && unit.bytes().all(|b| b.is_ascii_digit()))
                    .then(|| unit.parse::<u32>().ok())
                    .flatten()
            };
            ensure!(
                self.time.is_some() == self.times.is_empty(),
                "visit_schedule needs exactly one of time or times"
            );
            ensure!(
                self.times.len() <= 8,
                "visit_schedule supports at most 8 times on a selected day"
            );
            let mut times = BTreeSet::new();
            for text in self.time.iter().chain(&self.times) {
                let second = text
                    .split_once(':')
                    .and_then(|(h, m)| {
                        let (h, m) = (parse(h)?, parse(m)?);
                        (h < 24 && m < 60).then_some(i128::from(h) * 3600 + i128::from(m) * 60)
                    })
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "visit_schedule time {text:?} must be HH:MM (00:00 to 23:59)"
                        )
                    })?;
                ensure!(
                    times.insert(second),
                    "duplicate visit_schedule time: {text}"
                );
            }
            Ok(times)
        }

        fn timestamps(&self, times: &BTreeSet<i128>, start: i64, finish: i64) -> Vec<i64> {
            let offset = i128::from(self.utc_offset_minutes) * 60;
            let (first, last) = (i128::from(start), i128::from(finish));
            let first_day = (first + offset).div_euclid(DAY);
            let last_day = (last + offset).div_euclid(DAY);
            (first_day..=last_day)
                // 1970-01-01 是星期四；以星期一为 0。
                .filter(|d| {
                    self.weekdays
                        .iter()
                        .any(|&w| (d + 3).rem_euclid(7) == w as i128)
                })
                .flat_map(|d| times.iter().map(move |&time| d * DAY + time - offset))
                .filter(|t| (first..=last).contains(t))
                .map(|t| t as i64)
                .collect()
        }
    }

    #[derive(Clone, Copy, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub(super) struct Shift {
        #[serde(rename = "from")]
        pub start: i64,
        #[serde(rename = "through")]
        pub end: i64,
        pub visit_at_start: bool,
        pub visit_at_end: bool,
    }

    impl Shift {
        pub fn can_plan(self) -> bool {
            // 最后一次上线之后只观察自然推进，不为了区间外的生产重新排班。
            self.visit_at_start && self.visit_at_end
        }
    }

    pub(crate) enum Schedule<'a> {
        Pattern(&'a [i64]),
        Interval(i64),
        Weekly(&'a WeeklyVisits, BTreeSet<i128>),
        Explicit(&'a [i64]),
    }

    pub(super) fn validate(options: &Options) -> Result<Schedule<'_>> {
        let Some(calendar) = options.visit_schedule.as_ref() else {
            return Ok(Schedule::Pattern(if options.shift_pattern.is_empty() {
                std::slice::from_ref(&options.shift_hours)
            } else {
                &options.shift_pattern
            }));
        };
        ensure!(
            options.shift_pattern.is_empty(),
            "visit_schedule cannot be combined with shift_pattern"
        );
        match calendar {
            VisitSchedule::Interval(interval) => {
                ensure!(
                    (1..=168).contains(&interval.interval_hours),
                    "visit_schedule.interval_hours must be 1..=168"
                );
                Ok(Schedule::Interval(interval.interval_hours * HOUR))
            }
            VisitSchedule::Weekly(weekly) => Ok(Schedule::Weekly(weekly, weekly.timepoints()?)),
            VisitSchedule::Explicit(explicit) => {
                let dates = &explicit.timestamps;
                ensure!(
                    !dates.is_empty() && dates.len() <= 168,
                    "visit_schedule.timestamps needs 1..=168 explicit visits"
                );
                ensure!(
                    dates[0] > 0 && dates.windows(2).all(|a| a[0] < a[1]),
                    "visit_schedule.timestamps must be sorted, positive and distinct"
                );
                Ok(Schedule::Explicit(dates))
            }
        }
    }

    pub(super) fn shifts(calendar: Schedule<'_>, start: i64, finish: i64) -> Result<Vec<Shift>> {
        let visits = match calendar {
            Schedule::Pattern(hours) => {
                let mut result = Vec::new();
                let mut now = start;
                for &hours in hours.iter().cycle() {
                    if now >= finish {
                        break;
                    }
                    let end = now.saturating_add(hours * HOUR).min(finish);
                    result.push(Shift {
                        start: now,
                        end,
                        visit_at_start: true,
                        visit_at_end: true,
                    });
                    now = end;
                }
                return Ok(result);
            }
            Schedule::Interval(step) => (0..=((finish - start) / step))
                .map(|i| start + i * step)
                .collect(),
            Schedule::Weekly(weekly, times) => weekly.timestamps(&times, start, finish),
            Schedule::Explicit(dates) => {
                ensure!(
                    dates[0] >= start && dates[dates.len() - 1] <= finish,
                    "visit_schedule.timestamps must be within the planning period"
                );
                dates.to_vec()
            }
        };
        let mut points = BTreeMap::from([(start, false), (finish, false)]);
        points.extend(visits.into_iter().map(|t| (t, true)));
        let points: Vec<_> = points.into_iter().collect();
        Ok(points
            .windows(2)
            .map(|p| Shift {
                start: p[0].0,
                end: p[1].0,
                visit_at_start: p[0].1,
                visit_at_end: p[1].1,
            })
            .collect())
    }
}

mod search {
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
            let milestone_rank =
                |n: &Node| ((self.value)(n).min(self.target), model.rank(n, false));
            if self
                .best
                .as_ref()
                .is_none_or(|old| milestone_rank(node) > milestone_rank(old))
            {
                self.best = Some(node.fork());
            }
        }
    }

    struct Pool {
        candidates: Candidates,
        milestones: Vec<Milestone>,
    }

    impl Pool {
        fn offer(&mut self, child: Node, model: &Model<'_>, terminal: bool) {
            for milestone in &mut self.milestones {
                milestone.consider(&child, model);
            }
            self.candidates.push(child, model, terminal);
        }

        fn finish(self, model: &Model<'_>, shift: usize, terminal: bool) -> Result<Vec<Node>> {
            let mut candidates = self.candidates.finish(shift)?;
            if let Some(o) = model.options.orundum.as_ref().filter(|_| !terminal) {
                trim_orundum(&mut candidates, model, o.min);
            }
            for node in self.milestones.into_iter().filter_map(|m| m.best) {
                if !candidates.iter().any(|n| n.steps == node.steps) {
                    candidates.push(node);
                }
            }
            Ok(candidates)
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
        let mut default_count = 1;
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
            // 并行保留零精修的筛选结果。重合的父节点只推进一次，末次结算统一择优。
            let mut default_pool = (options.refine_rounds > 0 && !terminal && default_count > 0)
                .then(|| Pool {
                    candidates: Candidates::new(),
                    milestones: milestones
                        .iter()
                        .map(|m| Milestone::new(m.value, m.target))
                        .collect(),
                });
            let mut pool = Pool {
                candidates: Candidates::new(),
                milestones,
            };
            for floor in std::iter::once(ordinary).chain(protect.then_some(goal)) {
                model.delivery_floor = floor;
                for (index, parent) in frontier.iter_mut().enumerate() {
                    let mut keep = |child: Node, refined: bool| {
                        if !refined && index < default_count {
                            if let Some(base) = &mut default_pool {
                                base.offer(child.fork(), model, terminal);
                            }
                        }
                        pool.offer(child, model, terminal);
                    };
                    if !period.can_plan() {
                        evaluated += 1;
                        if let Some(child) =
                            model.evaluate(parent, &[], period, budget, true, None)?
                        {
                            keep(child, false);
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
            if options.orundum.is_none()
                && !model.rooms.iter().any(|r| r.production.mandatory.is_some())
            {
                for lane in std::iter::once(&mut pool).chain(default_pool.iter_mut()) {
                    if !options.drain_natural_drones || !lane.candidates.has_feasible_evaluation() {
                        lane.candidates.push(baseline.fork(), model, terminal);
                    }
                }
            }
            frontier = pool.finish(model, shift, terminal)?;
            if let Some(base) = default_pool {
                if !base.candidates.has_feasible_evaluation() {
                    default_count = 0;
                } else {
                    // 维持默认路线原有顺序，避免同分时改变下一班的截断位置。
                    let mut defaults = base.finish(model, shift, false)?;
                    default_count = defaults.len();
                    frontier.retain(|n| !defaults.iter().any(|d| d.steps == n.steps));
                    defaults.append(&mut frontier);
                    frontier = defaults;
                }
            }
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
        pub(super) fn pairing_budget(&self) -> usize {
            if self.options.max_staff_rooms_per_shift == Some(0)
                || !self.rooms.iter().any(|r| {
                    r.auto_assignment && matches!(r.kind.as_str(), "MANUFACTURE" | "TRADING")
                })
            {
                return 0;
            }
            (self.options.branches / 3).min(8)
        }

        // 首轮最好的配方或补员方案可能还缺一次调动。在应用后的座次上生成换人动作，
        // 再从原班初执行整个组合，保证跨房交换和换房数上限按整班校验。
        fn pair_staff(
            &self,
            parent: &Node,
            shift: Shift,
            prefix: &[Action],
        ) -> Result<Vec<Vec<Action>>> {
            let mut state = parent.state.fork();
            if self
                .apply_actions(&mut state, prefix, shift.start)?
                .is_none()
            {
                return Ok(Vec::new());
            }
            let mut plans = Vec::new();
            for extra in self.actions(&mut state, self.options.branches) {
                let Some(Action::Assign(slot, _)) = extra.first() else {
                    continue;
                };
                if extra.iter().any(|a| {
                    matches!(a, Action::Assign(id, _) if prefix.iter()
                .any(|p| matches!(p, Action::Assign(other, _) if other == id)))
                }) {
                    continue;
                }
                if !self
                    .rooms
                    .iter()
                    .any(|r| r.id == *slot && matches!(r.kind.as_str(), "MANUFACTURE" | "TRADING"))
                {
                    continue;
                }
                let mut plan = prefix.to_vec();
                plan.extend(extra);
                plans.push(plan);
                if plans.len() == self.pairing_budget() {
                    break;
                }
            }
            Ok(plans)
        }

        // 精修只决定下一轮从哪里继续；已评估的方案全部进入跨班筛选。
        pub(super) fn search_shift(
            &self,
            parent: &mut Node,
            shift: Shift,
            evaluated: &mut usize,
            orundum_active: Option<bool>,
            terminal: bool,
            mut keep: impl FnMut(Node, bool),
        ) -> Result<()> {
            let options = self.options;
            let budget = if options.drain_natural_drones {
                i64::MAX
            } else {
                options.max_drones
            };
            let mut seen = BTreeSet::new();
            let mut plans = self.actions(&mut parent.state, options.branches);
            let pair = self.pairing_budget() > 0;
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
                    if (round < options.refine_rounds || (round == 0 && pair)) && !plan.is_empty() {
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
                    keep(node, round > 0);
                }
                if seeds.is_empty() {
                    break;
                }
                // 每轮仅扩展新前缀，同一收益组合先取一个，保留接近达标的路线。
                seeds.sort_by_key(|s| std::cmp::Reverse(s.priority));
                if round == 0 && pair {
                    // 切换贸易策略与制造配方后，人员收益会改变，给这种联合调整单独留出位置。
                    let conversion = seeds.iter().skip(1).find(|s| {
                        s.plan.iter().any(|a| matches!(a, Action::TradeGold(_)))
                            && s.plan.iter().any(|a| matches!(a, Action::Formula(..)))
                            && !s.plan.iter().any(|a| matches!(a, Action::Assign(..)))
                    });
                    let mut pairs = self.pair_staff(parent, shift, &seeds[0].plan)?;
                    if let Some(seed) = conversion {
                        let alternatives = self.pair_staff(parent, shift, &seed.plan)?;
                        pairs.truncate(
                            self.pairing_budget()
                                .saturating_sub(alternatives.len().min(self.pairing_budget() / 2)),
                        );
                        pairs.extend(alternatives);
                    }
                    for plan in pairs.into_iter().take(self.pairing_budget()) {
                        if !seen.insert(plan.clone()) {
                            continue;
                        }
                        *evaluated += 1;
                        if let Some(node) =
                            self.evaluate(parent, &plan, shift, budget, true, orundum_active)?
                        {
                            keep(node, false);
                        }
                    }
                }
                if round == options.refine_rounds {
                    break;
                }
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
                let mut outcomes: BTreeSet<_> =
                    selected.iter().map(|&i| seeds[i].outcome).collect();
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
}
