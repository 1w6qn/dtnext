use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use dtnext_data::Package;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::level::Geometry;
use crate::model::{Cell, Deploy, Direction, Placement};
use crate::roster::Operator;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Job {
    Income,
    Ammo,
    Mobile,
    Arts,
    Medic,
    Block,
    Sweeper,
    Resist,
    GroupHeal,
    Spare,
}

const BASE: [Job; 9] = [
    Job::Income,
    Job::Ammo,
    Job::Mobile,
    Job::Arts,
    Job::Medic,
    Job::Block,
    Job::Sweeper,
    Job::Resist,
    Job::GroupHeal,
];

#[derive(Deserialize)]
struct Range {
    grids: Vec<Cell>,
}

struct Kit {
    score: [f64; 10],
    skill_range: Vec<Cell>,
    manual: bool,
    global_range: bool,
}

fn kit(pkg: &Package, op: &Operator, ranges: &BTreeMap<String, Range>) -> Kit {
    let skill = op
        .skill_id
        .as_deref()
        .and_then(|id| pkg.record("skill_table", "Skills", id))
        .and_then(|s| s.list("Levels"))
        .and_then(|s| s.table(usize::try_from(op.skill_level - 1).ok()?));
    let mut board = BTreeMap::new();
    if let Some(rows) = skill.and_then(|s| s.list("Blackboard")) {
        for i in 0..rows.len() {
            if let Some(r) = rows.table(i) {
                if let (Some(k), Some(v)) = (r.str("Key"), r.f32("Value")) {
                    board.insert(k, f64::from(v));
                }
            }
        }
    }
    let bb = |key: &str| board.get(key).copied().unwrap_or(0.0);
    let sp = skill.and_then(|s| s.table("SpData"));
    let warm = (sp.and_then(|s| s.i64("SpCost")).unwrap_or(0)
        - sp.and_then(|s| s.i64("InitSp")).unwrap_or(0))
    .max(0) as f64;
    let manual = skill.and_then(|s| s.i64("SkillType")) == Some(1);
    let desc = skill.and_then(|s| s.str("Description")).unwrap_or_default();
    let radius = skill
        .and_then(|s| s.str("RangeId"))
        .and_then(|id| ranges.get(id));
    let skill_range = radius
        .map(|r| r.grids.clone())
        .unwrap_or_else(|| op.range.clone());
    let sub = op.sub_profession.as_str();
    let class = op.profession.as_str();
    let mut score = [0.0; 10];
    let atk = op.atk * (1.0 + bb("atk"));
    let hit_rate = op.attack_interval.max(0.25);
    let targets = bb("attack@max_target").max(bb("max_target"));
    let reach = (op.range.len() as f64).sqrt();
    if sub == "bearer" && manual && bb("cost") > 0.0 {
        score[Job::Income as usize] = bb("value").max(bb("cost"))
            / (warm + f64::from(op.cost)).max(1.0)
            * (1.0 + 0.06 * f64::from(op.skill_level));
    }
    if op.placement == Placement::Ranged
        && (bb("attack@trigger_time") > 0.0 || desc.contains("弹药"))
    {
        // The per-attack projectile multiplier and lingering secondary attackers are separate.
        score[Job::Ammo as usize] =
            atk * bb("attack@atk_scale_3").max(1.0) * reach * (1.0 + 0.2 * bb("max_cnt"))
                / (hit_rate * (0.7 + warm / 70.0));
    }
    if sub == "agent" && manual && bb("cost") > 0.0 {
        score[Job::Mobile as usize] =
            atk * (1.0 + bb("attack@steal_atk_speed_max") / 100.0) / (1.0 + warm / 15.0);
    }
    if class == "CASTER" && manual && targets >= 2.0 {
        let projectile_defense = board
            .get("projectile_move_scale")
            .map_or(1.0, |scale| 1.0 + 1.5 * (1.0 - scale.clamp(0.0, 1.0)));
        let duration = skill
            .and_then(|s| s.f32("Duration"))
            .map(f64::from)
            .unwrap_or(1.0)
            .max(1.0);
        score[Job::Arts as usize] = atk
            * (targets.min(10.0) * duration).sqrt()
            * projectile_defense
            * f64::from(op.skill_level)
            / ((hit_rate + bb("base_attack_time")).max(0.3) * (1.0 + warm / 40.0));
    }
    if class == "MEDIC" && op.skill_index == 0 && !matches!(sub, "incantationmedic" | "physician") {
        score[Job::Medic as usize] = atk * reach * if sub == "wandermedic" { 2.0 } else { 1.0 };
    }
    if class == "TANK" && !matches!(sub, "duelist" | "fortress" | "unyield") {
        let heal = bb("heal_scale").max(bb("atk_to_hp_recovery_ratio"));
        score[Job::Block as usize] =
            (op.hp + 3.0 * op.def) * (1.0 + 0.6 * heal.min(1.5)) * (1.0 + bb("def").min(0.4))
                / (1.0 + warm / 180.0);
    }
    if class == "WARRIOR" && manual && targets >= 3.0 && bb("hp_ratio") == 0.0 {
        let trait_attack = pkg
            .record("character_table", "Characters", &op.char_id)
            .and_then(|r| r.table("Trait"))
            .and_then(|r| r.list("Candidates"))
            .and_then(|rows| {
                (0..rows.len())
                    .rev()
                    .filter_map(|i| rows.table(i))
                    .find(|r| {
                        let unlock = r.table("UnlockCondition");
                        (i64::from(op.phase), i64::from(op.level))
                            >= (
                                unlock.and_then(|c| c.i64("Phase")).unwrap_or(0),
                                unlock.and_then(|c| c.i64("Level")).unwrap_or(1),
                            )
                            && i64::from(op.potential_rank)
                                >= r.i64("RequiredPotentialRank").unwrap_or(0)
                    })
            })
            .and_then(|r| r.list("Blackboard"))
            .and_then(|rows| {
                (0..rows.len())
                    .filter_map(|i| rows.table(i))
                    .find(|r| r.str("Key") == Some("atk"))
            })
            .and_then(|r| r.f32("Value"))
            .unwrap_or(0.0);
        score[Job::Sweeper as usize] = atk
            * targets.min(8.0).sqrt()
            * bb("attack@atk_scale").max(bb("d_atk_scale")).max(1.0)
            * (1.0 + bb("trait_up") * f64::from(trait_attack))
            * (1.0 + 0.55 * bb("def").clamp(-1.0, 0.0))
            / (hit_rate * (1.0 + warm / 80.0));
    }
    if class == "MEDIC" && bb("magic_resistance") > 0.0 && manual {
        score[Job::Resist as usize] =
            op.atk * skill_range.len() as f64 * (1.0 + bb("magic_resistance").min(2.0))
                / (1.0 + warm / 20.0);
    }
    if sub == "ringhealer" && manual && op.skill_index >= 1 {
        score[Job::GroupHeal as usize] = atk * f64::from(op.skill_level);
    }
    if op.placement != Placement::Ranged && matches!(class, "TANK" | "WARRIOR" | "SPECIAL") {
        let sustained = if manual { 0.02 } else { 0.35 };
        score[Job::Spare as usize] = (op.hp + 4.0 * op.def + 30.0 * op.res)
            * (1.0 + bb("def").min(1.0) * sustained + bb("heal_scale").min(1.0) * 0.08);
    }
    Kit {
        score,
        skill_range,
        manual,
        global_range: desc.contains("整个战场"),
    }
}

