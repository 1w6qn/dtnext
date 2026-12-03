use crate::level::{Geometry, Lane};
use crate::model::{Cell, Deploy, Direction, Placement};
use crate::roster::{DpUpkeep, Operator};
use crate::simulation::attack_cells;
use dtnext_data::Package;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

struct Threat<'a> {
    lane: &'a Lane,
    visits: Vec<(Cell, f64, f64)>,
    weight: f64,
}

fn threats(map: &Geometry, pressure: bool) -> Vec<Threat<'_>> {
    let first = map
        .routes
        .iter()
        .filter(|r| if pressure { !r.harmless } else { !r.flying })
        .map(|r| r.first_arrival)
        .fold(f64::INFINITY, f64::min);
    if !first.is_finite() {
        return Vec::new();
    }
    let span = map
        .routes
        .iter()
        .filter(|r| (if pressure { !r.harmless } else { !r.flying }) && r.first_arrival == first)
        .map(|r| r.first_arrival - r.first_spawn)
        .fold(1.0, f64::max);
    let mut threats = Vec::new();
    for lane in &map.routes {
        if lane.first_arrival > first + span * 2.25 || lane.speed <= 0.0 || lane.cells.is_empty() {
            continue;
        }
        let mut at = lane.first_spawn;
        let mut visits = Vec::new();
        let mut waits: BTreeMap<_, _> = if pressure {
            lane.wait_cells.iter().copied().collect()
        } else {
            BTreeMap::new()
        };
        for pair in lane.cells.windows(2) {
            let (p, q) = (pair[0], pair[1]);
            let distance = (f64::from(q.row - p.row)).hypot(f64::from(q.col - p.col));
            let end = at + distance / lane.speed + waits.remove(&p).unwrap_or_default();
            visits.push((p, at, end));
            at = end;
        }
        if pressure && at > lane.first_spawn {
            let span = (lane.first_arrival - lane.first_spawn) / (at - lane.first_spawn);
            for (_, start, end) in &mut visits {
                *start = lane.first_spawn + (*start - lane.first_spawn) * span;
                *end = lane.first_spawn + (*end - lane.first_spawn) * span;
            }
        }
        let delay = (lane.first_arrival - first).max(0.0) / span;
        let mut weight = (lane.count as f64).sqrt() / (1.0 + delay * delay);
        if pressure && lane.harmless {
            weight *= 0.15;
        }
        threats.push(Threat {
            lane,
            visits,
            weight,
        });
    }
    threats.sort_by(|a, b| {
        (pressure && a.lane.harmless)
            .cmp(&(pressure && b.lane.harmless))
            .then_with(|| a.lane.first_arrival.total_cmp(&b.lane.first_arrival))
    });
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

#[derive(Clone, Copy)]
struct OpeningSkill<'a> {
    wait: f64,
    duration: f64,
    reactive: bool,
    attack: f64,
    attack_rate: f64,
    arts: bool,
    hits_air: bool,
    range: Option<&'a [Cell]>,
    dp: f64,
    dp_delay: f64,
}

#[derive(Deserialize)]
struct SkillRange {
    grids: Vec<Cell>,
}

