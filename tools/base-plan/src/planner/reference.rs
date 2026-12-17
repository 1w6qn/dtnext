//! 独立穷举座次与配方，或保留生产候选生成器、仅移除跨班剪枝。
use super::*;

const MAX_EVALUATIONS: usize = 20_000;

pub(super) struct Optimum {
    pub(super) objective: i128,
    report: Value,
    best: Node,
}

impl Optimum {
    pub(super) fn compare(mut self, model: &Model<'_>, best: &Node) -> Result<Value> {
        let exact = model.rank(&self.best, true);
        let selected = model.rank(best, true);
        ensure!(exact >= selected, "planner outranked exhaustive reference");
        self.report["plannerObjective"] = json!(selected.0);
        self.report["objectiveGap"] = json!(exact.0 - selected.0);
        self.report["rankMatched"] = json!(exact == selected);
        if exact != selected {
            self.report["referenceShifts"] = json!(self.best.steps);
        }
        Ok(self.report)
    }
}

fn evaluation_bound(shifts: &[Shift], width: usize) -> Result<usize> {
    ensure!(
        (1..=24).contains(&shifts.len()),
        "reference requires 1–24 periods"
    );
    let mut frontier = 1usize;
    let mut bound = 0usize;
    for shift in shifts {
        if shift.can_plan() {
            frontier = frontier.saturating_mul(width);
        }
        bound = bound.saturating_add(frontier);
        ensure!(
            bound <= MAX_EVALUATIONS,
            "reference exceeds {MAX_EVALUATIONS} evaluations; shorten the horizon or reduce branching"
        );
    }
    Ok(bound)
}

pub(super) fn tree(model: &Model<'_>, initial: Node, shifts: &[Shift]) -> Result<Optimum> {
    let options = model.options;
    // 不加速时原班表已包含在每轮的空操作中。搓玉和额外库存下限有另一组交单分支。
    ensure!(
        options.max_drones == 0
            && !options.drain_natural_drones
            && options.orundum.is_none()
            && options.end_gold_reserve.is_none(),
        "tree check requires no drones, orundum or end_gold_reserve"
    );
    let width = options.branches
        + model.pairing_budget()
        + options.refine_rounds * (2 * options.branches).min(96);
    let bound = evaluation_bound(shifts, width)?;
    let mut tree = Tree {
        last_visit: shifts.iter().rev().find(|s| s.visit_at_end).map(|s| s.end),
        evaluated: 0,
        leaves: 0,
        feasible: 0,
        optimum: None,
    };
    let opening = initial.state.fork();
    tree.visit(model, initial, shifts)?;
    let best = tree
        .optimum
        .ok_or_else(|| anyhow::anyhow!("no feasible plan in candidate tree"))?;
    let replay = model.verify(&opening, &best, true)?;
    let objective = model.rank(&best, true).0;
    let report = json!({
        "scope": "generated_candidate_tree",
        "exhaustiveStaffing": false,
        "evaluated": tree.evaluated,
        "evaluationUpperBound": bound,
        "leaves": tree.leaves,
        "feasibleLeaves": tree.feasible,
        "objective": objective,
        "lmd": best.lmd,
        "exp": best.exp,
        "replay": replay,
    });
    Ok(Optimum {
        objective,
        report,
        best,
    })
}

struct Tree {
    last_visit: Option<i64>,
    evaluated: usize,
    leaves: usize,
    feasible: usize,
    optimum: Option<Node>,
}

impl Tree {
    fn visit(&mut self, model: &Model<'_>, mut parent: Node, shifts: &[Shift]) -> Result<()> {
        let Some((&shift, rest)) = shifts.split_first() else {
            self.leaves += 1;
            if model
                .targets(&parent)
                .iter()
                .all(|(_, goal, got)| got >= goal)
            {
                self.feasible += 1;
                if self
                    .optimum
                    .as_ref()
                    .is_none_or(|old| model.rank(&parent, true) > model.rank(old, true))
                {
                    self.optimum = Some(parent);
                }
            }
            return Ok(());
        };
        if !shift.can_plan() {
            self.evaluated += 1;
            if let Some(child) = model.evaluate(&parent, &[], shift, 0, true, None)? {
                self.visit(model, child, rest)?;
            }
            return Ok(());
        }
        let terminal = rest.is_empty() || self.last_visit == Some(shift.end);
        let mut count = 0;
        let mut result = Ok(());
        model.search_shift(
            &mut parent,
            shift,
            &mut count,
            None,
            terminal,
            |child, _| {
                if result.is_ok() {
                    result = self.visit(model, child, rest);
                }
            },
        )?;
        self.evaluated += count;
        result
    }
}

