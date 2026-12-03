use crate::level::{Geometry, Lane};
use crate::model::{Cell, Deploy, Direction, Placement};
use crate::roster::{DpUpkeep, Operator};
use crate::simulation::attack_cells;
use dtnext_data::Package;
use std::collections::{BTreeMap, BTreeSet};

struct Threat<'a> {
    lane: &'a Lane,
    visits: Vec<(Cell, f64, f64)>,
    weight: f64,
}

fn threats(map: &Geometry) -> Vec<Threat<'_>> {
    let first = map
        .routes
        .iter()
        .filter(|r| !r.flying)
        .map(|r| r.first_arrival)
        .fold(f64::INFINITY, f64::min);
    if !first.is_finite() {
        return Vec::new();
    }
    let span = map
        .routes
        .iter()
        .filter(|r| !r.flying && r.first_arrival == first)
        .map(|r| r.first_arrival - r.first_spawn)
        .fold(1.0, f64::max);
    let mut threats = Vec::new();
    for lane in &map.routes {
        if lane.first_arrival > first + span * 2.25 || lane.speed <= 0.0 || lane.cells.is_empty() {
            continue;
        }
        let mut at = lane.first_spawn;
        let mut visits = Vec::new();
        for pair in lane.cells.windows(2) {
            let (p, q) = (pair[0], pair[1]);
            let distance = (f64::from(q.row - p.row)).hypot(f64::from(q.col - p.col));
            let end = at + distance / lane.speed;
            visits.push((p, at, end));
            at = end;
        }
        let delay = (lane.first_arrival - first).max(0.0) / span;
        let weight = (lane.count as f64).sqrt() / (1.0 + delay * delay);
        threats.push(Threat {
            lane,
            visits,
            weight,
        });
    }
    threats.sort_by(|a, b| a.lane.first_arrival.total_cmp(&b.lane.first_arrival));
    threats
}

fn ready(map: &Geometry, cost: i32) -> f64 {
    let deficit = (f64::from(cost) - map.initial_dp).max(0.0);
    if deficit == 0.0 {
        0.0
    } else if map.dp_interval > 0.0 {
        deficit * map.dp_interval
    } else {
        f64::INFINITY
    }
}

fn damage(op: &Operator, lane: &Lane) -> f64 {
    if !op.can_attack || op.heals || (lane.flying && !op.hits_air) {
        return 0.0;
    }
    let hit = if op.arts {
        op.atk * (1.0 - lane.res / 100.0).clamp(0.05, 1.0)
    } else {
        (op.atk - lane.def).max(0.05 * op.atk)
    };
    let area = if matches!(
        op.sub_profession.as_str(),
        "centurion" | "reaper" | "spreadshooter" | "splashcaster"
    ) {
        f64::from(op.block.max(2)).sqrt()
    } else {
        1.0
    };
    hit * area / op.attack_interval.max(0.1)
}

struct Position {
    deploy: Deploy,
    range: Vec<Cell>,
    // One interval per visited tile keeps repeated passes through the same range distinct.
    windows: Vec<Vec<(f64, f64)>>,
    block_window: Vec<Option<(f64, f64)>>,
}

