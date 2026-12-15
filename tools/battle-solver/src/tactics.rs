use std::collections::BTreeSet;

use crate::constraints::PreparedSquad;
use crate::level::Waypoint;
use crate::model::{Action, Deploy, Direction, Goal};
use crate::roster::Trigger;
use crate::search::{self, Plan, Search};
use crate::simulation::{attack_cells, Battle, Tactic};

// 所有变体都从开场重新推演，不能在结算后的动作列表上直接插入指令。
fn variants(battle: &Battle<'_>, plan: &Plan) -> Vec<(Vec<Deploy>, Tactic)> {
    let mut result = Vec::new();
    let (Some(leak), Some(route_id)) = (plan.outcome.first_leak, plan.outcome.first_leak_route) else {
        return result;
    };
    let route = &battle.stage.routes[route_id];
    let path: Vec<_> = route.points.iter().rev().filter_map(|step| match step {
        Waypoint::Move(cell) | Waypoint::Appear(cell) => Some(*cell),
        _ => None,
    }).take(10).collect();
    let mut order = Vec::new();
    for action in &plan.outcome.actions {
        if let Action::Deploy { at, choice, .. } = action {
            order.push((*at, *choice));
        }
    }
    let mut rotations = Vec::new();
    for (slot, &(placed, choice)) in order.iter().enumerate() {
        let op = &battle.roster[choice.operator];
        if let Some(skill) = op.skill.as_ref().filter(|s| {
            s.trigger == Trigger::Manual && s.dp == 0 && s.duration > 0.0 && s.second_cast.is_none()
        }) {
            // 只挪动首漏前的最后一轮，保留此前已覆盖的波次。
            let operator = choice.operator;
            let last = plan.outcome.actions.iter().rev().find_map(|action| match action {
                Action::Skill { at, operator: id } if *id == operator && *at < leak => Some(*at),
                _ => None,
            });
            if let Some(from) = last {
                for fraction in [0.9, 0.6, 0.3] {
                    let until = leak - skill.duration * fraction;
                    if until > from {
                        result.push((plan.choices.clone(), Tactic::HoldSkill { operator, from, until }));
                    }
                }
            }
        }
        if !op.can_attack || (route.flying && !op.hits_air) || op.redeploy <= 0.0
            || op.cost < 0 || battle.upkeep[choice.operator].is_some() {
            continue;
        }
        let latest = leak - op.redeploy - 4.0;
        if latest < placed + 3.0 {
            continue;
        }
        let mut sites = Vec::new();
        for &(cell, tile) in &battle.stage.tiles {
            if !tile.accepts(op.placement) || order.iter().any(|(_, d)| d.cell == cell) {
                continue;
            }
            let options = Direction::ALL.into_iter().map(|direction| {
                let deploy = Deploy { operator: choice.operator, cell, direction };
                let coverage: usize = attack_cells(op, deploy)
                    .filter_map(|c| path.iter().position(|p| *p == c))
                    .map(|i| 10 - i).sum();
                let block = if !route.flying && op.block > 0 && path.contains(&cell) { 14 } else { 0 };
                (coverage + block, deploy)
            });
            if let Some(best) = options.max().filter(|(weight, _)| *weight > 0) {
                sites.push(best);
            }
        }
        sites.sort_unstable_by(|a, b| b.cmp(a));
        let mut tested = BTreeSet::new();
        for cut in [latest, latest - 12.0, placed + 8.0, placed + 24.0] {
            let at = (cut * 4.0).floor() / 4.0;
            if at < placed + 3.0 || at > latest || !tested.insert((at * 4.0) as u32) {
                continue;
            }
            // 把还来不及登场的尾部候选留在编队内，避免挡住换位。
            let prefix = order.partition_point(|(t, _)| *t < at + op.redeploy);
            for &(_, deploy) in sites.iter().take(3) {
                let mut choices = plan.choices[..prefix].to_vec();
                choices.push(deploy);
                rotations.push((choices, Tactic::Rotate { slot, at }));
            }
        }
    }
    result.extend(rotations);
    result
}

pub fn refine(
    battle: &Battle<'_>,
    prepared: &PreparedSquad<'_>,
    result: &mut Search,
    extra: usize,
    goal: Goal,
) {
    if extra == 0 || result.plans.first().is_some_and(|p| p.outcome.meets(goal, battle.expected)) {
        return;
    }
    let cap = result.evaluations + extra;
    let mut alternatives = Vec::new();
    if let Some(p) = result.plans.first() {
        alternatives.extend(variants(battle, p).into_iter().map(|v| (p.squad.clone(), v)));
    }
    let reserve = alternatives.len().min(extra / 3);
    let mut rescue = search::rescue(battle, prepared, extra - reserve, goal);
    result.evaluations += rescue.evaluations;
    if let Some(other) = rescue.plans.pop() {
        if !other.outcome.meets(goal, battle.expected) {
            alternatives.extend(variants(battle, &other).into_iter().map(|v| (other.squad.clone(), v)));
        }
        if result.plans.first().is_none_or(|p| other.outcome.compare(&p.outcome, goal, battle.expected).is_gt()) {
            result.plans = vec![other];
        }
    }
    for (squad, (choices, tactic)) in alternatives {
        if result.evaluations >= cap || result.plans[0].outcome.meets(goal, battle.expected) {
            break;
        }
        let outcome = battle.run_variant(&choices, tactic);
        result.evaluations += 1;
        if outcome.deployed != choices.len() || !outcome.finished
            || battle.feedback.excludes(&outcome, &squad, battle.roster) {
            continue;
        }
        if outcome.compare(&result.plans[0].outcome, goal, battle.expected).is_gt() {
            result.plans[0] = Plan { choices, squad, outcome };
        }
    }
}
