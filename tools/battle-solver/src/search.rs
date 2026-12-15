use std::collections::{BTreeMap, BTreeSet};

use crate::constraints::PreparedSquad;
use crate::level::Waypoint;
use crate::model::{Cell, Deploy, Direction, Goal, Placement};
use crate::roster::{DpUpkeep, Operator};
use crate::simulation::{attack_cells, oriented_cells, Battle, Outcome};

pub struct Plan {
    pub squad: Vec<usize>,
    pub(crate) choices: Vec<Deploy>,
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

fn traffic(
    battle: &Battle<'_>,
    outcome: &Outcome,
    counts: &[usize],
    focus: Option<usize>,
) -> BTreeMap<Cell, Traffic> {
    let mut traffic = BTreeMap::<Cell, Traffic>::new();
    for (id, route) in battle
        .stage
        .routes
        .iter()
        .enumerate()
        .filter(|(id, _)| counts[*id] > 0)
    {
        // 打完整场后按漏怪占比分配补防权重，否则少数漏怪会被已守住的主路淹没。
        // 单生命关只要一个漏怪就结束，已有部署时优先消除这条致命路线。
        let observed = if outcome.finished || (battle.stage.life_points == 1 && outcome.deployed > 0) {
            outcome.leaked.max(1)
        } else {
            battle.expected
        };
        let demand = counts[id] as f64 / battle.expected as f64
            + 3.0 * outcome.route_leaks[id] as f64 / observed as f64
            + if focus == Some(id) { 4.0 } else { 0.0 };
        for (i, point) in route.points.iter().enumerate() {
            if let Waypoint::Move(cell) | Waypoint::Appear(cell) = point {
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

#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
enum Targets {
    Allies,
    Ground,
    GroundAndAir,
    None,
}

type CoverageGroups<'a> = BTreeMap<(Placement, Targets, &'a [Cell]), Vec<usize>>;

#[derive(Clone, Copy, Eq, PartialEq)]
enum Strategy {
    Coverage,
    Rescue,
}

// 仅用于候选排序。开局优先考虑回费，技力缺口越大越降低技能权重。
// 开技时机、实际回费和阻挡仍由逐帧模拟决定。
fn skill_weight(op: &Operator, early: bool) -> f64 {
    let Some(skill) = &op.skill else {
        return 1.0;
    };
    let gap = (skill.sp_cost - skill.initial_sp).max(0.0);
    let income = f64::from(skill.dp) * if early { 0.2 } else { 0.05 };
    let atk = skill.second_cast.map_or(skill.atk_bonus, |s| (s.atk + skill.atk_bonus) / 2.0);
    let speed = skill.second_cast.map_or(skill.attack_speed_bonus, |s| (s.speed + skill.attack_speed_bonus) / 2.0);
    let offense = (1.0 + atk)
        * skill.attack_scale
        * f64::from(skill.hits)
        * (1.0 + speed / op.attack_speed.max(1.0))
        * (skill.max_targets as f64).sqrt();
    let sustain = skill.stance.map_or(0.0, |s| s.regen * 10.0 + f64::from(s.block) * 0.5);
    1.0 + (income + sustain + skill.def_bonus + (offense.sqrt() - 1.0).max(0.0)) / (1.0 + gap / 10.0)
}

fn proposals(
    battle: &Battle<'_>,
    parent: &Plan,
    counts: &[usize],
    profiles: &CoverageGroups<'_>,
    operators: &[usize],
    prepared: &PreparedSquad<'_>,
    limit: usize,
    strategy: Strategy,
) -> Vec<Deploy> {
    let rescue = strategy == Strategy::Rescue;
    let focus = parent.outcome.first_leak_route.filter(|_| rescue);
    let flow = traffic(battle, &parent.outcome, counts, focus);
    let skill_variants = &prepared.skill_variants;
    let mut used = vec![false; skill_variants.len()];
    for choice in &parent.choices {
        used[operators[choice.operator]] = true;
    }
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
    let by_score =
        |a: &Proposal, b: &Proposal| b.score.total_cmp(&a.score).then(a.deploy.cmp(&b.deploy));
    // 多路同时来敌时，优先给还没有阻挡的地面路线补人。
    let mut unguarded = BTreeMap::<Cell, f64>::new();
    if rescue || battle.feedback.reinforcement().is_some() {
        for (route, &count) in battle.stage.routes.iter().zip(counts) {
            if route.flying || count == 0 {
                continue;
            }
            let cells = route.points.iter().filter_map(|p| match p {
                Waypoint::Move(cell) | Waypoint::Appear(cell) => Some(*cell),
                _ => None,
            });
            if cells.clone().any(|cell| parent.choices.iter().any(|d| {
                d.cell == cell && battle.roster[d.operator].block > 0
            })) {
                continue;
            }
            for cell in cells {
                *unguarded.entry(cell).or_default() += count as f64 / battle.expected as f64;
            }
        }
    }
    let mut sites = Vec::new();
    let mut best = Vec::new();
    for (&(placement, target, _), members) in profiles {
        let available = members
            .iter()
            .copied()
            .filter(|&id| !used[id] && prepared.can_deploy(&parent.squad, id));
        let Some(example) = available.clone().next() else {
            continue;
        };
        sites.clear();
        for &(cell, tile) in &battle.stage.tiles {
            if !tile.accepts(placement) || healing_weight.contains_key(&cell) {
                continue;
            }
            let scores = Direction::ALL.map(|direction| {
                if target == Targets::None {
                    return 0.0;
                }
                let deploy = Deploy {
                    operator: example,
                    cell,
                    direction,
                };
                let mut coverage = 0.0;
                for covered in attack_cells(&battle.roster[example], deploy) {
                    match target {
                        Targets::Allies => {
                            coverage += healing_weight.get(&covered).copied().unwrap_or(0.0);
                        }
                        Targets::Ground | Targets::GroundAndAir => {
                            if let Some(t) = flow.get(&covered) {
                                coverage += t.ground
                                    + if target == Targets::GroundAndAir {
                                        t.air
                                    } else {
                                        0.0
                                    };
                            }
                            if healing_weight.contains_key(&covered) {
                                coverage += 0.25;
                            }
                        }
                        Targets::None => unreachable!(),
                    }
                }
                coverage
            });
            sites.push((cell, flow.get(&cell).map_or(0.0, |t| t.ground), scores));
        }
        for base in available {
            let (id, skill) = if rescue {
                std::iter::once(base)
                    .chain(skill_variants[base].clone())
                    .map(|id| (id, skill_weight(&battle.roster[id], parent.choices.len() < 2)))
                    .max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)))
                    .unwrap()
            } else {
                (base, 1.0)
            };
            let op = &battle.roster[id];
            let ground = op.block > 0 && placement != Placement::Ranged;
            let power = (op.atk / op.attack_interval.max(0.1)).sqrt();
            let stamina = (op.hp + op.def * 4.0).max(0.0).sqrt();
            let upkeep = battle.upkeep[id].map_or(0.0, DpUpkeep::rate);
            // An early merchant reserves income that other squad members need to deploy.
            let opening = if parent.choices.is_empty() {
                battle.feedback.opening_weight(op)
            } else {
                1.0
            };
            // 首漏时的余额已计入箱子、击杀回费和在场扣费。提前部署可能改变这些收入，
            // 因此只降低超支候选的顺序，不据此拒绝部署。
            let shortage = if focus.is_some() {
                (f64::from(op.cost) - f64::from(parent.outcome.dp_at_leak)).max(0.0)
            } else {
                0.0
            };
            let cost_weight =
                opening * skill / (8.0 + f64::from(op.cost) + 8.0 * upkeep + 6.0 * shortage);
            let block_weight = 2.5 * power + stamina * if rescue { 1.5 } else { 0.6 };
            let block_count = f64::from(op.block).sqrt();
            best.clear();
            for &(cell, traffic, scores) in &sites {
                if battle.feedback.blocked_after(cell, &parent.choices, battle.roster) {
                    continue;
                }
                let block = if ground {
                    traffic + 5.0 * unguarded.get(&cell).copied().unwrap_or_default()
                } else {
                    0.0
                };
                let block_bonus = block * block_weight * block_count;
                let mut best_facing = None;
                let mut best_score = 0.0;
                for (direction, coverage) in Direction::ALL.into_iter().zip(scores) {
                    let score = (coverage * power + block_bonus) * cost_weight;
                    if score > best_score {
                        best_score = score;
                        best_facing = Some(direction);
                    }
                }
                if let Some(direction) = best_facing {
                    best.push(Proposal {
                        deploy: Deploy {
                            operator: id,
                            cell,
                            direction,
                        },
                        score: best_score * battle.feedback.site_weight(op, cell)
                            * battle.feedback.tile_weight(cell, &parent.choices, battle.roster),
                    });
                }
            }
            if best.len() > 4 {
                best.select_nth_unstable_by(4, by_score);
                best.truncate(4);
            }
            best.sort_by(by_score);
            let group = if target == Targets::Allies {
                2
            } else if ground {
                0
            } else {
                1
            };
            for (mut proposal, weight) in best.iter().copied().zip([1.0, 0.88, 0.78, 0.70]) {
                proposal.score *= weight;
                groups[group].push(proposal);
            }
        }
    }
    for group in &mut groups {
        group.sort_by(by_score);
    }
    let mut next = [0; 3];
    let mut result = Vec::new();
    let order = if focus.is_some_and(|route| battle.stage.routes[route].flying) {
        [1, 1, 2, 0, 1]
    } else {
        [0, 1, 2, 0, 1]
    };
    while result.len() < limit {
        let before = result.len();
        for g in order {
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
    if limit <= 1 {
        return result;
    }
    // Keep the placement proposals as the majority of each layer. Try different skill slots on
    // those same tiles so they cannot fill the placement ranking with copies of one operator.
    let variant_quota = (limit / 3)
        .max(1)
        .max(limit.saturating_sub(result.len()))
        .min(limit.saturating_sub(1));
    let rounds = result
        .iter()
        .map(|d| skill_variants[operators[d.operator]].len())
        .max()
        .unwrap_or(0);
    let alternate: Vec<_> = (0..rounds)
        .flat_map(|round| {
            result.iter().filter_map(move |d| {
                let base = operators[d.operator];
                std::iter::once(base)
                    .chain(skill_variants[base].clone())
                    .filter(|&id| id != d.operator)
                    .nth(round)
                    .map(|operator| Deploy { operator, ..*d })
            })
        })
        .take(variant_quota)
        .collect();
    result.truncate(limit - alternate.len());
    result.extend(alternate);
    // 锁定少人阵容后，每人四个高分位置很容易耗尽。用剩余预算探索
    // 其他朝向和落点，包括只能靠技能扩距覆盖的格子。
    if result.len() < limit && skill_variants.len() <= prepared.max_squad {
        let seen: BTreeSet<_> = result.iter().copied().collect();
        let mut rest = Vec::new();
        for &base in profiles.values().flatten() {
            if used[base] || !prepared.can_deploy(&parent.squad, base) {
                continue;
            }
            for operator in std::iter::once(base).chain(skill_variants[base].clone()) {
                let op = &battle.roster[operator];
                let range = op.skill.as_ref().and_then(|s| s.range.as_deref()).unwrap_or(&op.range);
                for &(cell, tile) in &battle.stage.tiles {
                    if !tile.accepts(op.placement) || healing_weight.contains_key(&cell)
                        || battle.feedback.blocked_after(cell, &parent.choices, battle.roster) {
                        continue;
                    }
                    for direction in Direction::ALL {
                        let deploy = Deploy { operator, cell, direction };
                        if seen.contains(&deploy) {
                            continue;
                        }
                        let mut score = if op.block > 0 {
                            flow.get(&cell).map_or(0.0, |t| t.ground)
                        } else {
                            0.0
                        };
                        for covered in oriented_cells(range, deploy) {
                            if op.heals {
                                score += healing_weight.get(&covered).copied().unwrap_or_default();
                            } else if let Some(t) = flow.get(&covered) {
                                score += t.ground + if op.hits_air { t.air } else { 0.0 };
                            }
                        }
                        rest.push(Proposal { deploy, score });
                    }
                }
            }
        }
        rest.sort_by(by_score);
        result.extend(rest.into_iter().take(limit - result.len()).map(|p| p.deploy));
    }
    result
}

pub fn search(
    battle: &Battle<'_>,
    prepared: &PreparedSquad<'_>,
    budget: usize,
    goal: Goal,
    keep: usize,
) -> Search {
    beam_search(battle, prepared, budget, goal, keep, Strategy::Coverage)
}

pub fn rescue(
    battle: &Battle<'_>,
    prepared: &PreparedSquad<'_>,
    budget: usize,
    goal: Goal,
) -> Search {
    if budget == 0 {
        return Search {
            evaluations: 0,
            plans: Vec::new(),
        };
    }
    beam_search(battle, prepared, budget, goal, 1, Strategy::Rescue)
}

fn beam_search(
    battle: &Battle<'_>,
    prepared: &PreparedSquad<'_>,
    budget: usize,
    goal: Goal,
    keep: usize,
    strategy: Strategy,
) -> Search {
    let skill_variants = &prepared.skill_variants;
    let mut operators: Vec<_> = (0..skill_variants.len()).collect();
    operators.resize(battle.roster.len(), 0);
    for (id, alternates) in skill_variants.iter().enumerate() {
        operators[alternates.clone()].fill(id);
    }
    let mut counts = vec![0; battle.stage.routes.len()];
    for spawn in battle.stage.waves.iter().flat_map(|wave| &wave.spawns) {
        counts[spawn.route] += 1;
    }
    // 射程、地形和索敌类型相同的干员共享覆盖计算，评分时再计入各自练度。
    let mut profiles = CoverageGroups::new();
    for (id, op) in battle.roster[..skill_variants.len()].iter().enumerate() {
        if op.cost as f32 > battle.stage.max_dp {
            continue;
        }
        let targets = match (op.heals, op.can_attack, op.hits_air) {
            (true, _, _) => Targets::Allies,
            (_, true, true) => Targets::GroundAndAir,
            (_, true, false) => Targets::Ground,
            _ => Targets::None,
        };
        profiles
            .entry((op.placement, targets, &op.range))
            .or_default()
            .push(id);
    }
    // 必带干员在首次部署前就占用编队位及职业名额，可以整场留在待部署区。
    let baseline = Plan {
        squad: prepared.required.clone(),
        choices: Vec::new(),
        outcome: battle.run(&[]),
    };
    let mut nodes = vec![baseline];
    let mut beam = vec![0];
    let mut evaluations = 1;
    let depth_limit = prepared.max_squad.min(battle.stage.tiles.len());
    let reinforcement = battle.feedback.reinforcement();
    let reinforced = |plan: &Plan| {
        reinforcement.is_none_or(|(target, before)| {
            plan.outcome.actions.iter().filter(|action| {
                matches!(action, crate::model::Action::Deploy { at, .. } if *at < before)
            }).count() >= target.min(depth_limit)
        })
    };
    let preferred = |plan: &Plan| plan.outcome.meets(goal, battle.expected) && reinforced(plan);
    let rank = |a: &Plan, b: &Plan| {
        preferred(b).cmp(&preferred(a))
            .then_with(|| b.outcome.compare(&a.outcome, goal, battle.expected))
            .then(a.choices.cmp(&b.choices))
    };
    // 失败过的部署前缀仍可继续补人，只禁止原样返回同一套动作。
    let excluded = |plan: &Plan| {
        battle.feedback.excludes(&plan.outcome, &plan.squad, battle.roster)
    };
    let won = |plan: &Plan| preferred(plan) && !excluded(plan);
    let mut wins = usize::from(won(&nodes[0]));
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
            let proposals = proposals(
                battle,
                &nodes[parent_id],
                &counts,
                &profiles,
                &operators,
                prepared,
                count,
                strategy,
            );
            for deploy in proposals {
                let mut choices = nodes[parent_id].choices.clone();
                choices.push(deploy);
                let outcome = battle.run(&choices);
                evaluations += 1;
                tried += 1;
                if outcome.deployed < choices.len() {
                    continue;
                }
                expanded.push(nodes.len());
                let mut squad = nodes[parent_id].squad.clone();
                let base = operators[deploy.operator];
                if let Some(slot) = squad.iter_mut().find(|id| **id == base) {
                    *slot = deploy.operator;
                } else {
                    squad.push(deploy.operator);
                }
                let candidate = Plan {
                    squad,
                    choices,
                    outcome,
                };
                wins += usize::from(won(&candidate));
                nodes.push(candidate);
                if wins >= keep {
                    break;
                }
            }
            if wins >= keep {
                break;
            }
        }
        expanded.sort_by(|a, b| rank(&nodes[*a], &nodes[*b]));
        // 保留全场表现最好的分支，其余位置先考虑推迟首漏、余费充足的开局。
        // 只改变下一层候选顺序，交付时仍按统一目标排名。
        if strategy == Strategy::Rescue && expanded.len() > 1 {
            expanded[1..].sort_by(|&a, &b| {
                let left = &nodes[a].outcome;
                let right = &nodes[b].outcome;
                right
                    .first_leak
                    .unwrap_or(f64::MAX)
                    .total_cmp(&left.first_leak.unwrap_or(f64::MAX))
                    .then_with(|| right.dp_at_leak.total_cmp(&left.dp_at_leak))
            });
        }
        // 先保留不同的布防位置，再用同位置换人或换技能的分支补满搜索宽度。
        beam.clear();
        for &id in &expanded {
            if beam.iter().all(|&prev| {
                nodes[prev].choices.iter().map(|d| d.cell)
                    .ne(nodes[id].choices.iter().map(|d| d.cell))
            }) {
                beam.push(id);
                if beam.len() == 3 {
                    break;
                }
            }
        }
        for id in expanded {
            if beam.len() == 3 {
                break;
            }
            if !beam.contains(&id) {
                beam.push(id);
            }
        }
    }
    nodes.retain(|plan| !excluded(plan));
    nodes.sort_by(rank);
    nodes.truncate(keep);
    for plan in &mut nodes {
        // 零操作也需要合法队伍，搜索期间不能让兜底人选占用编队位。
        if plan.squad.is_empty() {
            plan.squad.push(0);
        }
    }
    Search {
        evaluations,
        plans: nodes,
    }
}
