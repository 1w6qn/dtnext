//! 固定人手的小规模配方穷举。只共享规则推进和终局评分，不使用生产搜索的候选或剪枝。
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

pub(super) fn enumerate(model: &Model<'_>, initial: Node, shifts: &[Shift]) -> Result<Optimum> {
    let options = model.options;
    ensure!(
        !options.change_staff
            && options.refine_rounds == 0
            && options.max_drones == 0
            && !options.drain_natural_drones
            && options.orundum.is_none()
            && options.end_gold_reserve.is_none(),
        "reference requires change_staff=false, refine_rounds=0, no drones, no orundum and no end_gold_reserve"
    );
    ensure!(
        (1..=24).contains(&shifts.len()),
        "reference requires 1–24 periods"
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
    // 每间自动站额外有一个不操作选项。先算整棵树的边数上界，再分配候选。
    let width = rooms.iter().fold(1usize, |n, room| {
        n.saturating_mul(1 + room.production.options.len())
    });
    let mut frontier = 1usize;
    let mut bound = 0usize;
    for shift in shifts {
        if shift.can_plan() {
            frontier = frontier.saturating_mul(width);
        }
        bound = bound.saturating_add(frontier);
        ensure!(
            bound <= MAX_EVALUATIONS,
            "reference exceeds {MAX_EVALUATIONS} evaluations; shorten the horizon or fix more rooms"
        );
    }

    let mut reference = Reference {
        rooms,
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
        "scope": "fixed staff, O_GOLD, explicit manufacturing policies, no drones or orundum, no end_gold_reserve",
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
    evaluated: usize,
    optimum: Option<Node>,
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
        for plan in plans {
            self.evaluated += 1;
            if let Some(child) = model.evaluate(&node, &plan, shift, 0, true, None)? {
                self.visit(model, child, rest)?;
            }
        }
        Ok(())
    }
}