struct Traffic {
    cells: BTreeMap<Cell, f64>,
    sum: f64,
    count: f64,
    end: Cell,
}

fn footprint(offsets: &[Cell], at: Deploy) -> BTreeSet<Cell> {
    offsets
        .iter()
        .map(|offset| {
            let delta = at.direction.offset(*offset);
            Cell {
                row: at.cell.row + delta.row,
                col: at.cell.col + delta.col,
            }
        })
        .collect()
}

fn exposure(range: &BTreeSet<Cell>, lane: &Traffic) -> f64 {
    range.iter().filter_map(|c| lane.cells.get(c)).sum::<f64>() / lane.sum.max(1.0)
}

pub struct BurstPool<'a> {
    map: &'a Geometry,
    units: &'a [Operator],
    kit: Vec<Kit>,
    air: Vec<Traffic>,
    ground: Vec<Traffic>,
    rows: Vec<i32>,
}

impl<'a> BurstPool<'a> {
    pub fn new(pkg: &Package, map: &'a Geometry, units: &'a [Operator]) -> Self {
        let ranges = pkg
            .table("range_table")
            .and_then(|t| t.json.as_ref())
            .and_then(|bytes| serde_json::from_slice(bytes).ok())
            .unwrap_or_default();
        let kit = units.iter().map(|o| kit(pkg, o, &ranges)).collect();
        let mut air = Vec::new();
        let mut ground = Vec::new();
        for lane in &map.routes {
            let Some(&end) = lane.cells.last() else {
                continue;
            };
            let mut cells = BTreeMap::new();
            for (i, &c) in lane.cells.iter().enumerate() {
                let fraction = (i + 1) as f64 / lane.cells.len() as f64;
                *cells.entry(c).or_default() += 0.52 + 0.8 * fraction;
            }
            for &(cell, seconds) in &lane.wait_cells {
                *cells.entry(cell).or_default() += seconds * lane.speed.max(0.05);
            }
            let sum = cells.values().sum();
            let t = Traffic {
                cells,
                sum,
                count: lane.count as f64,
                end,
            };
            if lane.flying {
                air.push(t)
            } else {
                ground.push(t)
            }
        }
        let rows: Vec<_> = map
            .fire_corridors
            .iter()
            .map(|c| c.civilian.row)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        Self {
            map,
            units,
            kit,
            air,
            ground,
            rows,
        }
    }