fn positions(
    pkg: &Package,
    map: &Geometry,
    units: &[Operator],
    threats: &[Threat<'_>],
    base: &[Deploy],
) -> Vec<Position> {
    let mut out = Vec::new();
    let variants: BTreeSet<_> = base.iter().map(|d| d.operator).collect();
    let base_cost: f64 = base.iter().map(|d| f64::from(units[d.operator].cost)).sum();
    let income = if map.dp_interval > 0.0 {
        map.dp_interval.recip()
    } else {
        0.0
    };
    let mut ready_actors: Vec<_> = units
        .iter()
        .enumerate()
        .filter(|(i, op)| {
            let upkeep = crate::proposals::merchant_upkeep(pkg, op).map_or(0.0, DpUpkeep::rate);
            let extra_cost = if variants.contains(i) {
                0.0
            } else {
                f64::from(op.cost)
            };
            !map.excluded.contains(&op.char_id)
                && f64::from(op.cost) <= map.max_dp
                && op.can_attack
                && !op.heals
                && (upkeep == 0.0
                    || upkeep < income
                    || base.len() == 1
                    || base_cost + extra_cost <= map.initial_dp)
        })
        .map(|(i, op)| {
            let power = threats
                .iter()
                .map(|t| t.weight * damage(op, t.lane))
                .sum::<f64>();
            let rank = power * (1.0 + 0.18 * f64::from(op.block.max(0)))
                / (1.0 + ready(map, op.cost) / threats[0].lane.first_arrival.max(1.0));
            (i, rank)
        })
        .collect();
    ready_actors.sort_by(|&(a, ra), &(b, rb)| {
        rb.total_cmp(&ra)
            .then_with(|| variants.contains(&b).cmp(&variants.contains(&a)))
    });
    let mut unique = BTreeSet::new();
    let mut count = [0; 2];
    for (operator, _) in ready_actors {
        let op = &units[operator];
        let kind = usize::from(op.placement == Placement::Ranged);
        if !unique.insert(&op.char_id) || count[kind] == 20 {
            continue;
        }
        count[kind] += 1;
        for &(cell, placement) in &map.tiles {
            if !placement.accepts(op.placement) {
                continue;
            }
            let mut seen = BTreeSet::new();
            for direction in Direction::ALL {
                let deploy = Deploy {
                    operator,
                    cell,
                    direction,
                };
                let mut range: Vec<_> = attack_cells(op, deploy).collect();
                range.sort_unstable();
                if !seen.insert(range.clone()) {
                    continue;
                }
                let mut windows = Vec::new();
                let mut block_window = Vec::new();
                for t in threats {
                    windows.push(
                        t.visits
                            .iter()
                            .filter(|(p, _, _)| range.binary_search(p).is_ok())
                            .map(|(_, a, b)| (*a, *b))
                            .collect(),
                    );
                    let block =
                        if !t.lane.flying && op.placement != Placement::Ranged && op.block > 0 {
                            t.visits
                                .iter()
                                .find(|(p, _, _)| *p == cell)
                                .map(|(_, a, b)| (*a, *b))
                        } else {
                            None
                        };
                    block_window.push(block);
                }
                out.push(Position {
                    deploy,
                    range,
                    windows,
                    block_window,
                });
            }
        }
    }
    out
}

fn contribution(
    op: &Operator,
    position: &Position,
    threat: &Threat<'_>,
    lane: usize,
    at: f64,
) -> (f64, f64) {
    let visible: f64 = position.windows[lane]
        .iter()
        .map(|&(a, b)| (b - a.max(at)).max(0.0))
        .sum();
    let shots = damage(op, threat.lane) * visible / threat.lane.hp.max(1.0);
    let hold = position.block_window[lane]
        .filter(|&(_, end)| at <= end)
        .map_or(0.0, |_| {
            let block = if op.sub_profession == "bearer" {
                0.35
            } else {
                f64::from(op.block)
            };
            let bulk = (op.hp * (1.0 + op.def / threat.lane.hp.sqrt().max(1.0))).ln_1p();
            block * bulk / 10.0
        });
    (shots, hold)
}

fn overlap(a: &Position, b: &Position) -> bool {
    a.range.binary_search(&b.deploy.cell).is_ok()
}

pub fn repair(
    pkg: &Package,
    map: &Geometry,
    units: &[Operator],
    base: &[Deploy],
    iteration: usize,
) -> Vec<Deploy> {
    let threats = threats(map);
    let cap = base.len().min(map.deploy_limit);
    if cap == 0 || threats.is_empty() {
        return base[..cap].to_vec();
    }
    let positions = positions(pkg, map, units, &threats, base);
    let mut openers = Vec::new();
    for (index, p) in positions.iter().enumerate() {
        let op = &units[p.deploy.operator];
        let at = ready(map, op.cost);
        let mut score = 0.0;
        let mut holds = false;
        for (i, t) in threats.iter().enumerate() {
            let (shots, hold) = contribution(op, p, t, i, at);
            if hold > 0.0 {
                holds = true;
            }
            score += t.weight * (shots.min(1.5) + hold.min(1.8));
        }
        if !holds || !at.is_finite() {
            continue;
        }
        let vanguard = op.profession == "PIONEER" && iteration % 2 == 0;
        score *= if vanguard { 1.22 } else { 1.0 };
        score /= 1.0
            + at / threats
                .iter()
                .map(|t| t.lane.first_arrival)
                .fold(f64::INFINITY, f64::min)
                .max(1.0);
        openers.push((score, index));
    }
    openers.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut distinct = BTreeMap::new();
    openers.retain(|(_, i)| {
        let p = &positions[*i];
        let n = distinct
            .entry((&units[p.deploy.operator].char_id, p.deploy.cell))
            .or_insert(0);
        *n += 1;
        *n <= 2
    });
    let Some(&(_, best_single)) = openers.first() else {
        return base.to_vec();
    };
    let mut pair = (best_single, None);
    let mut best = f64::NEG_INFINITY;
    if cap > 1 {
        for &(single_score, a) in openers.iter().take(20) {
            let p = &positions[a];
            let first = &units[p.deploy.operator];
            let at = ready(map, first.cost);
            let defended: Vec<_> = threats
                .iter()
                .enumerate()
                .map(|(i, t)| contribution(first, p, t, i, at))
                .collect();
            for (b, q) in positions.iter().enumerate() {
                let second = &units[q.deploy.operator];
                if p.deploy.cell == q.deploy.cell || first.char_id == second.char_id {
                    continue;
                }
                let next = ready(map, first.cost.saturating_add(second.cost));
                if !next.is_finite() {
                    continue;
                }
                let mut score = single_score * 0.15;
                let mut shift = false;
                for (i, t) in threats.iter().enumerate() {
                    let (s1, b1) = defended[i];
                    let (s2, b2) = contribution(second, q, t, i, next);
                    shift |= s2 > 0.0 || b2 > 0.0 || b1 > 0.0 && overlap(q, p);
                    let fighting_time = (t.lane.first_arrival - next).max(0.0);
                    let assist = if b1 > 0.0 && overlap(q, p) {
                        damage(second, t.lane) * fighting_time / t.lane.hp.max(1.0)
                    } else {
                        0.0
                    };
                    let coverage = s1 + s2 + assist + (b1 + b2).min(2.0);
                    score += t.weight * (coverage.min(1.0) * 2.2 + coverage.min(3.0) * 0.55);
                }
                if !shift {
                    continue;
                }
                score /= 1.0 + 0.22 * next / threats[0].lane.first_arrival.max(1.0);
                if score > best {
                    best = score;
                    pair = (a, Some(b));
                }
            }
        }
    }
    let mut out = vec![positions[pair.0].deploy];
    if let Some(b) = pair.1 {
        out.push(positions[b].deploy);
    }
    let mut actors: BTreeSet<_> = out
        .iter()
        .map(|d| units[d.operator].char_id.as_str())
        .collect();
    let mut cells: BTreeSet<_> = out.iter().map(|d| d.cell).collect();
    for &old in base {
        if out.len() == cap {
            break;
        }
        let op = &units[old.operator];
        if actors.contains(op.char_id.as_str()) {
            continue;
        }
        let cell = if !cells.contains(&old.cell) {
            old.cell
        } else {
            let reserve = map
                .tiles
                .iter()
                .filter(|(pos, kind)| {
                    !cells.contains(pos)
                        && kind.accepts(op.placement)
                        && !base.iter().any(|other| {
                            other.cell == *pos
                                && !actors.contains(units[other.operator].char_id.as_str())
                        })
                })
                .min_by_key(|(p, _)| p.row.abs_diff(old.cell.row) + p.col.abs_diff(old.cell.col));
            let Some(&(pos, _)) = reserve else {
                continue;
            };
            pos
        };
        cells.insert(cell);
        actors.insert(op.char_id.as_str());
        out.push(Deploy { cell, ..old });
    }
    out
}
