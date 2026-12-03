use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use serde_json::Value;

use crate::level::{Geometry, Lane};
use crate::model::{Cell, Deploy, Direction, Placement};
use crate::roster::Operator;
use crate::simulation::attack_cells;

pub struct Losses {
    leaks: BTreeMap<String, f64>,
    deaths: BTreeSet<String>,
    pub first_loss: f64,
    visits: Vec<(String, Cell, f64, Option<Cell>, f64)>,
}

pub fn previous_formation(draft: &Value, units: &[Operator]) -> Option<Vec<Deploy>> {
    let mut members = BTreeMap::new();
    for row in draft["squad"].as_array()? {
        let id = row["charId"].as_str()?;
        let text = |key: &str| row[key].as_str().filter(|s| !s.is_empty());
        let index = units.iter().position(|op| {
            op.char_id == id
                && row["instId"] == op.inst_id
                && row["phase"] == op.phase
                && row["level"] == op.level
                && row["potentialRank"] == op.potential_rank
                && row["favorBattlePhase"] == op.favor_battle_phase
                && row["skillIndex"].as_i64().unwrap_or(-1) == i64::from(op.skill_index)
                && row["skillLevel"] == op.skill_level
                && text("skillId") == op.skill_id.as_deref()
                && text("tmplId") == op.tmpl_id.as_deref()
                && text("skinId") == Some(op.skin_id.as_str())
                && text("uniequipId") == op.module_id.as_deref()
                && row["uniequipLevel"].as_i64().unwrap_or(0) == i64::from(op.module_level)
        })?;
        if members.insert(id, index).is_some() {
            return None;
        }
    }
    let actions = draft["formation"]
        .as_array()
        .or_else(|| draft["actions"].as_array())?;
    let mut used = BTreeSet::new();
    let mut occupied = BTreeSet::new();
    actions
        .iter()
        .filter(|a| a["type"] == "deploy")
        .map(|a| {
            let operator = *members.get(a["charId"].as_str()?)?;
            let cell = Cell {
                row: a["row"].as_i64()?.try_into().ok()?,
                col: a["col"].as_i64()?.try_into().ok()?,
            };
            let direction = Direction::ALL
                .into_iter()
                .find(|dir| a["direction"] == serde_json::json!(dir))?;
            (used.insert(operator) && occupied.insert(cell)).then_some(Deploy {
                operator,
                cell,
                direction,
            })
        })
        .collect()
}

impl Losses {
    pub fn from_native(result: &Value) -> Option<Self> {
        let stats = result["statsReport"]
            .as_str()
            .or_else(|| result["report"].as_str())?;
        let raw = fs::read(stats).ok()?;
        let stored: Value = serde_json::from_slice(&raw).ok()?;
        let stats = stored.get("stats").unwrap_or(&stored);
        let mut leaks = BTreeMap::new();
        for row in stats["enemyStats"].as_array()? {
            let key = &row["Key"];
            if key["counterType"] == "REACH_EXIT" {
                leaks.insert(key["enemyId"].as_str()?.to_owned(), row["Value"].as_f64()?);
            }
        }
        let deaths = stats["charStats"]
            .as_array()?
            .iter()
            .filter(|x| x["Key"]["counterType"] == "DEAD")
            .filter_map(|x| x["Key"]["charId"].as_str().map(str::to_owned))
            .collect::<BTreeSet<_>>();
        if leaks.is_empty() && deaths.is_empty() {
            return None;
        }
        let f = &result["feedback"];
        let visits = f["enemyVisits"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| {
                Some((
                    row[0].as_str()?.to_owned(),
                    Cell {
                        row: row[1].as_i64()?.try_into().ok()?,
                        col: row[2].as_i64()?.try_into().ok()?,
                    },
                    row[3].as_f64()?,
                    row[4].as_i64().zip(row[5].as_i64()).map(|(r, c)| Cell {
                        row: r as i32,
                        col: c as i32,
                    }),
                    row[6].as_f64().unwrap_or(f64::INFINITY),
                ))
            })
            .collect();
        Some(Self {
            leaks,
            deaths,
            visits,
            first_loss: f["firstLifeLoss"]
                .as_f64()
                .or_else(|| f["completeTime"].as_f64())
                .unwrap_or(f64::INFINITY),
        })
    }
    fn importance(&self, lane: &Lane) -> f64 {
        lane.enemies
            .iter()
            .map(|id| self.leaks.get(id).copied().unwrap_or_default())
            .sum()
    }
}