    fn site(
        &self,
        role: Job,
        operator: usize,
        field: &[Deploy],
        desired_row: Option<i32>,
    ) -> Option<Deploy> {
        let op = &self.units[operator];
        let used: BTreeSet<_> = field.iter().map(|d| d.cell).collect();
        let medics: Vec<_> = field
            .iter()
            .filter(|d| self.units[d.operator].heals)
            .map(|&d| footprint(&self.units[d.operator].range, d))
            .collect();
        let occupied_ranges: Vec<_> = field
            .iter()
            .filter(|d| self.units[d.operator].can_attack)
            .map(|&d| footprint(&self.units[d.operator].range, d))
            .collect();
        let ground_count = self.ground.iter().map(|l| l.count).sum::<f64>().max(1.0);
        let far_row = self.rows.last().copied().unwrap_or(0);
        let mut best = None;
        for &(c, kind) in &self.map.tiles {
            if !kind.accepts(op.placement) || used.contains(&c) {
                continue;
            }
            let fire = self
                .map
                .fire_corridors
                .iter()
                .filter(|f| f.blockers.contains(&c))
                .map(|f| (f.weight / 260.0).min(1.0))
                .fold(0.0, f64::max)
                / (1 + field.iter().filter(|d| d.cell.row == c.row).count()) as f64;
            let dist = self
                .ground
                .iter()
                .map(|l| f64::from(c.row.abs_diff(l.end.row) + c.col.abs_diff(l.end.col)))
                .fold(1e6, f64::min);
            let healed = medics.iter().filter(|r| r.contains(&c)).count() as f64;
            for direction in Direction::ALL {
                let d = Deploy {
                    operator,
                    cell: c,
                    direction,
                };
                let range = footprint(&op.range, d);
                let skill = footprint(&self.kit[operator].skill_range, d);
                let either: BTreeSet<_> = range.union(&skill).copied().collect();
                let ground = self
                    .ground
                    .iter()
                    .map(|l| l.count * exposure(&either, l))
                    .sum::<f64>()
                    / ground_count;
                let air: Vec<_> = self.air.iter().map(|l| exposure(&either, l)).collect();
                let weak = air.iter().copied().reduce(f64::min).unwrap_or(0.0);
                let both = weak + (ground * 1.8).min(0.8);
                let aerial: f64 = air.iter().sum();
                let support = field.iter().filter(|a| range.contains(&a.cell)).count() as f64;
                let coverage = range
                    .iter()
                    .filter(|p| self.ground.iter().any(|l| l.cells.contains_key(p)))
                    .map(|p| {
                        2.0 / (1 + occupied_ranges.iter().filter(|r| r.contains(p)).count()) as f64
                    })
                    .sum::<f64>()
                    / 10.0;
                let waits = self
                    .map
                    .civilians
                    .iter()
                    .filter(|(p, _)| range.contains(p))
                    .map(|(_, w)| w)
                    .sum::<f64>();
                let score = match role {
                    Job::Income => fire * 6.0 - (dist - 3.0).abs() * 0.4 + f64::from(c.col) * 0.02,
                    Job::Ammo => {
                        both * 18.0 + aerial * 4.0 + ground * 9.0 + fire * 0.5 - dist * 0.95
                    }
                    Job::Arts => {
                        both * 9.0 + ground * 12.0 + aerial * 3.0 + coverage * 1.5 - dist * 0.2
                            + fire * 5.0
                            + f64::from(c.col) * 1.1
                    }
                    Job::Mobile => {
                        ground * 15.0
                            + aerial * 4.0
                            + fire * 3.0
                            + coverage * 1.2
                            + if self.ground.iter().any(|l| l.cells.contains_key(&c)) {
                                3.0
                            } else {
                                0.0
                            }
                    }
                    Job::Medic | Job::Resist => {
                        support * 3.8
                            + fire * 2.5
                            + waits / 350.0
                            + coverage
                            + if role == Job::Resist
                                && fire > 0.0
                                && !field.iter().any(|a| a.cell.row == c.row)
                            {
                                32.0
                            } else {
                                0.0
                            }
                            + 3.0
                                * field
                                    .iter()
                                    .skip(1)
                                    .take(2)
                                    .filter(|a| range.contains(&a.cell))
                                    .count() as f64
                    }
                    Job::Block => {
                        self.ground
                            .iter()
                            .filter(|l| l.cells.contains_key(&c))
                            .map(|l| {
                                l.count
                                    / (1.0
                                        + 1.2
                                            * field
                                                .iter()
                                                .filter(|a| {
                                                    a.cell.row.abs_diff(l.end.row) <= 1
                                                        && a.cell.col.abs_diff(l.end.col) <= 2
                                                })
                                                .count()
                                                as f64)
                            })
                            .sum::<f64>()
                            * 0.65
                            - dist * 4.0
                            + fire * 4.0
                            + healed * 2.0
                    }
                    Job::Sweeper => {
                        let flank = field
                            .iter()
                            .filter(|b| self.units[b.operator].profession == "TANK")
                            .map(|b| f64::from(c.row.abs_diff(b.cell.row)).min(3.0))
                            .fold(0.0, f64::max);
                        both * 11.0 + ground * 10.0 + coverage * 1.5 + fire * 9.5 - dist * 0.2
                            + healed * 2.3
                            + flank * 1.1
                    }
                    Job::GroupHeal => {
                        field
                            .iter()
                            .filter(|a| a.cell.row >= far_row - 1 && range.contains(&a.cell))
                            .count() as f64
                            * 6.0
                            + support * 3.0
                            + 2.0 * field.iter().filter(|a| skill.contains(&a.cell)).count() as f64
                            - 4.0 * f64::from(far_row.abs_diff(c.row))
                    }
                    Job::Spare => {
                        -40.0 * f64::from(desired_row.unwrap_or(c.row).abs_diff(c.row)) - dist
                            + healed
                            + f64::from(c.col) * 0.25
                    }
                };
                if best
                    .as_ref()
                    .is_none_or(|(s, old): &(f64, Deploy)| score > *s || (score == *s && d > *old))
                {
                    best = Some((score, d));
                }
            }
        }
        best.map(|(_, d)| d)
    }

