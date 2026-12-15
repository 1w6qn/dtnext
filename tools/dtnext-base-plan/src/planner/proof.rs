//! 固定布局的联合排班证明。迭代遍历决策树，不预先展开人员排列或跨班笛卡尔积。
use super::*;
use std::collections::VecDeque;

struct Roster {
    id: String,
    // 每个座位记录原干员在人员池中的位置。枚举时先尝试原班表。
    current: Vec<usize>,
}

struct Frame {
    node: Node,
    rooms: Vec<Roster>,
    choices: Vec<Vec<Action>>,
    digits: Vec<usize>,
    radix: Vec<usize>,
    floors: Vec<i64>,
    modes: Vec<Option<bool>>,
    done: bool,
}

impl Frame {
    fn new(
        model: &Model<'_>,
        mut node: Node,
        pool: &[i64],
        shift: Shift,
        terminal: bool,
    ) -> Result<Self> {
        let mut rooms = Vec::new();
        let mut choices = Vec::new();
        let mut radix = Vec::new();
        let mut modes = vec![None];
        let options = model.options;
        let goal = model.reserve.max(options.end_gold_reserve.unwrap_or(0));
        let mut floors = vec![if terminal { goal } else { model.reserve }];
        if !terminal && shift.visit_at_end && goal > model.reserve {
            floors.push(goal);
        }
        if shift.can_plan() {
            if options.orundum.is_some() {
                modes = vec![Some(false), Some(true)];
            }
            for r in &model.rooms {
                if r.auto_assignment && options.max_staff_rooms_per_shift != Some(0) {
                    let mut seats = room_ids(&mut node.state, &r.id);
                    ensure!(seats.len() <= r.seats, "overcapacity in {}", r.id);
                    seats.resize(r.seats, -1);
                    let current = seats
                        .into_iter()
                        .map(|id| {
                            pool.binary_search(&id)
                                .map_err(|_| anyhow::anyhow!("ineligible occupant in {}", r.id))
                        })
                        .collect::<Result<Vec<_>>>()?;
                    rooms.push(Roster {
                        id: r.id.clone(),
                        current,
                    });
                    radix.extend(std::iter::repeat_n(pool.len(), r.seats));
                }
                if r.kind == "TRADING"
                    && options
                        .orundum
                        .as_ref()
                        .is_none_or(|o| o.trade_slot != r.id)
                    && node
                        .state
                        .get_str(&["building", "rooms", "TRADING", &r.id, "strategy"])
                        .is_some_and(|s| s != "O_GOLD")
                {
                    choices.push(vec![Action::TradeGold(r.id.clone())]);
                }
                if r.kind == "MANUFACTURE" && !r.production.options.is_empty() {
                    let current = current_formula(&mut node.state, &r.id);
                    let active =
                        node.state
                            .get_i64(&["building", "rooms", "MANUFACTURE", &r.id, "state"])
                            == Some(1);
                    let mut recipes = Vec::new();
                    for (i, recipe) in r.production.options.iter().enumerate() {
                        if active && current.as_ref() == Some(recipe) {
                            continue;
                        }
                        if !r.production.enabled
                            && i > 0
                            && (!active || current.as_ref() != r.production.options.first())
                        {
                            continue;
                        }
                        recipes.push(Action::Formula(r.id.clone(), recipe.clone(), None));
                    }
                    if !recipes.is_empty() {
                        choices.push(recipes);
                    }
                }
            }
        }
        // 配方和贸易策略的第零项为不操作。强制配方由 evaluate 统一应用。
        radix.extend(choices.iter().map(|row| row.len() + 1));
        radix.extend([modes.len(), floors.len()]);
        Ok(Self {
            node,
            rooms,
            choices,
            digits: vec![0; radix.len()],
            radix,
            floors,
            modes,
            done: false,
        })
    }

    // 前缀非法时直接跳过其所有后缀；只有最高位进位才算穷尽本节点。
    fn advance(&mut self, through: usize) {
        self.digits[through + 1..].fill(0);
        for i in (0..=through).rev() {
            self.digits[i] += 1;
            if self.digits[i] < self.radix[i] {
                return;
            }
            self.digits[i] = 0;
        }
        self.done = true;
    }

    fn next(&mut self, pool: &[i64], cap: usize) -> Option<(Vec<Action>, Option<bool>, i64)> {
        'candidate: while !self.done {
            let mut used = BTreeSet::new();
            let mut staff = Vec::new();
            let mut index = 0;
            for room in &self.rooms {
                let mut team = Vec::with_capacity(room.current.len());
                let mut changed = false;
                for &old in &room.current {
                    let digit = self.digits[index];
                    let pick = if digit == 0 {
                        old
                    } else if digit == old {
                        0
                    } else {
                        digit
                    };
                    changed |= old != pick;
                    if (pick != 0 && !used.insert(pick)) || (changed && staff.len() >= cap) {
                        self.advance(index);
                        continue 'candidate;
                    }
                    team.push(pool[pick]);
                    index += 1;
                }
                if changed {
                    staff.push(Action::Assign(room.id.clone(), team));
                }
            }
            let mut plan = Vec::new();
            for row in &self.choices {
                let digit = self.digits[index];
                if digit != 0 {
                    plan.push(row[digit - 1].clone());
                }
                index += 1;
            }
            plan.extend(staff);
            let mode = self.modes[self.digits[index]];
            let floor = self.floors[self.digits[index + 1]];
            self.advance(index + 1);
            return Some((plan, mode, floor));
        }
        None
    }
}

// 只缓存已经完整遍历的子树。淘汰条目只会重复计算，不改变证明范围。
struct Completed {
    depth: usize,
    node: Node,
}