pub(super) fn enumerate(model: &Model<'_>, initial: Node, shifts: &[Shift]) -> Result<Optimum> {
    let options = model.options;
    ensure!(
        options.refine_rounds == 0
            && options.max_drones == 0
            && !options.drain_natural_drones
            && options.orundum.is_none()
            && options.end_gold_reserve.is_none(),
        "reference requires refine_rounds=0, no drones, no orundum and no end_gold_reserve"
    );
    let mut opening = initial.state.fork();
    let mut rooms = Vec::new();
    for room in &model.rooms {
        if room.kind == "TRADING" {
            ensure!(
                opening
                    .get_str(&["building", "rooms", "TRADING", &room.id, "strategy"])
                    .as_deref()
                    == Some("O_GOLD"),
                "reference requires O_GOLD in {}",
                room.id
            );
        } else if room.kind == "MANUFACTURE" {
            ensure!(
                room.production.enabled,
                "reference requires an explicit production policy for {} (auto, keep or fixed)",
                room.id
            );
            if room.production.mandatory.is_none() && !room.production.options.is_empty() {
                rooms.push(room);
            }
        }
    }
    let staff = Staffing::new(model, &mut opening, shifts.iter().any(|s| s.can_plan()))?;
    // 每间自动站额外有一个不操作选项。换班与配方按笛卡尔积计算上界。
    let width = rooms.iter().fold(staff.layouts.len(), |n, room| {
        n.saturating_mul(1 + room.production.options.len())
    });
    let bound = evaluation_bound(shifts, width)?;

    let mut reference = Reference {
        rooms,
        staff,
        evaluated: 0,
        optimum: None,
    };
    reference.visit(model, initial, shifts)?;
    let optimum = reference
        .optimum
        .ok_or_else(|| anyhow::anyhow!("no feasible reference plan"))?;
    let replay = model.verify(&opening, &optimum, true)?;
    let exact = model.rank(&optimum, true);
    let report = json!({
        "scope": "ordered seats in unlocked rooms, canonical slot order, O_GOLD, explicit manufacturing policies, no drones or orundum, no end_gold_reserve",
        "staffRooms": reference.staff.rooms.iter().map(|room| &room.id).collect::<Vec<_>>(),
        "eligibleStaff": reference.staff.eligible,
        "staffLayouts": reference.staff.layouts.len(),
        "autoRooms": reference.rooms.len(),
        "evaluated": reference.evaluated,
        "evaluationUpperBound": bound,
        "objective": exact.0,
        "lmd": optimum.lmd,
        "exp": optimum.exp,
        "replay": replay,
    });
    Ok(Optimum {
        objective: exact.0,
        report,
        best: optimum,
    })
}

struct Reference<'a> {
    rooms: Vec<&'a Room>,
    staff: Staffing<'a>,
    evaluated: usize,
    optimum: Option<Node>,
}

pub(super) fn eligible_staff(rooms: &[&Room], state: &mut PlayerState) -> Result<BTreeSet<i64>> {
    // 独立从驻扎和拥有关系还原候选池，避免把搜索侧漏掉的干员也从对照中排除。
    let mut eligible = BTreeSet::new();
    if !rooms.is_empty() {
        for key in state
            .object_keys(&["building", "chars"])
            .unwrap_or_default()
        {
            if let Ok(id) = key.parse::<i64>() {
                if id > 0 && state.get_str(&["troop", "chars", &key, "charId"]).is_some() {
                    eligible.insert(id);
                }
            }
        }
        for slot in state
            .object_keys(&["building", "roomSlots"])
            .unwrap_or_default()
        {
            if !rooms.iter().any(|room| room.id == slot) {
                for id in room_ids(state, &slot) {
                    eligible.remove(&id);
                }
            }
        }
        for room in rooms {
            ensure!(
                room_ids(state, &room.id)
                    .iter()
                    .all(|id| *id < 0 || eligible.contains(id)),
                "reference requires valid occupants in {}",
                room.id
            );
        }
    }
    Ok(eligible)
}