    fn pick(&self, job: Job, field: &[Deploy], row: Option<i32>, rank: usize) -> Option<Deploy> {
        let mut ordered: Vec<_> = self
            .units
            .iter()
            .enumerate()
            .filter(|(i, o)| {
                self.kit[*i].score[job as usize] > 0.0
                    && !self.map.excluded.contains(&o.char_id)
                    && f64::from(o.cost) <= self.map.max_dp
                    && !field
                        .iter()
                        .any(|d| self.units[d.operator].char_id == o.char_id)
            })
            .map(|(i, _)| i)
            .collect();
        let has_live_healing = job == Job::Spare
            && field.len() == self.map.deploy_limit
            && field
                .iter()
                .filter(|d| self.units[d.operator].heals)
                .any(|&d| {
                    footprint(&self.units[d.operator].range, d)
                        .iter()
                        .any(|p| Some(p.row) == row)
                });
        let value = |i: usize| {
            let op = &self.units[i];
            self.kit[i].score[job as usize]
                * if has_live_healing && op.sub_profession == "unyield" {
                    0.78
                } else {
                    1.0
                }
        };
        ordered.sort_by(|&a, &b| {
            value(b)
                .total_cmp(&value(a))
                .then_with(|| self.units[a].char_id.cmp(&self.units[b].char_id))
        });
        let mut names = BTreeSet::new();
        let mut choices = ordered
            .into_iter()
            .filter(|&i| names.insert(&self.units[i].char_id));
        let first = choices.next()?;
        let id = if rank > 0 {
            choices.nth(rank - 1).unwrap_or(first)
        } else {
            first
        };
        self.site(job, id, field, row)
    }

    pub fn propose(&self, iteration: usize, cap: usize, seed: u64) -> Vec<Deploy> {
        if self.air.is_empty() || self.ground.is_empty() {
            return Vec::new();
        }
        if self.map.civilian_count > 0 && self.map.fire_corridors.is_empty() {
            return self.escort(iteration, cap);
        }
        let variant = iteration % 4;
        let mut order = BASE;
        if variant == 1 {
            order.swap(2, 3)
        }
        if variant == 2 {
            order.swap(3, 4)
        }
        let mut deployed = Vec::new();
        for (i, job) in order
            .into_iter()
            .enumerate()
            .take(cap.min(self.map.deploy_limit))
        {
            let alternative =
                usize::from(variant == 3 && i == (seed as usize ^ (iteration / 4)) % BASE.len());
            if let Some(d) = self.pick(job, &deployed, None, alternative) {
                deployed.push(d);
            }
        }
        deployed
    }