impl Completed {
    fn covers(&self, depth: usize, next: &Node) -> bool {
        let prev = &self.node;
        self.depth == depth
            && prev.changes <= next.changes
            && prev.lmd == next.lmd
            && prev.exp == next.exp
            && prev.bars == next.bars
            && prev.orundum == next.orundum
            && prev.drones == next.drones
            && prev.recovered == next.recovered
            && prev.orundum_materials_spent == next.orundum_materials_spent
            && prev.state.same_ordered_values(&next.state)
    }
}

pub(super) struct Proof {
    pub(super) complete: bool,
    pub(super) report: Value,
}

pub(super) fn run(
    model: &mut Model<'_>,
    initial: Node,
    shifts: &[Shift],
    budget: i64,
    limit: usize,
) -> Result<(search::SearchResult, Proof)> {
    let options = model.options;
    let cap = options.max_staff_rooms_per_shift.unwrap_or(usize::MAX);
    let rooms: Vec<_> = model
        .rooms
        .iter()
        .filter(|r| r.auto_assignment && cap > 0)
        .collect();
    let mut baseline = initial.fork();
    let opening = initial.fork();
    let mut pool = vec![-1];
    pool.extend(reference::eligible_staff(&rooms, &mut baseline.state)?);
    let room_ids: Vec<_> = rooms.iter().map(|r| r.id.clone()).collect();
    let seat_count = rooms.iter().map(|r| r.seats).sum::<usize>();
    model.delivery_floor = model.reserve;
    for &shift in shifts {
        baseline = model
            .evaluate(&baseline, &[], shift, 0, false, None)?
            .ok_or_else(|| {
                anyhow::anyhow!("existing assignment violates the opening gold reserve")
            })?;
    }
    let last_visit = shifts.iter().rposition(|s| s.visit_at_end);
    let terminal = |i| i + 1 == shifts.len() || last_visit == Some(i);
    let mut stack = vec![Frame::new(model, initial, &pool, shifts[0], terminal(0))?];
    let mut cache = VecDeque::<Completed>::new();
    let mut evaluated = 0usize;
    let mut merged = 0usize;
    let mut rejected = 0usize;
    let mut leaves = 0usize;
    let mut feasible = 0usize;
    let mut best: Option<Node> = None;
    let mut per_shift = vec![0usize; shifts.len()];
    while !stack.is_empty() {
        let depth = stack.len() - 1;
        let frame = &mut stack[depth];
        let Some((plan, mode, floor)) = frame.next(&pool, cap) else {
            let completed = stack.pop().unwrap();
            if cache.len() == 256 {
                cache.pop_front();
            }
            cache.push_back(Completed {
                depth,
                node: completed.node,
            });
            continue;
        };
        if limit != 0 && evaluated >= limit {
            break;
        }
        evaluated += 1;
        per_shift[depth] += 1;
        model.delivery_floor = floor;
        let Some(child) = model.evaluate(&frame.node, &plan, shifts[depth], budget, true, mode)?
        else {
            rejected += 1;
            continue;
        };
        if depth + 1 == shifts.len() {
            leaves += 1;
            if model
                .targets(&child)
                .iter()
                .all(|(_, goal, got)| got >= goal)
            {
                feasible += 1;
                if best
                    .as_ref()
                    .is_none_or(|old| model.rank(&child, true) > model.rank(old, true))
                {
                    best = Some(child);
                }
            }
        } else if cache.iter().any(|done| done.covers(depth + 1, &child)) {
            merged += 1;
        } else {
            stack.push(Frame::new(
                model,
                child,
                &pool,
                shifts[depth + 1],
                terminal(depth + 1),
            )?);
        }
    }
    let complete = stack.is_empty();
    // 限额打断时，深搜可能只动过末班。常规搜索独立补解，动作顺序可能不同，
    // 所以只用于择优输出，不参与证明范围内的上下界或状态合并。
    let bound = best.as_ref().map(|n| model.rank(n, true).0);
    let mut source = "enumeration";
    let mut fallback = None;
    let mut total = evaluated;
    if !complete {
        match search::run(model, opening, shifts, shifts.last().unwrap().end, budget) {
            Ok(beam) => {
                total += beam.evaluated;
                let rank = model.rank(&beam.best, true);
                fallback = Some(json!({"evaluated":beam.evaluated, "objective":rank.0}));
                if best.as_ref().is_none_or(|n| rank > model.rank(n, true)) {
                    source = "beam";
                    best = Some(beam.best);
                }
            }
            Err(err) if best.is_none() => bail!(
                "proof budget exhausted after {evaluated} evaluations without a feasible witness; feasibility unknown; fallback: {err:#}"
            ),
            Err(err) => fallback = Some(json!({"error":format!("{err:#}")})),
        }
    }
    let best = best.ok_or_else(|| anyhow::anyhow!(
        "no feasible joint schedule in the configured decision space after {evaluated} evaluations"
    ))?;
    let report = json!({
        "scope":"fixed_layout_joint_staffing_and_configured_production",
        "actionOrder":"mandatory_orundum_then_production_then_staff_by_slot",
        "endOperations":"configured_policy",
        "complete":complete,
        "termination":if complete {"exhausted"} else {"budget"},
        "evaluationLimit":(limit != 0).then_some(limit),
        "evaluated":evaluated, "selected":source, "fallback":fallback,
        "eligibleStaff":pool.len()-1, "staffRooms":room_ids, "seats":seat_count,
        "evaluationsByPeriod":per_shift, "rejected":rejected, "merged":merged,
        "visitedLeaves":leaves, "feasibleLeaves":feasible,
        "lowerBound":bound, "upperBound":if complete {bound} else {None},
        "objectiveGap":complete.then_some(0),
    });
    Ok((
        search::SearchResult {
            baseline,
            best,
            evaluated: total,
        },
        Proof { complete, report },
    ))
}