struct Staffing<'a> {
    rooms: Vec<&'a Room>,
    eligible: usize,
    layouts: Vec<Vec<i64>>,
}

impl<'a> Staffing<'a> {
    fn new(model: &'a Model<'_>, state: &mut PlayerState, can_plan: bool) -> Result<Self> {
        let rooms: Vec<_> = model
            .rooms
            .iter()
            .filter(|r| {
                can_plan && r.auto_assignment && model.options.max_staff_rooms_per_shift != Some(0)
                    && model.options.max_total_staff_room_changes != Some(0)
            })
            .collect();
        let eligible = eligible_staff(&rooms, state)?;
        // 座次可能改变技能效果。空位可重复，干员不可跨房重复。
        let mut layouts = vec![Vec::new()];
        for _ in 0..rooms.iter().map(|room| room.seats).sum::<usize>() {
            let mut next = Vec::new();
            for prefix in layouts {
                for id in std::iter::once(-1).chain(eligible.iter().copied()) {
                    if id > 0 && prefix.contains(&id) {
                        continue;
                    }
                    ensure!(
                        next.len() < MAX_EVALUATIONS,
                        "reference exceeds {MAX_EVALUATIONS} staff layouts; lock rooms or use a smaller roster"
                    );
                    let mut seats = prefix.clone();
                    seats.push(id);
                    next.push(seats);
                }
            }
            layouts = next;
        }
        Ok(Self {
            rooms,
            eligible: eligible.len(),
            layouts,
        })
    }

    fn actions(&self, state: &mut PlayerState) -> Vec<Vec<Action>> {
        let mut actions = vec![Vec::new(); self.layouts.len()];
        let mut offset = 0;
        for room in &self.rooms {
            let mut current = room_ids(state, &room.id);
            current.resize(room.seats, -1);
            for (layout, plan) in self.layouts.iter().zip(&mut actions) {
                let team = &layout[offset..offset + room.seats];
                if team != current {
                    plan.push(Action::Assign(room.id.clone(), team.to_vec()));
                }
            }
            offset += room.seats;
        }
        actions
    }
}

impl Reference<'_> {
    fn visit(&mut self, model: &Model<'_>, mut node: Node, shifts: &[Shift]) -> Result<()> {
        let Some((&shift, rest)) = shifts.split_first() else {
            if model
                .targets(&node)
                .iter()
                .all(|(_, target, got)| got >= target)
                && self
                    .optimum
                    .as_ref()
                    .is_none_or(|old| model.rank(&node, true) > model.rank(old, true))
            {
                self.optimum = Some(node);
            }
            return Ok(());
        };
        let mut plans = vec![Vec::new()];
        if shift.can_plan() {
            for room in &self.rooms {
                let active =
                    node.state
                        .get_i64(&["building", "rooms", "MANUFACTURE", &room.id, "state"])
                        == Some(1);
                let current = current_formula(&mut node.state, &room.id);
                let previous = plans.len();
                for recipe in &room.production.options {
                    if active && current.as_ref() == Some(recipe) {
                        continue;
                    }
                    for i in 0..previous {
                        let mut plan = plans[i].clone();
                        plan.push(Action::Formula(room.id.clone(), recipe.clone(), None));
                        plans.push(plan);
                    }
                }
            }
        }
        let assignments = if shift.can_plan() {
            self.staff.actions(&mut node.state)
        } else {
            vec![Vec::new()]
        };
        for mut plan in plans {
            let recipes = plan.len();
            for team in &assignments {
                plan.truncate(recipes);
                plan.extend_from_slice(team);
                self.evaluated += 1;
                if let Some(child) = model.evaluate(&node, &plan, shift, 0, true, None)? {
                    self.visit(model, child, rest)?;
                }
            }
        }
        Ok(())
    }
}