    fn escort(&self, iteration: usize, cap: usize) -> Vec<Deploy> {
        let mut plan = Vec::new();
        let mut coverage = vec![0.0; self.map.routes.len()];
        let limit = cap.min(self.map.deploy_limit);
        let opening = self
            .map
            .routes
            .iter()
            .filter(|l| !l.flying)
            .min_by(|a, b| a.first_arrival.total_cmp(&b.first_arrival))
            .and_then(|l| l.cells.first())
            .copied()
            .unwrap_or_default();
        let danger: BTreeMap<_, _> = self
            .map
            .tiles
            .iter()
            .map(|&(cell, _)| {
                let risk = self
                    .map
                    .routes
                    .iter()
                    .filter(|l| l.flying && l.attack_radius > 0.0)
                    .map(|l| {
                        let close = |p: &Cell| {
                            f64::from(p.row - cell.row).hypot(f64::from(p.col - cell.col))
                                <= l.attack_radius + 0.15
                        };
                        let wait: f64 = l
                            .wait_cells
                            .iter()
                            .filter(|(p, _)| close(p))
                            .map(|v| v.1)
                            .sum();
                        wait / l.wait_seconds.max(1.0)
                            + 0.5 * l.cells.iter().filter(|p| close(p)).count() as f64
                                / l.cells.len().max(1) as f64
                    })
                    .sum::<f64>();
                (cell, risk)
            })
            .collect();
        if let Some(income) = self
            .pick(Job::Income, &plan, None, 0)
            .filter(|_| limit >= 5)
        {
            let safe = self
                .map
                .tiles
                .iter()
                .filter(|(_, t)| t.accepts(self.units[income.operator].placement))
                .min_by(|(a, _), (b, _)| danger[a].total_cmp(&danger[b]))
                .unwrap();
            plan.push(Deploy {
                cell: safe.0,
                ..income
            });
        }
        while plan.len() < limit {
            let healer_needed =
                plan.len() >= 2 && !plan.iter().any(|d| self.units[d.operator].heals);
            let mut best = None;
            for (i, op) in self.units.iter().enumerate() {
                if self.map.excluded.contains(&op.char_id)
                    || plan
                        .iter()
                        .any(|d| self.units[d.operator].char_id == op.char_id)
                    || f64::from(op.cost) > self.map.max_dp
                    || !op.can_attack && !op.heals
                {
                    continue;
                }
                for &(cell, terrain) in &self.map.tiles {
                    if !terrain.accepts(op.placement) || plan.iter().any(|d| d.cell == cell) {
                        continue;
                    }
                    for direction in Direction::ALL {
                        let d = Deploy {
                            operator: i,
                            cell,
                            direction,
                        };
                        let range = footprint(&op.range, d);
                        let mut gains = Vec::with_capacity(coverage.len());
                        let mut score = 0.0;
                        for (j, lane) in self.map.routes.iter().enumerate() {
                            let mut dwell: f64 = lane
                                .wait_cells
                                .iter()
                                .filter(|(p, _)| range.contains(p))
                                .map(|v| v.1)
                                .sum();
                            dwell += lane.cells.iter().filter(|p| range.contains(p)).count() as f64
                                / lane.speed.max(0.1);
                            if self.kit[i].global_range {
                                dwell += 0.3 * lane.wait_seconds;
                            }
                            if !lane.flying && op.block > 0 && lane.cells.contains(&cell) {
                                dwell += 15.0;
                            }
                            let damage = if op.heals || lane.flying && !op.hits_air {
                                0.0
                            } else if op.arts {
                                op.atk * (1.0 - lane.res / 100.0).max(0.05)
                            } else {
                                (op.atk - lane.def).max(0.05 * op.atk)
                            };
                            let fraction =
                                damage * dwell.min(65.0) / (op.attack_interval * lane.hp).max(1.0);
                            let urgency = 1.0
                                / (1.0 + lane.first_spawn / (25.0 + 12.0 * plan.len() as f64))
                                    .powi(2);
                            let weight = lane.count as f64
                                * urgency
                                * if lane.flying {
                                    1.0 + 0.5 * (iteration % 3) as f64
                                } else {
                                    1.0
                                };
                            score += weight * (fraction / (1.0 + coverage[j])).ln_1p();
                            gains.push(fraction);
                        }
                        if op.heals {
                            let allies: f64 = plan
                                .iter()
                                .filter(|a| range.contains(&a.cell))
                                .map(|a| {
                                    if self.units[a.operator].sub_profession == "bearer" {
                                        0.1
                                    } else {
                                        1.0 + danger[&a.cell]
                                    }
                                })
                                .sum();
                            score = if healer_needed {
                                1.5 + 7.0 * allies
                            } else {
                                0.0
                            };
                        }
                        let healed = plan.iter().any(|&a| {
                            self.units[a.operator].heals
                                && footprint(&self.units[a.operator].range, a).contains(&cell)
                        });
                        let splash = plan
                            .iter()
                            .filter(|a| {
                                a.cell.row.abs_diff(cell.row) + a.cell.col.abs_diff(cell.col) <= 1
                            })
                            .map(|a| danger[&a.cell].max(danger[&cell]))
                            .sum::<f64>();
                        score /= 1.0
                            + danger[&cell] * if healed || op.heals { 2.0 } else { 14.0 }
                            + 5.0 * splash;
                        if plan.len() < 5 {
                            let distance = f64::from(
                                opening.row.abs_diff(cell.row) + opening.col.abs_diff(cell.col),
                            );
                            score /= 1.0 + 0.15 * distance.powi(2);
                        }
                        if plan.len() < 3 {
                            score /= 1.0 + f64::from(op.cost) / 40.0;
                        }
                        if score > 0.0 && best.as_ref().is_none_or(|(s, _, _)| score > *s) {
                            best = Some((score, d, gains));
                        }
                    }
                }
            }
            let Some((_, d, gains)) = best else { break };
            plan.push(d);
            for (total, gain) in coverage.iter_mut().zip(gains) {
                *total += gain;
            }
        }
        plan
    }

    /// Extend a burst formation with the toughest available first-contact units for distinct civilian rows.
    pub fn complete(&self, report: &mut Value, plan: &[Deploy], cap: usize, iteration: usize) {
        let mut formation = plan.to_vec();
        let mut available = self.rows.iter().copied();
        let mut rows = Vec::new();
        while let Some(high) = available.next_back() {
            rows.push(high);
            if let Some(low) = available.next() {
                rows.push(low);
            }
        }
        if iteration % 4 == 3 {
            rows.reverse()
        }
        let mut reserves = Vec::new();
        for row in rows {
            if formation.len() >= cap {
                break;
            }
            let Some(d) = self.pick(Job::Spare, &formation, Some(row), 0) else {
                break;
            };
            let op = &self.units[d.operator];
            formation.push(d);
            if let Some(members) = report["squad"].as_array_mut() {
                members.push(crate::member(op));
            }
            if self.kit[d.operator].manual {
                if let Some(skills) = report["autoSkills"].as_array_mut() {
                    skills.push(json!(op.char_id));
                }
            }
            reserves.push(json!({"charId":op.char_id,"row":d.cell.row,"col":d.cell.col,"direction":d.direction}));
        }
        report["reserves"] = json!(reserves);
        report["redeploy"] = true.into();
        if self.map.civilian_count > 0 && self.map.fire_corridors.is_empty() {
            self.reinforce_escort(report, plan, cap);
        }
        let guard: Vec<_> = plan
            .iter()
            .filter(|d| self.units[d.operator].heals && self.kit[d.operator].manual)
            .map(|d| &self.units[d.operator].char_id)
            .collect();
        if let Some(lane) = self.map.routes.iter().max_by(|a, b| a.hp.total_cmp(&b.hp)) {
            if !guard.is_empty() {
                crate::native_search::set_phase_guards(report, &lane.enemies, guard);
            }
        }
    }