impl<'a> OpeningSkill<'a> {
    fn read(
        pkg: &Package,
        op: &Operator,
        ranges: &'a BTreeMap<String, SkillRange>,
    ) -> Option<Self> {
        let row = pkg
            .record("skill_table", "Skills", op.skill_id.as_deref()?)?
            .list("Levels")?
            .table(usize::try_from(op.skill_level - 1).ok()?)?;
        let board = row.list("Blackboard");
        let value = |keys: &[&str], default: f64| {
            keys.iter()
                .find_map(|key| {
                    let board = board.as_ref()?;
                    (0..board.len()).find_map(|i| {
                        let item = board.table(i)?;
                        (item.str("Key")? == *key)
                            .then(|| f64::from(item.f32("Value").unwrap_or_default()))
                    })
                })
                .unwrap_or(default)
        };
        let interval = op.attack_interval.max(0.1);
        let sp = row.table("SpData")?;
        let sp_type = sp.i64("SpType").unwrap_or_default();
        let needed = (sp.i64("SpCost").unwrap_or_default() - sp.i64("InitSp").unwrap_or_default())
            .max(0) as f64;
        let wait = needed
            * match sp_type {
                2 => interval,
                4 => 2.5,
                _ => 1.0,
            };
        let text = row.str("Description").unwrap_or_default();
        let raw_duration = f64::from(row.f32("Duration").unwrap_or_default());
        let duration = raw_duration.max(interval * value(&["attack@trigger_time"], 1.0));
        let scale = value(&["attack@atk_scale", "atk_scale"], 1.0).clamp(0.1, 10.0);
        let attack = op.atk * ((1.0 + value(&["atk", "attack@atk"], 0.0)) * scale).clamp(0.1, 12.0);
        let hits = value(&["attack@times", "times"], 1.0).clamp(1.0, 8.0);
        let speed =
            (1.0 + value(&["attack_speed"], 0.0) / op.attack_speed.max(1.0)).clamp(0.1, 4.0);
        let active_only = row.i64("SkillType") == Some(1)
            && matches!(op.sub_profession.as_str(), "librator" | "phalanx");
        let attack_rate = if (!op.can_attack && !active_only)
            || ["停止攻击", "不再攻击", "不进行攻击", "攻击变为治疗"]
                .iter()
                .any(|verb| text.contains(verb))
        {
            0.0
        } else {
            hits * speed / (interval + value(&["base_attack_time"], 0.0)).max(interval * 0.4)
        };
        let dp = if sp_type == 1
            && text.contains("部署费用")
            && ["获得", "回复", "恢复"]
                .iter()
                .any(|verb| text.contains(verb))
        {
            value(&["cost", "value"], 0.0).max(0.0)
        } else {
            0.0
        };
        Some(Self {
            wait,
            duration,
            reactive: needed > 0.0 && matches!(sp_type, 2 | 4),
            attack,
            attack_rate,
            arts: op.arts || text.contains("法术伤害"),
            hits_air: op.hits_air
                || (active_only && op.profession == "CASTER")
                || ["可以攻击空中单位", "可以攻击到空中敌人"]
                    .iter()
                    .any(|rule| text.contains(rule)),
            range: row
                .str("RangeId")
                .and_then(|id| ranges.get(id))
                .map(|r| r.grids.as_slice()),
            dp,
            dp_delay: if text.contains("立即") {
                0.0
            } else {
                raw_duration.max(0.0)
            },
        })
    }

    fn dps(self, op: &Operator, lane: &Lane) -> f64 {
        if op.heals || lane.flying && !self.hits_air {
            return 0.0;
        }
        let hit = if self.arts {
            self.attack * (1.0 - lane.res / 100.0).clamp(0.05, 1.0)
        } else {
            (self.attack - lane.def).max(0.05 * self.attack)
        };
        hit * self.attack_rate
    }
}

struct Position {
    deploy: Deploy,
    range: Vec<Cell>,
    // One interval per visited tile keeps repeated passes through the same range distinct.
    windows: Vec<Vec<(f64, f64)>>,
    skill_windows: Option<Vec<Vec<(f64, f64)>>>,
    block_window: Vec<Option<(f64, f64)>>,
}