// 保留末班原有的动作，在开工前追加一次替换或对调。收货与订单必须重新计算。
pub(super) fn seat(
    model: &Model<'_>,
    mut parent: Node,
    selected: &Node,
    spec: &str,
) -> Result<Optimum> {
    let options = model.options;
    ensure!(
        options.max_drones == 0
            && !options.drain_natural_drones
            && options.orundum.is_none()
            && options.end_gold_reserve.is_none()
            && options.max_staff_rooms_per_shift != Some(0),
        "seat check requires movable staff, no drones, orundum or end_gold_reserve"
    );
    let (slot, number) = spec
        .split_once(':')
        .ok_or_else(|| anyhow::anyhow!("expected slot_id:seat"))?;
    let pos = number
        .parse::<usize>()?
        .checked_sub(1)
        .ok_or_else(|| anyhow::anyhow!("seat starts at 1"))?;
    let rooms: Vec<_> = model.rooms.iter().filter(|r| r.auto_assignment).collect();
    ensure!(
        rooms.iter().any(|r| r.id == slot && pos < r.seats),
        "unknown, locked or invalid seat: {spec}"
    );
    let steps: Vec<_> = selected.steps.iter().collect();
    let (last, previous) = steps
        .split_last()
        .ok_or_else(|| anyhow::anyhow!("no shifts"))?;
    ensure!(
        last.shift.can_plan(),
        "seat check requires visits at both ends of the last period"
    );
    let opening = parent.state.fork();
    for step in previous {
        parent = model
            .evaluate(
                &parent,
                &replay::start_actions(step)?,
                step.shift,
                0,
                false,
                None,
            )?
            .ok_or_else(|| anyhow::anyhow!("could not reproduce earlier shifts"))?;
    }
    let mut plan = replay::start_actions(last)?;
    let prefix = plan.len();
    let mut state = parent.state.fork();
    ensure!(
        model
            .apply_actions(&mut state, &plan, last.shift.start)?
            .is_some(),
        "could not restore last staff"
    );
    let eligible = eligible_staff(&rooms, &mut state)?;
    ensure!(
        eligible.len() < MAX_EVALUATIONS,
        "too many staff for seat check"
    );
    let mut teams = BTreeMap::new();
    let mut positions = BTreeMap::new();
    for room in rooms {
        let mut team = room_ids(&mut state, &room.id);
        team.resize(room.seats, -1);
        for (i, &id) in team.iter().enumerate() {
            ensure!(
                id <= 0 || positions.insert(id, (&room.id, i)).is_none(),
                "duplicate occupant"
            );
        }
        teams.insert(room.id.clone(), team);
    }
    let old = teams[slot][pos];
    let mut best = selected.fork();
    let mut feasible = 0;
    for id in std::iter::once(-1).chain(eligible.iter().copied()) {
        plan.truncate(prefix);
        if id != old {
            let mut team = teams[slot].clone();
            team[pos] = id;
            let mut other = None;
            if let Some(&(source, index)) = positions.get(&id) {
                if source == slot {
                    team[index] = old;
                } else if old > 0 {
                    let mut backfill = teams[source].clone();
                    backfill[index] = old;
                    other = Some(Action::Assign(source.clone(), backfill));
                }
            }
            plan.push(Action::Assign(slot.to_owned(), team));
            plan.extend(other);
        }
        let child = model.evaluate(&parent, &plan, last.shift, 0, false, None)?;
        if id == old {
            ensure!(
                child
                    .as_ref()
                    .is_some_and(|n| n.steps.same_actions(&selected.steps)
                        && model.rank(n, true) == model.rank(selected, true)),
                "unchanged seat failed to reproduce plan"
            );
        }
        let Some(child) = child else { continue };
        if model
            .targets(&child)
            .iter()
            .any(|(_, goal, got)| got < goal)
        {
            continue;
        }
        feasible += 1;
        if model.rank(&child, true) > model.rank(&best, true) {
            best = child;
        }
    }
    let replay = model.verify(&opening, &best, true)?;
    let objective = model.rank(&best, true).0;
    let report = json!({
        "scope":"last_shift_single_seat", "seat":spec, "eligibleStaff":eligible.len(),
        "evaluated":eligible.len()+1, "feasible":feasible, "objective":objective,
        "lmd":best.lmd, "exp":best.exp, "replay":replay
    });
    Ok(Optimum {
        objective,
        report,
        best,
    })
}