    fn reinforce_escort(&self, report: &mut Value, plan: &[Deploy], cap: usize) {
        let initial: Vec<_> = plan
            .iter()
            .filter(|d| self.units[d.operator].can_attack)
            .map(|&d| footprint(&self.units[d.operator].range, d))
            .collect();
        let mut gaps = BTreeMap::<Cell, Vec<_>>::new();
        for lane in self
            .map
            .routes
            .iter()
            .filter(|l| !l.flying && l.first_spawn > 0.0)
        {
            let Some((&first, &last)) = lane.cells.first().zip(lane.cells.last()) else {
                continue;
            };
            if !initial
                .iter()
                .any(|r| r.contains(&first) || r.contains(&last))
            {
                gaps.entry(last).or_default().push(lane);
            }
        }
        let Some(lanes) = gaps
            .values()
            .max_by_key(|lanes| lanes.iter().map(|l| l.count).sum::<usize>())
        else {
            return;
        };
        let actions = report["actions"].as_array().unwrap();
        if actions.len() != plan.len() || report["squad"].as_array().unwrap().len() >= cap {
            return;
        }
        let mut best = None;
        for (i, op) in self.units.iter().enumerate().filter(|(_, o)| {
            o.can_attack
                && !self.map.excluded.contains(&o.char_id)
                && plan
                    .iter()
                    .all(|a| self.units[a.operator].char_id != o.char_id)
        }) {
            for &(cell, terrain) in &self.map.tiles {
                if !terrain.accepts(op.placement) || plan.iter().any(|a| a.cell == cell) {
                    continue;
                }
                for direction in Direction::ALL {
                    let d = Deploy {
                        operator: i,
                        cell,
                        direction,
                    };
                    let base = footprint(&op.range, d);
                    let skill = footprint(&self.kit[i].skill_range, d);
                    let score: f64 = lanes
                        .iter()
                        .map(|lane| {
                            let damage = if op.arts {
                                op.atk * (1.0 - lane.res / 100.0).max(0.05)
                            } else {
                                (op.atk - lane.def).max(0.05 * op.atk)
                            };
                            let target = &lane.cells[0];
                            let reach = f64::from(base.contains(target))
                                + 0.65 * f64::from(skill.contains(target))
                                + 0.3 * f64::from(lane.cells.contains(&cell));
                            reach * damage / op.attack_interval.max(0.1)
                        })
                        .sum();
                    if score > 0.0 && best.as_ref().is_none_or(|(value, _)| score > *value) {
                        best = Some((score, d));
                    }
                }
            }
        }
        let Some((_, d)) = best else { return };
        let op = &self.units[d.operator];
        report["squad"]
            .as_array_mut()
            .unwrap()
            .push(crate::member(op));
        if self.kit[d.operator].manual {
            report["autoSkills"]
                .as_array_mut()
                .unwrap()
                .push(json!(op.char_id));
        }
        report["reserves"].as_array_mut().unwrap().push(
            json!({"charId":op.char_id,"row":d.cell.row,"col":d.cell.col,"direction":d.direction}),
        );
    }