fn positions(
    pkg: &Package,
    map: &Geometry,
    units: &[Operator],
    threats: &[Threat<'_>],
    base: &[Deploy],
    opening_skills: &[Option<OpeningSkill<'_>>],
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
                && (op.can_attack
                    || opening_skills
                        .get(*i)
                        .copied()
                        .flatten()
                        .is_some_and(|s| s.attack_rate > 0.0))
                && !op.heals
                && (upkeep == 0.0
                    || upkeep < income
                    || base.len() == 1
                    || base_cost + extra_cost <= map.initial_dp)
        })
        .map(|(i, op)| {
            let earliest = ready(map, op.cost);
            let skill = opening_skills.get(i).copied().flatten();
            let power = threats
                .iter()
                .map(|t| {
                    let dps = damage(op, t.lane);
                    let boost = skill
                        .filter(|skill| earliest + skill.wait < t.lane.first_arrival)
                        .map_or(0.0, |skill| (skill.dps(op, t.lane) - dps).max(0.0));
                    t.weight * (dps + 0.45 * boost)
                })
                .sum::<f64>();
            let rank = power * (1.0 + 0.18 * f64::from(op.block.max(0)))
                / (1.0 + earliest / threats[0].lane.first_arrival.max(1.0));
            let rank = rank
                + skill.map_or(0.0, |skill| {
                    if earliest + skill.wait + skill.dp_delay < threats[0].lane.first_arrival {
                        36.0 * skill.dp
                    } else {
                        0.0
                    }
                });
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
        let skill = opening_skills.get(operator).copied().flatten();
        let kind = usize::from(op.placement == Placement::Ranged);
        if !unique.insert((
            &op.char_id,
            opening_skills.get(operator).map(|_| op.skill_index),
        )) || count[kind] == 20
        {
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
                let skill_range = skill
                    .and_then(|skill| skill.range)
                    .map(|offsets| {
                        let mut cells: Vec<_> = offsets
                            .iter()
                            .map(|&offset| {
                                let delta = direction.offset(offset);
                                Cell {
                                    row: cell.row + delta.row,
                                    col: cell.col + delta.col,
                                }
                            })
                            .collect();
                        cells.sort_unstable();
                        cells
                    })
                    .filter(|cells| *cells != range);
                if !seen.insert((range.clone(), skill_range.clone())) {
                    continue;
                }
                let exposure = |t: &Threat<'_>, cells: &[Cell]| {
                    t.visits
                        .iter()
                        .filter(|(p, _, _)| cells.binary_search(p).is_ok())
                        .map(|(_, a, b)| (*a, *b))
                        .collect()
                };
                let mut windows = Vec::new();
                let mut block_window = Vec::new();
                for t in threats {
                    windows.push(exposure(t, &range));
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
                    skill_windows: skill_range
                        .map(|cells| threats.iter().map(|t| exposure(t, &cells)).collect()),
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

fn pressure_contribution(
    op: &Operator,
    position: &Position,
    threat: &Threat<'_>,
    lane: usize,
    at: f64,
    skill: Option<OpeningSkill<'_>>,
) -> (f64, f64) {
    let (shots, hold) = contribution(op, position, threat, lane, at);
    let opening = position.windows[lane]
        .iter()
        .find(|(_, end)| *end > at)
        .map_or(f64::INFINITY, |&(start, _)| start.max(at));
    let extra = skill.map_or(0.0, |skill| {
        let armed = if skill.reactive { opening } else { at } + skill.wait;
        let skill_window = |intervals: &[(f64, f64)]| {
            intervals
                .iter()
                .map(|&(start, end)| (end - start.max(armed)).max(0.0))
                .sum::<f64>()
                .min(skill.duration)
        };
        let exposure = skill_window(
            position
                .skill_windows
                .as_ref()
                .map_or(&position.windows[lane], |v| &v[lane]),
        );
        let base = skill_window(&position.windows[lane]);
        (skill.dps(op, threat.lane) * exposure - damage(op, threat.lane) * base).max(0.0)
            / threat.lane.hp.max(1.0)
    });
    (shots + extra, if op.can_attack { hold } else { 0.0 })
}

fn support_ready(
    map: &Geometry,
    first: &Operator,
    second: &Operator,
    skill: Option<OpeningSkill<'_>>,
) -> f64 {
    let cost = first.cost.saturating_add(second.cost);
    let without_skill = ready(map, cost);
    skill
        .filter(|skill| skill.dp >= 1.0)
        .map_or(without_skill, |skill| {
            let earned = ready(map, first.cost) + skill.wait + skill.dp_delay;
            without_skill.min(earned.max(ready(map, cost.saturating_sub(skill.dp.floor() as i32))))
        })
}

pub fn repair_pressure(
    pkg: &Package,
    map: &Geometry,
    units: &[Operator],
    base: &[Deploy],
    iteration: usize,
) -> Vec<Deploy> {
    let threats = threats(map, true);
    let cap = base.len().min(map.deploy_limit).min(map.squad_limit);
    if cap == 0 || threats.is_empty() {
        return base[..cap].to_vec();
    }
    let ranges = pkg
        .table("range_table")
        .and_then(|table| table.json.as_ref())
        .and_then(|json| serde_json::from_slice(json).ok())
        .unwrap_or_default();
    let skills: Vec<_> = units
        .iter()
        .map(|op| OpeningSkill::read(pkg, op, &ranges))
        .collect();
    let positions = positions(pkg, map, units, &threats, base, &skills);
    let deadline = threats[0].lane.first_arrival.max(1.0);
    let hold_weight = [0.75, 0.3, 0.55][iteration % 3];
    let economy_weight = [0.06, 0.03, 0.12][iteration % 3];
    let credit = units
        .iter()
        .zip(&skills)
        .filter_map(|(op, skill)| {
            let skill = (*skill)?;
            (!map.excluded.contains(&op.char_id)
                && f64::from(op.cost) <= map.max_dp
                && ready(map, op.cost) + skill.wait + skill.dp_delay < deadline)
                .then_some(skill.dp.floor() as i32)
        })
        .max()
        .unwrap_or(0);
    let mut ranked = Vec::new();
    let mut supports = Vec::new();
    for (idx, pos) in positions.iter().enumerate() {
        let op = &units[pos.deploy.operator];
        let at = ready(map, op.cost);
        let skill = skills[pos.deploy.operator];
        let effort = |at| {
            threats
                .iter()
                .enumerate()
                .map(|(lane, threat)| {
                    let (shots, hold) = pressure_contribution(op, pos, threat, lane, at, skill);
                    threat.weight * (shots.min(2.0) + hold_weight * hold.min(1.8))
                })
                .sum::<f64>()
        };
        let supported_at = ready(map, op.cost.saturating_sub(credit));
        if supported_at < deadline {
            let support = effort(supported_at);
            if support > 0.0 {
                supports.push((support / (1.0 + supported_at / deadline), idx));
            }
            if at < deadline {
                let effort = if at == supported_at {
                    support
                } else {
                    effort(at)
                };
                let funding = skill.map_or(0.0, |skill| {
                    skill.dp * (1.0 - (at + skill.wait + skill.dp_delay) / deadline).max(0.0)
                });
                let score = (effort + economy_weight * funding) / (1.0 + at / deadline);
                if score > 0.0 {
                    ranked.push((score, idx));
                }
            }
        }
    }
    for choices in [&mut ranked, &mut supports] {
        choices.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut per_actor = BTreeMap::new();
        choices.retain(|&(_, idx)| {
            let actor = positions[idx].deploy.operator;
            let count = per_actor.entry(actor).or_insert(0);
            *count += 1;
            *count <= 5
        });
    }
    let mut best_by_first = BTreeMap::<&str, (f64, usize, Option<usize>)>::new();
    for &(first_score, a) in ranked.iter().take(100) {
        let p = &positions[a];
        let first = &units[p.deploy.operator];
        let at = ready(map, first.cost);
        let first_skill = skills[p.deploy.operator];
        let entry = best_by_first
            .entry(&first.char_id)
            .or_insert((first_score, a, None));
        if cap == 1 {
            continue;
        }
        let defended: Vec<_> = threats
            .iter()
            .enumerate()
            .map(|(lane, threat)| pressure_contribution(first, p, threat, lane, at, first_skill))
            .collect();
        for &(_, b) in &supports {
            let q = &positions[b];
            let second = &units[q.deploy.operator];
            if p.deploy.cell == q.deploy.cell || first.char_id == second.char_id {
                continue;
            }
            let next = support_ready(map, first, second, first_skill);
            if next >= deadline {
                continue;
            }
            let mut score = 0.3 * first_score;
            let mut contributes = false;
            for (i, threat) in threats.iter().enumerate() {
                let (s1, b1) = defended[i];
                let (s2, b2) =
                    pressure_contribution(second, q, threat, i, next, skills[q.deploy.operator]);
                let assist = if b1 > 0.0 && overlap(q, p) {
                    damage(second, threat.lane) * (threat.lane.first_arrival - next).max(0.0)
                        / threat.lane.hp.max(1.0)
                } else {
                    0.0
                };
                contributes |= s2 > 0.0 || b2 > 0.0 || assist > 0.0;
                let hits = s1 + s2 + assist;
                let hold = (b1 + b2).min(2.0);
                score +=
                    threat.weight * (hits.min(1.0) + hits.min(3.0) * 0.35 + hold * hold_weight);
            }
            if !contributes {
                continue;
            }
            score /= 1.0 + 0.3 * next / deadline;
            if score > entry.0 {
                *entry = (score, a, Some(b));
            }
        }
    }
    let mut starts: Vec<_> = best_by_first.into_values().collect();
    starts.sort_by(|a, b| b.0.total_cmp(&a.0));
    let variety = starts.len().min(8);
    let Some(&(_, first, second)) = starts.get((iteration / 3) % variety.max(1)) else {
        return base[..cap].to_vec();
    };
    let mut opening = vec![positions[first].deploy];
    opening.extend(second.map(|i| positions[i].deploy));
    fill_formation(map, units, base, cap, opening)
}

pub fn repair(
    pkg: &Package,
    map: &Geometry,
    units: &[Operator],
    base: &[Deploy],
    iteration: usize,
) -> Vec<Deploy> {
    let threats = threats(map, false);
    let cap = base.len().min(map.deploy_limit);
    if cap == 0 || threats.is_empty() {
        return base[..cap].to_vec();
    }
    let positions = positions(pkg, map, units, &threats, base, &[]);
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
    fill_formation(map, units, base, cap, out)
}

fn fill_formation(
    map: &Geometry,
    units: &[Operator],
    base: &[Deploy],
    cap: usize,
    mut out: Vec<Deploy>,
) -> Vec<Deploy> {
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