fn best_position(
    map: &Geometry,
    units: &[Operator],
    plan: &[Deploy],
    i: usize,
    merit: impl Fn(&Deploy, &[Cell]) -> f64,
) -> Deploy {
    let original = plan[i];
    let op = &units[original.operator];
    let mut best = original;
    let original_range: Vec<_> = attack_cells(op, original).collect();
    let mut value = merit(&original, &original_range) * 1.04;
    for &(cell, tile) in &map.tiles {
        let occupant = plan
            .iter()
            .enumerate()
            .find(|(j, d)| *j != i && d.cell == cell);
        let can_swap = occupant.is_none_or(|(j, other)| {
            j > i
                && map
                    .tiles
                    .iter()
                    .any(|&(p, k)| p == original.cell && k.accepts(units[other.operator].placement))
        });
        if !tile.accepts(op.placement) || !can_swap {
            continue;
        }
        for direction in Direction::ALL {
            let at = Deploy {
                operator: original.operator,
                cell,
                direction,
            };
            let range: Vec<_> = attack_cells(op, at).collect();
            let score = merit(&at, &range);
            if score > value {
                value = score;
                best = at;
            }
        }
    }
    best
}
fn relocate(plan: &mut [Deploy], i: usize, dest: Deploy) {
    let old = plan[i].cell;
    if let Some(j) = plan.iter().position(|d| d.cell == dest.cell) {
        plan[j].cell = old;
    }
    plan[i] = dest;
}

#[derive(Default)]
struct Track {
    cells: BTreeSet<Cell>,
    first: Option<f64>,
}

fn distance(a: Cell, b: Cell) -> u32 {
    a.row.abs_diff(b.row) + a.col.abs_diff(b.col)
}