    /// Freeze the observed prefix, then spend the late DP on the civilian rows which lost their guards.
    pub fn repair(&self, draft: &Value, native: &Value, iteration: usize) -> Option<Value> {
        let feedback = &native["feedback"];
        let finish = feedback["completeTime"]
            .as_f64()
            .or_else(|| native["completeTime"].as_f64())?;
        let valid = feedback["validKilledEnemies"].as_u64()? as usize;
        let imperfect_clear = feedback["gameResult"] == 1
            && draft["goal"] == "perfect"
            && feedback["remainingLife"].as_i64()? < feedback["maxLife"].as_i64()?;
        if self.rows.is_empty()
            || valid + 1 < self.map.expected.saturating_sub(self.map.civilian_count)
            || (feedback["gameResult"] != 2 && !imperfect_clear)
            || !finish.is_finite()
        {
            return None;
        }
        let records = native["resolvedActions"].as_array()?;
        let members = draft["squad"].as_array()?;
        let squad: Vec<_> = members
            .iter()
            .filter_map(|m| {
                self.units
                    .iter()
                    .position(|o| m["charId"] == o.char_id && m["skillIndex"] == o.skill_index)
            })
            .collect();
        let mut cooldowns: Vec<_> = squad
            .iter()
            .map(|&i| self.units[i].redeploy)
            .filter(|t| *t > 0.0)
            .collect();
        cooldowns.sort_by(f64::total_cmp);
        let typical = *cooldowns.get(cooldowns.len() / 2)?;
        let protect_until = if imperfect_clear {
            feedback["firstLifeLoss"].as_f64().unwrap_or(finish)
        } else {
            finish
        };
        let cut = (protect_until - typical * [0.50, 0.60, 0.42][iteration % 3]).max(0.0);
        let mut actions: Vec<_> = records
            .iter()
            .filter(|a| a["at"].as_f64().is_some_and(|t| t < cut))
            .cloned()
            .collect();
        if actions.is_empty() || actions.len() == records.len() {
            return None;
        }
        let mut previous = BTreeMap::new();
        for a in &actions {
            if a["type"] == "deploy" {
                previous.insert(
                    a["charId"].as_str()?,
                    (
                        Cell {
                            row: i32::try_from(a["row"].as_i64()?).ok()?,
                            col: i32::try_from(a["col"].as_i64()?).ok()?,
                        },
                        a["at"].as_f64()?,
                    ),
                );
            }
        }
        let path = native["statsReport"]
            .as_str()
            .or_else(|| native["report"].as_str());
        let stats: Value = path
            .and_then(|p| fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let stats = stats.get("stats").unwrap_or(&stats);
        let dead: BTreeSet<_> = stats["charStats"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| r["Key"]["counterType"] == "DEAD")
            .filter_map(|r| r["Key"]["charId"].as_str())
            .collect();
        if dead.is_empty() {
            return None;
        }
        let coord = |v: &Value| {
            Some(Cell {
                row: i32::try_from(v["row"].as_i64()?).ok()?,
                col: i32::try_from(v["col"].as_i64()?).ok()?,
            })
        };
        let allies: BTreeMap<_, _> = feedback["activeAllies"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| Some((a["id"].as_str()?, coord(a)?)))
            .collect();
        let mut risk = BTreeMap::<i32, (f64, f64, i32)>::new();
        for hit in feedback["protectedHits"].as_array().into_iter().flatten() {
            let (Some(cell), Some(t), Some(hp)) =
                (coord(hit), hit["at"].as_f64(), hit["hp"].as_f64())
            else {
                continue;
            };
            if t < cut || !self.rows.contains(&cell.row) {
                continue;
            }
            let row = risk.entry(cell.row).or_insert((t, hp, cell.col));
            row.0 = row.0.min(t);
            row.1 = row.1.min(hp);
            row.2 = row.2.min(cell.col);
        }
        let mut danger = self.rows.clone();
        danger.sort_by(|a, b| {
            let severity = |r: &i32| {
                let exposed = !allies.values().any(|p| p.row == *r);
                risk.get(r)
                    .map_or((1, u64::from(!exposed), 0), |(t, hp, _)| {
                        (0, (hp.clamp(0.0, 1.0) * 5.0) as u64, (t * 10.0) as u64)
                    })
            };
            severity(a).cmp(&severity(b)).then_with(|| b.cmp(a))
        });
        let suffix = &records[actions.len()..];
        let mut next_spawn = BTreeMap::new();
        for a in suffix.iter().filter(|a| a["type"] == "deploy") {
            next_spawn
                .entry(a["charId"].as_str()?)
                .or_insert(a["at"].as_f64()?);
        }
        let cooldowns = &feedback["redeployCooldowns"];
        let ready = |i: usize| {
            let op = &self.units[i];
            let id = op.char_id.as_str();
            if let Some(&time) = next_spawn.get(id) {
                return Some(time);
            }
            if allies.contains_key(id)
                || cooldowns
                    .get(id)
                    .and_then(Value::as_f64)
                    .is_some_and(|t| t > 0.0)
            {
                return None;
            }
            if previous.contains_key(id) && !dead.contains(id) {
                return None;
            }
            Some(cut)
        };
        let stable: BTreeMap<_, _> = allies
            .iter()
            .filter(|(id, _)| !next_spawn.contains_key(**id))
            .map(|(&id, &pos)| (id, pos))
            .collect();
        let mut occupied: BTreeSet<_> = stable.values().copied().collect();
        let mut late = Vec::new();
        // An actor present at the end, with no deployment in the suffix, was already on the field at the cut.
        // Returning an uninvolved attacker frees one real deployment slot for the threatened rows.
        let threatened: BTreeSet<_> = danger.iter().take(2).copied().collect();
        let need_space = allies.len() >= self.map.deploy_limit.saturating_sub(1);
        if need_space {
            let expendable = squad
                .iter()
                .copied()
                .filter(|&i| {
                    let o = &self.units[i];
                    !o.heals
                        && stable
                            .get(o.char_id.as_str())
                            .is_some_and(|p| !threatened.contains(&p.row))
                })
                .min_by_key(|&i| {
                    let o = &self.units[i];
                    (u8::from(o.profession == "TANK"), std::cmp::Reverse(o.cost))
                });
            if let Some(i) = expendable {
                let id = &self.units[i].char_id;
                let cell = stable[id.as_str()];
                late.push(
                    json!({"type":"retreat","charId":id,"at":cut,"row":cell.row,"col":cell.col}),
                );
                occupied.remove(&cell);
            }
        }
        let mut taken = BTreeSet::new();
        for (j, &row) in danger.iter().take(3).enumerate() {
            let deadline = risk.get(&row).map_or(finish, |r| r.0);
            let upstream = risk.get(&row).map(|r| r.2);
            let mut choices = Vec::new();
            for &i in &squad {
                let o = &self.units[i];
                let Some(first) = ready(i) else { continue };
                if taken.contains(&i) || first > deadline + 1.0 {
                    continue;
                }
                let heal = if o.heals { 1.08 } else { 1.0 };
                let rank = heal * (o.hp + 35.0 * o.res + 1.5 * o.def)
                    / ((1.0 + f64::from(o.cost) / 110.0) * (1.0 + (first - cut).max(0.0) / 100.0));
                for corridor in self
                    .map
                    .fire_corridors
                    .iter()
                    .filter(|f| f.civilian.row == row)
                {
                    for &p in &corridor.blockers {
                        if occupied.contains(&p)
                            || upstream.is_some_and(|c| p.col >= c)
                            || !self
                                .map
                                .tiles
                                .iter()
                                .any(|(c, k)| *c == p && k.accepts(o.placement))
                        {
                            continue;
                        }
                        let previous_tile = previous
                            .get(o.char_id.as_str())
                            .is_some_and(|(c, _)| *c == p);
                        let other_tile = previous
                            .iter()
                            .any(|(id, (c, _))| *id != o.char_id && *c == p);
                        let protected = stable
                            .iter()
                            .filter_map(|(id, &c)| {
                                let k = squad.iter().copied().find(|&k| {
                                    self.units[k].char_id == *id && self.units[k].heals
                                })?;
                                let original = actions
                                    .iter()
                                    .rev()
                                    .find(|d| d["type"] == "deploy" && d["charId"] == *id)?;
                                let dir = Direction::ALL
                                    .into_iter()
                                    .find(|d| json!(d) == original["direction"])?;
                                Some(
                                    footprint(
                                        &self.units[k].range,
                                        Deploy {
                                            operator: k,
                                            cell: c,
                                            direction: dir,
                                        },
                                    )
                                    .contains(&p),
                                )
                            })
                            .filter(|v| *v)
                            .count() as f64;
                        let strength = rank
                            * (1.0 + 0.15 * protected + 0.08 * f64::from(u8::from(previous_tile)))
                            / (1.0
                                + 0.065 * f64::from(corridor.civilian.col.abs_diff(p.col))
                                + 0.35 * f64::from(u8::from(other_tile)));
                        choices.push((strength, i, p, first));
                    }
                }
            }
            choices.sort_by(|a, b| {
                b.0.total_cmp(&a.0)
                    .then_with(|| a.1.cmp(&b.1))
                    .then_with(|| a.2.cmp(&b.2))
            });
            let Some((_, i, p, earliest)) = choices.first().copied() else {
                continue;
            };
            let o = &self.units[i];
            let at = earliest.max((deadline - typical * (0.29 - 0.025 * j as f64)).max(cut + 0.1));
            let direction = Direction::ALL.into_iter().max_by(|&a, &b| {
                let benefit = |dir| {
                    let r = footprint(
                        &o.range,
                        Deploy {
                            operator: i,
                            cell: p,
                            direction: dir,
                        },
                    );
                    if o.heals {
                        stable.values().filter(|c| r.contains(c)).count() as f64
                    } else {
                        self.ground.iter().map(|l| exposure(&r, l) * l.count).sum()
                    }
                };
                benefit(a).total_cmp(&benefit(b))
            })?;
            late.push(json!({"type":"deploy","charId":o.char_id,"at":at,"row":row,"col":p.col,"direction":direction}));
            taken.insert(i);
            occupied.insert(p);
        }
        late.sort_by(|a, b| {
            a["at"]
                .as_f64()
                .unwrap_or(0.0)
                .total_cmp(&b["at"].as_f64().unwrap_or(0.0))
        });
        if late.is_empty() {
            return None;
        }
        let mut plan = draft.clone();
        for key in ["nativeTokenCards", "nativeStageCards"] {
            if let Some(cards) = native[key].as_array().filter(|cards| !cards.is_empty()) {
                plan[key] = json!(cards);
            }
        }
        let cap = plan["maxActions"].as_u64().unwrap_or(u64::MAX) as usize;
        let end = plan["maxSeconds"].as_f64().unwrap_or(f64::INFINITY);
        actions.extend(
            late.into_iter()
                .filter(|a| a["at"].as_f64().is_some_and(|t| t <= end)),
        );
        actions.truncate(cap);
        let manual: Vec<_> = squad
            .into_iter()
            .filter(|&i| self.kit[i].manual)
            .map(|i| &self.units[i].char_id)
            .collect();
        plan["actions"] = json!(actions);
        plan["autoSkills"] = json!(manual);
        plan["skillNotBefore"] = Value::Object(
            manual
                .into_iter()
                .map(|id| (id.clone(), json!(cut)))
                .collect(),
        );
        plan["deployOnReady"] = false.into();
        plan["redeploy"] = false.into();
        plan["reserves"] = json!([]);
        if let Some(obj) = plan.as_object_mut() {
            for key in [
                "emergencySkills",
                "phaseGuards",
                "stanceSkills",
                "relocateDeployments",
                "nightLighting",
            ] {
                obj.remove(key);
            }
        }
        Some(plan)
    }
}
