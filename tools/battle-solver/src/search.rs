use std::collections::{BTreeMap, BTreeSet};

use crate::level::Waypoint;
use crate::model::{Cell, Deploy, Direction, Goal, Placement};
use crate::simulation::{attack_cells, Battle, Outcome};

pub struct Plan {
    pub choices: Vec<Deploy>,
    pub outcome: Outcome,
}

pub struct Search {
    pub evaluations: usize,
    pub plans: Vec<Plan>,
}

#[derive(Default)]
struct Traffic {
    ground: f64,
    air: f64,
}

fn traffic(battle: &Battle<'_>, outcome: &Outcome) -> BTreeMap<Cell, Traffic> {
    let mut counts = vec![0; battle.stage.routes.len()];
    for wave in &battle.stage.waves {
        for spawn in &wave.spawns {
            counts[spawn.route] += 1;
        }
    }
    let mut traffic = BTreeMap::<Cell, Traffic>::new();
    for (id, route) in battle
        .stage
        .routes
        .iter()
        .enumerate()
        .filter(|(id, _)| counts[*id] > 0)
    {
        // 之前漏怪的路线优先补强。越接近蓝门，经过同一格的路线往往越集中。
        let demand = (counts[id] + 3 * outcome.route_leaks[id]) as f64 / battle.expected as f64;
        for (i, point) in route.points.iter().enumerate() {
            if let Waypoint::Move(cell) = point {
                let value = demand * (0.5 + i as f64 / route.points.len() as f64);
                let tile = traffic.entry(*cell).or_default();
                if route.flying {
                    tile.air += value;
                } else {
                    tile.ground += value;
                }
            }
        }
    }
    traffic
}

#[derive(Clone, Copy)]
struct Proposal {
    deploy: Deploy,
    score: f64,
}

fn proposals(battle: &Battle<'_>, parent: &Plan, limit: usize) -> Vec<Deploy> {
    let flow = traffic(battle, &parent.outcome);
    let used: BTreeSet<_> = parent.choices.iter().map(|d| d.operator).collect();
    let occupied: BTreeSet<_> = parent.choices.iter().map(|d| d.cell).collect();
    let healing_weight: BTreeMap<_, _> = parent
        .choices
        .iter()
        .map(|choice| {
            let op = &battle.roster[choice.operator];
            (
                choice.cell,
                if op.block > 0 && op.placement != Placement::Ranged {
                    3.0
                } else {
                    1.0
                },
            )
        })
        .collect();
    // 分别保留阻挡、输出和医疗的候选，使高练度远程干员不会占满每层预算。
    let mut groups: [Vec<Proposal>; 3] = Default::default();
    for (id, op) in battle.roster.iter().enumerate() {
        if used.contains(&id)
            || op.cost as f32 > battle.stage.max_dp
            || battle.stage.excluded.contains(&op.char_id)
        {
            continue;
        }
        let ground = op.block > 0 && op.placement != Placement::Ranged;
        let mut best = Vec::new();
        let power = (op.atk / op.attack_interval.max(0.1)).sqrt();
        let stamina = (op.hp + op.def * 4.0).max(0.0).sqrt();
        let cost_weight = 1.0 / (8.0 + f64::from(op.cost));
        for &(cell, tile) in &battle.stage.tiles {
            if !tile.accepts(op.placement) || occupied.contains(&cell) {
                continue;
            }
            let block = if ground {
                flow.get(&cell).map_or(0.0, |t| t.ground)
            } else {
                0.0
            };
            let mut best_facing = None;
            for direction in Direction::ALL {
                let deploy = Deploy {
                    operator: id,
                    cell,
                    direction,
                };
                let mut coverage = 0.0;
                for covered in attack_cells(op, deploy) {
                    if op.heals {
                        coverage += healing_weight.get(&covered).copied().unwrap_or(0.0);
                    } else if op.can_attack {
                        if let Some(t) = flow.get(&covered) {
                            coverage += t.ground + if op.hits_air { t.air } else { 0.0 };
                        }
                        if occupied.contains(&covered) {
                            coverage += 0.25;
                        }
                    }
                }
                let score = (coverage * power
                    + block * (2.5 * power + 0.6 * stamina) * f64::from(op.block).sqrt())
                    * cost_weight;
                if score > 0.0
                    && best_facing
                        .as_ref()
                        .map_or(true, |p: &Proposal| score > p.score)
                {
                    best_facing = Some(Proposal { deploy, score });
                }
            }
            if let Some(proposal) = best_facing {
                best.push(proposal);
            }
        }
        best.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.deploy.cmp(&b.deploy)));
        let group = if op.heals {
            2
        } else if ground {
            0
        } else {
            1
        };
        for (i, mut p) in best.into_iter().take(4).enumerate() {
            // 在同一干员的相近布阵之间也留出更换干员的预算。
            p.score *= [1.0, 0.88, 0.78, 0.70][i];
            groups[group].push(p);
        }
    }
    for group in &mut groups {
        group.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.deploy.cmp(&b.deploy)));
    }
    let mut next = [0; 3];
    let mut result = Vec::new();
    while result.len() < limit {
        let before = result.len();
        for g in [0, 1, 2, 0, 1] {
            if let Some(p) = groups[g].get(next[g]) {
                result.push(p.deploy);
                next[g] += 1;
                if result.len() == limit {
                    break;
                }
            }
        }
        if result.len() == before {
            break;
        }
    }
    result
}

pub fn search(
    battle: &Battle<'_>,
    max_squad: usize,
    budget: usize,
    goal: Goal,
    keep: usize,
) -> Search {
    // 节点只记录部署顺序。模拟推进到费用和人口均满足时才真正落地。
    let baseline = Plan {
        choices: Vec::new(),
        outcome: battle.run(&[]),
    };
    let mut nodes = vec![baseline];
    let mut beam = vec![0];
    let mut evaluations = 1;
    let depth_limit = max_squad
        .min(battle.roster.len())
        .min(battle.stage.tiles.len());
    let rank = |a: &Plan, b: &Plan| {
        b.outcome
            .compare(&a.outcome, goal, battle.expected)
            .then(a.choices.cmp(&b.choices))
    };
    let mut wins = usize::from(nodes[0].outcome.meets(goal, battle.expected));
    for depth in 0..depth_limit {
        if wins >= keep || evaluations >= budget || beam.is_empty() {
            break;
        }
        let remaining = budget - evaluations;
        let per_layer = remaining.div_ceil(depth_limit - depth);
        let layer_quota = remaining.min(per_layer.max(1));
        let mut expanded = Vec::new();
        let mut tried = 0;
        for (i, &parent_id) in beam.iter().enumerate() {
            if tried == layer_quota {
                break;
            }
            let count = (layer_quota - tried).div_ceil(beam.len() - i);
            let proposals = proposals(battle, &nodes[parent_id], count);
            for deploy in proposals {
                let mut choices = nodes[parent_id].choices.clone();
                choices.push(deploy);
                let outcome = battle.run(&choices);
                evaluations += 1;
                tried += 1;
                if outcome.deployed < choices.len() {
                    continue;
                }
                wins += usize::from(outcome.meets(goal, battle.expected));
                expanded.push(nodes.len());
                nodes.push(Plan { choices, outcome });
                if wins >= keep {
                    break;
                }
            }
            if wins >= keep {
                break;
            }
        }
        expanded.sort_by(|a, b| rank(&nodes[*a], &nodes[*b]));
        expanded.truncate(3);
        beam = expanded;
    }
    nodes.sort_by(rank);
    nodes.truncate(keep);
    Search {
        evaluations,
        plans: nodes,
    }
}