/// Keep the previously used team. Reassign its blocking, fire and healing to the observed methods of failure.
pub fn repair(
    map: &Geometry,
    units: &[Operator],
    base: &[Deploy],
    loss: &Losses,
) -> Option<Vec<Deploy>> {
    if base.is_empty() || !map.civilians.is_empty() {
        return None;
    }
    let mut plan = base.to_vec();
    let mut routes = Vec::new();
    let mut flights = BTreeMap::<(Cell, Cell), BTreeSet<Cell>>::new();
    let mut tracks = BTreeMap::<(Cell, Cell), Track>::new();
    let mut traffic = BTreeMap::<Cell, [f64; 2]>::new();
    let mut flying = BTreeSet::new();
    for lane in &map.routes {
        if lane.flying {
            flying.extend(lane.enemies.iter().map(String::as_str));
        }
        let weight = (0.25 + loss.importance(lane)) * (lane.count as f64).sqrt();
        if lane.cells.is_empty() {
            continue;
        }
        let mode = usize::from(lane.flying);
        for (j, &cell) in lane.cells.iter().enumerate() {
            let progress = (j + 1) as f64 / lane.cells.len() as f64;
            traffic.entry(cell).or_default()[mode] +=
                weight * (0.3 + progress) / lane.speed.max(0.25);
        }
        for &(cell, seconds) in &lane.wait_cells {
            traffic.entry(cell).or_default()[mode] += weight * seconds.min(12.0);
        }
        if !lane.flying && loss.importance(lane) > 0.0 {
            routes.push((lane, weight));
        } else if lane.flying && loss.importance(lane) > 0.0 {
            flights
                .entry((lane.cells[0], *lane.cells.last()?))
                .or_default()
                .extend(lane.cells.iter().copied());
        }
    }
    // Native paths also include dynamically routed enemies and the tiles on which they actually stalled.
    for (name, cell, seen, origin, at) in &loss.visits {
        if let Some(strength) = loss.leaks.get(name) {
            traffic.entry(*cell).or_default()[usize::from(flying.contains(name.as_str()))] +=
                strength * seen.sqrt();
            if !flying.contains(name.as_str()) {
                if let Some((lane, _)) = routes
                    .iter()
                    .filter(|(l, _)| l.enemies.contains(name))
                    .min_by_key(|(l, _)| {
                        (
                            distance(l.cells[0], origin.unwrap_or(*cell)),
                            l.cells
                                .iter()
                                .map(|p| distance(*p, *cell))
                                .min()
                                .unwrap_or_default(),
                        )
                    })
                {
                    let path = tracks
                        .entry((lane.cells[0], *lane.cells.last()?))
                        .or_default();
                    path.cells.insert(*cell);
                    let time = if at.is_finite() {
                        *at
                    } else {
                        lane.first_spawn
                    };
                    path.first = Some(path.first.unwrap_or(f64::INFINITY).min(time));
                }
            }
        }
    }
    let air = traffic.values().map(|v| v[1]).sum::<f64>();
    let ground = traffic.values().map(|v| v[0]).sum::<f64>();
    let mut uncovered = vec![1.0; routes.len()];
    let mut blockers: Vec<_> = (0..plan.len())
        .filter(|&i| {
            let o = &units[plan[i].operator];
            o.placement != Placement::Ranged
                && o.block > 0
                && o.sub_profession != "bearer"
                && o.sub_profession != "librator"
        })
        .collect();
    blockers.sort_by_key(|&i| {
        (
            i / 3,
            -units[plan[i].operator].block,
            units[plan[i].operator].cost,
        )
    });
    let urgent = loss.first_loss < 65.0;
    let observed_ground: BTreeSet<_> = loss
        .visits
        .iter()
        .filter(|(name, _, _, _, _)| {
            loss.leaks.contains_key(name) && !flying.contains(name.as_str())
        })
        .map(|(_, at, _, _, _)| *at)
        .collect();
    for (order, &i) in blockers.iter().take(if urgent { 3 } else { 1 }).enumerate() {
        if routes.is_empty() {
            break;
        }
        let defend = |d: &Deploy, range: &[Cell]| {
            if urgent && !tracks.is_empty() {
                return tracks
                    .iter()
                    .map(|((_, exit), track)| {
                        if !track.cells.contains(&d.cell) {
                            return 0.0;
                        }
                        let covered = blockers[..order]
                            .iter()
                            .any(|j| track.cells.contains(&plan[*j].cell));
                        let approach = range.iter().filter(|p| track.cells.contains(p)).count();
                        let priority = if order == 0 {
                            1.0 / (1.0 + track.first.unwrap_or_default() / 12.0)
                        } else {
                            1.0
                        };
                        priority * (1.0 + 0.10 * approach as f64)
                            / ((1.0 + 0.45 * distance(d.cell, *exit) as f64)
                                * if covered { 6.0 } else { 1.0 })
                    })
                    .sum();
            }
            let nominal: f64 = routes
                .iter()
                .enumerate()
                .map(|(j, (lane, w))| {
                    let Some(pos) = lane.cells.iter().rposition(|c| *c == d.cell) else {
                        return 0.0;
                    };
                    let progress = (pos + 1) as f64 / lane.cells.len() as f64;
                    let approach = lane.cells[..=pos]
                        .iter()
                        .rev()
                        .take(4)
                        .filter(|c| range.contains(c))
                        .count();
                    w * uncovered[j] * (0.5 + progress) * (1.0 + 0.12 * approach as f64)
                })
                .sum();
            let walk = if urgent && !observed_ground.is_empty() {
                if observed_ground.contains(&d.cell) {
                    1.0
                } else {
                    0.05
                }
            } else {
                1.0
            };
            let first = if order == 0 && urgent {
                let source = routes
                    .iter()
                    .filter(|(l, _)| l.cells.contains(&d.cell))
                    .map(|(l, _)| l.first_arrival)
                    .fold(f64::INFINITY, f64::min);
                1.0 / (1.0 + source / 18.0)
            } else {
                1.0
            };
            nominal * walk * first
        };
        let next = best_position(map, units, &plan, i, defend);
        relocate(&mut plan, i, next);
        for (j, (lane, _)) in routes.iter().enumerate() {
            if lane.cells.contains(&plan[i].cell) {
                uncovered[j] *= 0.18;
            }
        }
    }
    let mut assigned = BTreeMap::<Cell, f64>::new();
    let mut shooters: Vec<_> = (0..plan.len())
        .filter(|&i| {
            let op = &units[plan[i].operator];
            op.can_attack && !op.heals && op.placement != Placement::Melee
        })
        .collect();
    shooters.sort_by(|&a, &b| {
        let dps = |i: usize| {
            let op = &units[plan[i].operator];
            op.atk / op.attack_interval.max(0.1)
        };
        dps(b).total_cmp(&dps(a))
    });
    for i in shooters {
        let op = &units[plan[i].operator];
        let tiles = |d: &Deploy, range: &[Cell]| {
            let coverage: f64 = range
                .iter()
                .map(|c| {
                    let flow = traffic.get(c).copied().unwrap_or_default();
                    let support = blockers.iter().filter(|&&j| plan[j].cell == *c).count() as f64;
                    let air_fire = if op.hits_air { flow[1] } else { 0.0 };
                    (flow[0] * (1.0 + support * 2.5) + air_fire)
                        / (1.0 + assigned.get(c).copied().unwrap_or_default())
                })
                .sum();
            if op.hits_air && !flights.is_empty() {
                let minimum = flights
                    .values()
                    .map(|p| range.iter().filter(|c| p.contains(c)).count())
                    .min()
                    .unwrap_or_default();
                let support = blockers
                    .iter()
                    .filter(|&&j| range.contains(&plan[j].cell))
                    .count() as f64;
                let original = 1.0 / (1.0 + distance(d.cell, base[i].cell) as f64);
                return 8.0 * (minimum as f64).min(3.0)
                    + support.min(2.0) * 0.75
                    + original * 0.4
                    + coverage / (ground + air).max(1.0);
            }
            // For a late breach, keep the established field unless relocation has a clear advantage.
            coverage
                * if !urgent && d.cell == base[i].cell {
                    1.45
                } else {
                    1.0
                }
        };
        let next = best_position(map, units, &plan, i, tiles);
        relocate(&mut plan, i, next);
        for c in attack_cells(op, plan[i]) {
            *assigned.entry(c).or_default() += 0.65;
        }
    }
    let mut cared = BTreeSet::new();
    let moved_front = blockers.iter().any(|&i| plan[i].cell != base[i].cell);
    for i in 0..plan.len() {
        if !units[plan[i].operator].heals || (loss.deaths.is_empty() && !moved_front) {
            continue;
        }
        let care = |_: &Deploy, range: &[Cell]| {
            plan.iter()
                .filter(|d| range.contains(&d.cell))
                .map(|d| {
                    let o = &units[d.operator];
                    let hurt = if loss.deaths.contains(&o.char_id) {
                        3.0
                    } else {
                        1.0
                    };
                    let frontline = if o.placement == Placement::Melee {
                        1.7
                    } else {
                        1.0
                    };
                    hurt * frontline / (if cared.contains(&d.cell) { 2.0 } else { 1.0 })
                })
                .sum()
        };
        let next = best_position(map, units, &plan, i, care);
        relocate(&mut plan, i, next);
        cared.extend(attack_cells(&units[plan[i].operator], plan[i]));
    }
    if loss.first_loss < 65.0 && !blockers.is_empty() {
        let first = blockers[0];
        let opener = *blockers.iter().min_by_key(|&&i| {
            let o = &units[plan[i].operator];
            (
                f64::from(o.cost) > map.initial_dp,
                o.cost.max(1) * 3 / o.block.max(1),
                i,
            )
        })?;
        if first != opener || opener > 0 {
            let d = plan.remove(opener);
            plan.insert(0, d);
        }
    } else if air > ground && plan.len() > 1 {
        if let Some(i) = plan.iter().position(|d| {
            let o = &units[d.operator];
            o.hits_air && o.can_attack && !o.heals
        }) {
            if i > 1 {
                let d = plan.remove(i);
                plan.insert(1, d);
            }
        }
    }
    Some(plan)
}
