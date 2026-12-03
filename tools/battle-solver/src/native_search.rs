use std::cell::LazyCell;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use anyhow::{ensure, Context, Result};
use dtnext_data::Package;
use serde_json::{json, Value};

use crate::input::StageInfo;
use crate::level::{Geometry, Stage};
use crate::model::{Deploy, Direction, Placement};
use crate::roster::Operator;
use crate::simulation::attack_cells;
use crate::{member, proposals, verify, Args};

pub(crate) fn set_phase_guards(report: &mut Value, enemies: &[String], skills: Vec<&String>) {
    let squad: BTreeSet<_> = report["squad"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| row["charId"].as_str())
        .collect();
    let mut seen = BTreeSet::new();
    let candidates: Vec<_> = skills
        .into_iter()
        .map(String::as_str)
        .filter(|id| squad.contains(id) && seen.insert(*id))
        .take(12)
        .collect();
    if !candidates.is_empty() {
        let phase = json!({"enemies": enemies, "skills": candidates});
        report["phaseGuards"] = phase;
    }
}

fn deploy_times(map: &Geometry, units: &[Operator], actions: &[Deploy]) -> Vec<f64> {
    let mut spent = 0.0;
    let mut at: f64 = 0.0;
    actions
        .iter()
        .map(|d| {
            spent += f64::from(units[d.operator].cost);
            at = (at + 0.2).max((spent - map.initial_dp).max(0.0).ceil() * map.dp_interval + 0.3);
            (at * 100.0).round() / 100.0
        })
        .collect()
}

// Rank a whole formation cheaply before starting a native process. Coverage and damage
// are only estimates here; a boss phase, a rescued civilian or a win is never inferred.
fn screen(map: &Geometry, units: &[Operator], plan: &[Deploy], breaches: &BTreeSet<String>) -> f64 {
    let times = deploy_times(map, units, plan);
    let ranges: Vec<_> = plan
        .iter()
        .map(|&d| attack_cells(&units[d.operator], d).collect::<Vec<_>>())
        .collect();
    let healing = |cell| {
        plan.iter()
            .zip(&ranges)
            .filter(|(d, range)| units[d.operator].heals && range.contains(&cell))
            .map(|(d, _)| units[d.operator].atk / units[d.operator].attack_interval)
            .sum::<f64>()
    };
    let mut value = 0.0;
    let mut worst: f64 = 1.0;
    for lane in &map.routes {
        let step = (lane.first_arrival - lane.first_spawn - lane.wait_seconds).max(0.0)
            / lane.cells.len().max(1) as f64;
        let mut waits: BTreeMap<_, _> = lane.wait_cells.iter().copied().collect();
        let mut now = lane.first_spawn;
        let windows: Vec<_> = lane
            .cells
            .iter()
            .map(|cell| {
                let begin = now;
                now += step + waits.remove(cell).unwrap_or(0.0);
                (cell, begin, now)
            })
            .collect();
        let mut dealt = 0.0;
        for ((d, range), &at) in plan.iter().zip(&ranges).zip(&times) {
            let unit = &units[d.operator];
            if !unit.can_attack || (lane.flying && !unit.hits_air) {
                continue;
            }
            let per_hit = if unit.arts {
                unit.atk * (1.0 - lane.res / 100.0)
            } else {
                unit.atk - lane.def
            };
            let dps = per_hit.max(unit.atk * 0.05) / unit.attack_interval.max(0.1);
            let mut exposure = 0.0;
            for &(cell, entry, exit) in &windows {
                if exit > at && range.contains(cell) {
                    exposure += exit - at.max(entry);
                }
            }
            if !lane.flying
                && unit.block > 0
                && unit.placement != crate::model::Placement::Ranged
                && lane.cells.contains(&d.cell)
                && at < lane.first_arrival
            {
                let sustain =
                    (unit.hp / 1500.0 + unit.def / 450.0 + healing(d.cell) / 160.0).min(7.0);
                // Nearby attackers continue hitting stalled ground enemies.
                let allies: f64 = plan
                    .iter()
                    .zip(&ranges)
                    .zip(&times)
                    .filter(|((other, r), t)| {
                        units[other.operator].can_attack
                            && r.contains(&d.cell)
                            && **t <= lane.first_arrival
                    })
                    .map(|((other, _), _)| {
                        let o = &units[other.operator];
                        let hit = if o.arts {
                            o.atk * (1.0 - lane.res / 100.0)
                        } else {
                            o.atk - lane.def
                        };
                        hit.max(o.atk * 0.05) / o.attack_interval.max(0.1)
                    })
                    .sum();
                dealt += sustain * f64::from(unit.block.min(3)).sqrt() * (allies + dps);
            }
            dealt += exposure * dps;
        }
        let coverage = (dealt / lane.hp.max(1.0)).clamp(0.0, 3.0);
        let failed = lane.enemies.iter().any(|id| breaches.contains(id));
        let weight = (if failed { 2.5 } else { 1.0 }) * lane.count as f64
            / (1.0 + lane.first_arrival / 150.0);
        value += weight * (coverage.min(1.3) + 0.12 * coverage);
        worst = worst.min(coverage);
    }
    let mut shelter = 0.0;
    for corridor in &map.fire_corridors {
        let best = plan
            .iter()
            .filter(|d| corridor.blockers.contains(&d.cell))
            .map(|d| {
                let op = &units[d.operator];
                let effective_hp = op.hp / (1.0 - op.res.clamp(0.0, 90.0) / 100.0);
                (effective_hp / 2500.0 + healing(d.cell) / 200.0).min(2.5)
            })
            .fold(0.0, f64::max);
        shelter += best.min(1.0) + 0.25 * best;
    }
    value + 4.5 * worst + 2.2 * shelter
}

fn skill_row<'a>(pkg: &'a Package, op: &Operator) -> Option<dtnext_data::Record<'a>> {
    op.skill_id
        .as_deref()
        .and_then(|id| pkg.record("skill_table", "Skills", id))
        .and_then(|row| row.list("Levels"))
        .and_then(|list| list.table(op.skill_level.saturating_sub(1) as usize))
}

struct SkillPolicy {
    manual: bool,
    stance: bool,
    emergency: bool,
    duration: f64,
    defense: f64,
}

fn policy(pkg: &Package, op: &Operator) -> SkillPolicy {
    let skill = skill_row(pkg, op);
    let manual = skill.is_some_and(|s| s.i64("SkillType") == Some(1));
    let duration = skill.and_then(|s| s.f32("Duration")).unwrap_or(0.0) as f64;
    let text = skill.and_then(|s| s.str("Description")).unwrap_or("");
    let stance = manual && text.contains("切换") && text.contains("状态");
    let party_res = text.contains("法术抗性") && (text.contains("友方") || text.contains("友军"));
    let emergency = manual && duration > 0.0 && (op.heals || party_res) && !stance;
    let defense = if party_res {
        4.0
    } else if text.contains("整个战场") {
        2.5
    } else if text.contains("法术") && text.contains("屏障") {
        1.7
    } else if emergency {
        0.8
    } else {
        0.0
    };
    SkillPolicy {
        manual,
        stance,
        emergency,
        duration,
        defense,
    }
}

fn skill_rating(pkg: &Package, op: &Operator) -> f64 {
    let Some(data) = skill_row(pkg, op) else {
        return 0.0;
    };
    let manual = data.i64("SkillType") == Some(1);
    let duration = f64::from(data.f32("Duration").unwrap_or(0.0));
    let sp = data.table("SpData");
    let cost = sp.and_then(|r| r.i64("SpCost")).unwrap_or(0).max(1) as f64;
    let initial = sp.and_then(|r| r.i64("InitSp")).unwrap_or(0) as f64;
    let mut stats = BTreeMap::new();
    if let Some(list) = data.list("Blackboard") {
        for i in 0..list.len() {
            if let Some(v) = list.table(i) {
                if let (Some(k), Some(n)) = (v.str("Key"), v.f32("Value")) {
                    stats.insert(k, f64::from(n));
                }
            }
        }
    }
    let buff = |key| stats.get(key).copied().unwrap_or_default();
    let uptime = if duration < 0.0 {
        0.9
    } else if duration > 0.0 {
        duration / (cost + duration)
    } else {
        (op.attack_interval / cost).clamp(0.06, 1.0)
    };
    let power = (1.0 + buff("atk")).max(0.1)
        * buff("atk_scale").max(1.0)
        * (1.0 + buff("attack_speed") / 100.0).max(0.3)
        * buff("times").clamp(1.0, 5.0).sqrt();
    let effect = uptime
        * ((power - 1.0) + 0.45 * buff("def") + 0.45 * (buff("max_target").clamp(1.0, 5.0) - 1.0));
    let text = data.str("Description").unwrap_or("");
    let self_loss = ["流失", "强制撤退", "自动撤退"]
        .iter()
        .any(|s| text.contains(s));
    let reliance = if text.contains("召唤物") || text.contains("陷阱") {
        0.5
    } else {
        0.0
    };
    let score = effect.clamp(-0.5, 4.0)
        + 0.20 * f64::from(op.skill_level)
        + 0.33 * f64::from(op.skill_index)
        + if duration < 0.0 { 0.7 } else { 0.0 }
        + 0.55 * buff("cost").max(0.0) / cost
        + 0.15 * initial.min(cost) / cost
        + if manual { 0.0 } else { 0.18 }
        - if self_loss { 4.0 } else { 0.0 }
        - reliance;
    score
}

fn reserve_strength(pkg: &Package, op: &Operator, armor: f64, res: f64) -> f64 {
    if !op.can_attack {
        return 0.0;
    }
    let skill = skill_row(pkg, op);
    let mut blackboard = BTreeMap::new();
    if let Some(list) = skill.and_then(|s| s.list("Blackboard")) {
        for i in 0..list.len() {
            if let Some(item) = list.table(i) {
                if let (Some(k), Some(v)) = (item.str("Key"), item.f32("Value")) {
                    blackboard.insert(k, f64::from(v));
                }
            }
        }
    }
    let value = |k: &str| blackboard.get(k).copied().unwrap_or(0.0);
    let desc = skill.and_then(|s| s.str("Description")).unwrap_or("");
    let sp = skill.and_then(|s| s.table("SpData"));
    let wait = sp.map_or(0, |r| {
        r.i64("SpCost").unwrap_or(0) - r.i64("InitSp").unwrap_or(0)
    });
    let burst = 1.0 / (1.0 + wait.max(0) as f64 / 15.0);
    let scale = blackboard
        .iter()
        .filter(|(k, _)| k.ends_with("atk_scale") || k.contains("atk_scale_"))
        .map(|(_, n)| *n)
        .fold(1.0, f64::max)
        .min(5.0);
    let atk = op.atk * (1.0 + value("atk").max(value("attack@atk"))) * scale;
    let damage = if desc.contains("真实伤害") {
        atk
    } else if op.arts || desc.contains("法术伤害") {
        atk * (1.0 - res / 100.0)
    } else {
        (atk - armor).max(atk * 0.05)
    };
    let hit_count = value("times").max(value("attack@times")).clamp(1.0, 6.0);
    let instant = if desc.contains("部署") && desc.contains("攻击") {
        1.3
    } else {
        1.0
    };
    let base = (op.atk - armor).max(op.atk * 0.05);
    (base + burst * damage * hit_count * (1.0 + value("attack_speed") / 100.0)) * instant
        / (op.attack_interval + value("base_attack_time").max(0.0)).max(0.5)
}

fn add_reserves(
    report: &mut Value,
    pool: &[(usize, f64)],
    map: &Geometry,
    units: &[Operator],
    policies: &[SkillPolicy],
    plan: &[Deploy],
    cap: usize,
) {
    let Some(threat) = map.routes.iter().max_by(|a, b| a.hp.total_cmp(&b.hp)) else {
        return;
    };
    let mut chosen: BTreeSet<_> = plan
        .iter()
        .map(|d| units[d.operator].char_id.as_str())
        .collect();
    let mut placed = BTreeSet::new();
    let mut reserves = Vec::new();
    for n in plan.len()..cap {
        let mut best = None;
        let mut score_best = 0.0;
        for &(i, strength) in pool {
            let op = &units[i];
            if chosen.contains(op.char_id.as_str()) || map.excluded.contains(&op.char_id) {
                continue;
            }
            if strength <= 0.0 {
                continue;
            }
            for &(cell, tile) in &map.tiles {
                if placed.contains(&cell) || !tile.accepts(op.placement) {
                    continue;
                }
                let shield = map
                    .fire_corridors
                    .iter()
                    .any(|c| c.blockers.contains(&cell));
                for direction in Direction::ALL {
                    let d = Deploy {
                        operator: i,
                        cell,
                        direction,
                    };
                    let range: Vec<_> = attack_cells(op, d).collect();
                    let mut access: f64 = 0.0;
                    for (j, t) in threat.cells.iter().enumerate() {
                        let progress = (j + 1) as f64 / threat.cells.len().max(1) as f64;
                        if range.contains(t) {
                            access += progress.powi(4);
                        }
                    }
                    if threat.cells.contains(&cell) && op.placement != Placement::Ranged {
                        access += f64::from(op.block.min(3)) * 0.8;
                    }
                    let free = !plan.iter().any(|d| d.cell == cell);
                    let value = strength
                        * (1.0 + access).ln()
                        * (if free { 1.10 } else { 1.0 })
                        * (if shield && n > plan.len() { 1.35 } else { 1.0 })
                        / (1.0 + op.redeploy / 170.0);
                    if value > score_best {
                        score_best = value;
                        best = Some(d);
                    }
                }
            }
        }
        let Some(d) = best else { break };
        let op = &units[d.operator];
        chosen.insert(op.char_id.as_str());
        placed.insert(d.cell);
        report["squad"].as_array_mut().unwrap().push(member(op));
        if policies[d.operator].manual {
            report["autoSkills"]
                .as_array_mut()
                .unwrap()
                .push(json!(op.char_id));
        }
        reserves.push(
            json!({"charId":op.char_id,"row":d.cell.row,"col":d.cell.col,"direction":d.direction}),
        );
    }
    report["reserves"] = json!(reserves);
}

/// Keep a replacement in the squad for exposed positions. A reserve can enter only after its
/// assigned tile becomes free, through the same native cost, slot and placement checks.
fn add_line_replacements(
    report: &mut Value,
    map: &Geometry,
    units: &[Operator],
    policies: &[SkillPolicy],
    plan: &[Deploy],
    cap: usize,
) {
    let count = plan
        .len()
        .min(report["actions"].as_array().map_or(0, Vec::len));
    if !map.civilians.is_empty() || count >= cap || count == 0 {
        return;
    }
    let mut taken = plan[..count]
        .iter()
        .map(|d| units[d.operator].char_id.as_str())
        .collect::<BTreeSet<_>>();
    let mut front: Vec<_> = plan[..count].iter().collect();
    front.sort_by(|a, b| {
        let vulnerability = |d: &&Deploy| {
            let op = &units[d.operator];
            let melee = if op.placement != Placement::Ranged && op.block > 0 {
                2.8
            } else {
                1.0
            };
            melee * (1.0 + f64::from(op.profession == "PIONEER") * 0.4)
                / (op.hp.sqrt() * (1.0 + op.def / 1200.0)).max(1.0)
        };
        vulnerability(b).total_cmp(&vulnerability(a))
    });
    let mut spares = Vec::new();
    for &d in &front {
        if taken.len() >= cap {
            break;
        }
        let current = &units[d.operator];
        let Some(&(_, terrain)) = map.tiles.iter().find(|(cell, _)| *cell == d.cell) else {
            continue;
        };
        let option = units
            .iter()
            .enumerate()
            .filter(|(_, o)| {
                !taken.contains(o.char_id.as_str())
                    && !map.excluded.contains(&o.char_id)
                    && f64::from(o.cost) <= map.max_dp
                    && terrain.accepts(o.placement)
                    && o.heals == current.heals
                    && (current.block == 0 || o.block > 0)
                    && o.sub_profession != "librator"
                    && o.sub_profession != "bearer"
            })
            .max_by(|(_, a), (_, b)| {
                let score = |o: &Operator| {
                    let damage = o.atk / o.attack_interval.max(0.1);
                    let hold = if current.placement != Placement::Ranged {
                        o.hp.sqrt() * (1.0 + o.def / 300.0) * f64::from(o.block.max(1))
                    } else {
                        0.0
                    };
                    (damage + hold) / (1.0 + f64::from(o.cost) / 45.0)
                };
                score(a).total_cmp(&score(b))
            });
        let Some((idx, op)) = option else { continue };
        taken.insert(op.char_id.as_str());
        report["squad"].as_array_mut().unwrap().push(member(op));
        if policies[idx].manual {
            report["autoSkills"]
                .as_array_mut()
                .unwrap()
                .push(json!(op.char_id));
        }
        spares.push(
            json!({"charId":op.char_id,"row":d.cell.row,"col":d.cell.col,"direction":d.direction}),
        );
    }
    if !spares.is_empty() {
        report["reserves"] = json!(spares);
    }
}

fn make_plan(
    pkg: &Package,
    info: &StageInfo,
    map: &Geometry,
    units: &[Operator],
    policies: &[SkillPolicy],
    actions: &[Deploy],
    args: &Args,
    hash: &str,
    horizon: Option<f64>,
) -> Value {
    let mut squad = Vec::new();
    let mut commands = Vec::new();
    let mut skills = Vec::new();
    let mut emergency = Vec::new();
    let mut stances = Vec::new();
    let mut wait = BTreeMap::new();
    let mut target_tiles = BTreeMap::new();
    let actions = &actions[..actions.len().min(usize::from(args.max_actions))];
    let deadline = f64::from(args.max_seconds);
    let mut times = deploy_times(map, units, actions);
    if times.last().is_some_and(|&at| at > deadline) {
        // These timestamps only order the native on-ready queue. Passive DP
        // cannot rule out deployments funded by skills, kills or stage effects.
        for (i, at) in times.iter_mut().enumerate() {
            *at = (3 + 2 * i) as f64 / 10.0;
        }
    }
    for (d, at) in actions
        .iter()
        .zip(times)
        .take_while(|(_, at)| *at <= deadline)
    {
        let op = &units[d.operator];
        squad.push(member(op));
        commands.push(json!({"at":at, "type":"deploy","charId":op.char_id,
            "name":op.name, "cost":op.cost,"row":d.cell.row,"col":d.cell.col,
            "direction":d.direction,"facing":d.direction.label()}));
        let policy = &policies[d.operator];
        if policy.manual {
            skills.push(&op.char_id);
        }
        if policy.stance {
            stances.push(&op.char_id);
        }
        if info.matrix.is_some()
            && policy.manual
            && !policy.stance
            && !policy.emergency
            && op.profession != "PIONEER"
            && (op.can_attack || matches!(op.sub_profession.as_str(), "librator" | "phalanx"))
        {
            let skill_range = skill_row(pkg, op)
                .and_then(|skill| skill.str("RangeId"))
                .and_then(|id| pkg.record("range_table", "Ranges", id))
                .and_then(|range| range.list("Grids"))
                .map(|grids| {
                    (0..grids.len())
                        .filter_map(|i| {
                            let grid = grids.table(i)?;
                            Some(crate::Cell {
                                row: grid.i64("Row")?.try_into().ok()?,
                                col: grid.i64("Col")?.try_into().ok()?,
                            })
                        })
                        .collect::<Vec<_>>()
                })
                .filter(|range| !range.is_empty());
            let tiles: Vec<_> = skill_range
                .as_deref()
                .unwrap_or(&op.range)
                .iter()
                .map(|&offset| d.direction.offset(offset))
                .map(|off| crate::Cell {
                    row: d.cell.row + off.row,
                    col: d.cell.col + off.col,
                })
                .filter(|c| {
                    c.row >= 0 && c.col >= 0 && (c.row as usize) < map.map_height && c.col < 128
                })
                .collect();
            if !tiles.is_empty() {
                target_tiles.insert(op.char_id.as_str(), tiles);
            }
        }
        if policy.emergency && !map.fire_corridors.is_empty() {
            emergency.push(&op.char_id);
            if let Some(at) = horizon.filter(|_| policy.defense >= 2.0) {
                wait.insert(&op.char_id, (at - 0.6 * policy.duration).max(0.0).floor());
            }
        }
    }
    let mut report = json!({"status":"candidate","stageId":info.id,"code":info.code,"stageName":info.name,
        "levelId":info.level_id,"mapHeight":map.map_height,"contentHash":hash,"goal":args.goal,"seed":args.seed,"warnings":map.warnings,
        "expectedEnemies":map.expected,"exactEnemyCount":map.exact_count,"hostileCount":map.expected-map.civilian_count,
        "civilianCount":map.civilian_count,"maxLife":map.life_points,"squad":squad,
        "actions":commands,"autoSkills":skills,"deployOnReady":true,"emergencySkills":emergency,
        "stanceSkills":stances,"skillNotBefore":wait,"protectedTypes":map.protected_types,
        "maxActions":args.max_actions,"maxSeconds":args.max_seconds,"evaluations":0});
    if let Some(matrix) = &info.matrix {
        report["matrixScore"] = json!(matrix.score);
        report["matrixSeason"] = json!(matrix.season);
        report["matrixSelection"] = json!(matrix.index);
        report["runeList"] = json!(matrix.ids);
        report["modeInput"] = json!({
            "stage": {"stageId": info.id, "levelId": info.level_id},
            "packedRunes": matrix.packed,
        });
        if !target_tiles.is_empty() {
            report["skillTargetTiles"] = json!(target_tiles);
        }
        if !map.night {
            report["deployAnyReady"] = true.into();
        }
        if let Some(radius) = match info.id.as_str() {
            "level_recalrune_01-01" => Some(0),
            "level_recalrune_01-03" => Some(2),
            "level_recalrune_02-02" => Some(1),
            _ => None,
        } {
            let planned: BTreeSet<_> = actions.iter().map(|d| d.cell).collect();
            let mut sites = Vec::new();
            for &(cell, _) in &map.tiles {
                if planned.contains(&cell) {
                    continue;
                }
                let score: f64 = map
                    .routes
                    .iter()
                    .filter(|lane| radius != 0 || !lane.flying)
                    .map(|lane| {
                        let coverage: f64 = lane
                            .cells
                            .iter()
                            .enumerate()
                            .filter(|(_, c)| {
                                c.row.abs_diff(cell.row) + c.col.abs_diff(cell.col) <= radius
                            })
                            .map(|(i, _)| (i + 1) as f64 / lane.cells.len() as f64)
                            .sum();
                        coverage * (lane.count as f64).sqrt()
                    })
                    .sum();
                if score > 0.0 {
                    sites.push((score, cell));
                }
            }
            sites.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            report["stageToolTiles"] = json!(sites
                .into_iter()
                .take(24)
                .map(|(_, cell)| cell)
                .collect::<Vec<_>>());
        }
    }
    if map.night {
        report["relocateDeployments"] = true.into();
    }
    if map.night_lighting {
        report["nightLighting"] = true.into();
    }
    if map.civilians.is_empty() && actions.len() > 1 {
        report["redeploy"] = true.into();
    }
    if info.id != "main_01-07"
        && actions
            .iter()
            .any(|d| units[d.operator].sub_profession == "summoner")
    {
        // Cover the busiest early ground lanes first, then add depth on a shared lane.
        let mut blocked = vec![0_u32; map.routes.len()];
        let mut tiles = Vec::new();
        let mut taken: BTreeSet<_> = actions.iter().map(|d| d.cell).collect();
        for _ in 0..map.deploy_limit {
            let mut best = None;
            let mut highest = 0.0;
            for &(cell, kind) in &map.tiles {
                if !kind.accepts(Placement::Melee) || taken.contains(&cell) {
                    continue;
                }
                let mut score = 0.0;
                let mut incoming = [0.0; 4];
                for (idx, lane) in map.routes.iter().enumerate().filter(|(_, l)| !l.flying) {
                    let Some(i) = lane.cells.iter().rposition(|&c| c == cell) else {
                        continue;
                    };
                    let progress = (i + 1) as f64 / lane.cells.len() as f64;
                    let weight = (lane.count as f64).sqrt() * (0.4 + progress)
                        / ((1.0 + lane.first_arrival / 40.0) * (1.0 + f64::from(blocked[idx])));
                    score += weight;
                    if i > 0 {
                        for (j, dir) in Direction::ALL.iter().enumerate() {
                            let front = dir.offset(crate::model::Cell { row: 0, col: 1 });
                            let prev = lane.cells[i - 1];
                            incoming[j] += weight
                                * f64::from(
                                    front.row * (prev.row - cell.row)
                                        + front.col * (prev.col - cell.col),
                                );
                        }
                    }
                }
                if score > highest {
                    highest = score;
                    let dir = (0..4)
                        .max_by(|&a, &b| incoming[a].total_cmp(&incoming[b]))
                        .unwrap();
                    best = Some((cell, Direction::ALL[dir]));
                }
            }
            let Some((cell, dir)) = best else { break };
            taken.insert(cell);
            for (n, lane) in map.routes.iter().enumerate() {
                if lane.cells.contains(&cell) {
                    blocked[n] += 1;
                }
            }
            tiles.push(json!({"row":cell.row,"col":cell.col,"direction":dir}));
        }
        report["tokenTiles"] = json!(tiles);
    }
    report
}

// Failed, naturally ended battles may leave future commands queued. Their finish time
// is a search signal. Only the strict verifier may promote a candidate to verified.
type Feedback = (u8, i64, i64, i64);
fn feedback(result: &Value, directory: &Path) -> Feedback {
    if result["killedEnemies"].is_number() {
        let ms = (1000.0 * result["completeTime"].as_f64().unwrap_or(0.0)) as i64;
        let kills = result["validKilledEnemies"].as_i64().unwrap_or(0);
        return (
            if result["status"] == "verified" {
                3
            } else if result["won"] == true {
                2
            } else {
                1
            },
            ms / 2000 + 2 * kills,
            kills,
            ms,
        );
    }
    let diagnostics = if directory.join("generation/result.json").exists() {
        directory.join("generation/result.json")
    } else {
        directory.join("result.json")
    };
    let diagnostic: Value = fs::read(diagnostics)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let t = diagnostic["completeTime"]
        .as_f64()
        .or(diagnostic["replayQueue"]["finishSeconds"].as_f64())
        .unwrap_or(0.0);
    let kills = result["feedback"]["validKilledEnemies"]
        .as_i64()
        .unwrap_or(0);
    (
        u8::from(t > 0.0 || kills > 0),
        (0.5 * t) as i64 + 2 * kills,
        kills,
        (1000.0 * t) as i64,
    )
}

fn leaked_types(result: &Value) -> BTreeSet<String> {
    let stats = result["statsReport"]
        .as_str()
        .or_else(|| result["report"].as_str())
        .and_then(|path| fs::read(path).ok())
        .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok());
    stats
        .iter()
        .flat_map(|s| s.get("stats").unwrap_or(s)["enemyStats"].as_array())
        .flatten()
        .filter(|entry| entry["Key"]["counterType"] == "REACH_EXIT")
        .filter_map(|entry| entry["Key"]["enemyId"].as_str().map(str::to_owned))
        .collect()
}

fn failed_opening(map: &Geometry, planned_deploys: usize, result: &Value) -> bool {
    if map.civilian_count != 0
        || result["status"] != "not-cleared"
        || result["feedback"]["gameResult"] != 2
    {
        return false;
    }
    let stalled_deployments = result["plannedActionsConsumed"]
        .as_u64()
        .is_some_and(|count| count.saturating_mul(2) < planned_deploys as u64);
    let low_progress = map.exact_count
        && result["feedback"]["validKilledEnemies"]
            .as_u64()
            .is_some_and(|kills| kills.saturating_mul(2) < map.expected as u64);
    stalled_deployments || low_progress
}

fn save(path: &Path, result: &Value) -> Result<()> {
    fs::write(path, serde_json::to_vec_pretty(result)?)
        .with_context(|| format!("写入 {}", path.display()))
}

fn same_indicators(info: &StageInfo, report: &Value) -> bool {
    info.matrix.as_ref().is_none_or(|matrix| {
        report["matrixScore"] == matrix.score && report["runeList"] == json!(matrix.ids)
    })
}

fn add_opening_support(report: &mut Value, units: &[Operator], cap: usize) {
    let Some(bagpipe) = units
        .iter()
        .find(|op| op.char_id == "char_222_bpipe" && op.phase >= 2)
    else {
        return;
    };
    let squad = report["squad"].as_array().unwrap();
    if squad.iter().any(|op| op["charId"] == bagpipe.char_id)
        || !squad.iter().any(|op| op["profession"] == "PIONEER")
    {
        return;
    }
    if squad.len() >= cap {
        let Some(reserve) = report
            .get_mut("reserves")
            .and_then(Value::as_array_mut)
            .and_then(Vec::pop)
        else {
            return;
        };
        let id = &reserve["charId"];
        report["squad"]
            .as_array_mut()
            .unwrap()
            .retain(|op| op["charId"] != *id);
        report["autoSkills"]
            .as_array_mut()
            .unwrap()
            .retain(|op| op != id);
    }
    // Bagpipe's initial SP talent applies to other vanguards from the squad.
    report["squad"]
        .as_array_mut()
        .unwrap()
        .push(member(bagpipe));
}

fn previous(
    root: &Path,
    args: &Args,
    info: &StageInfo,
    hash: &str,
    units: &[Operator],
    map: &Geometry,
    cap: usize,
) -> Result<(Feedback, Vec<Deploy>, BTreeSet<String>)> {
    let result = crate::input::read_json(&root.join("solution.json"))?;
    let i = result["candidate"]
        .as_u64()
        .context("搜索记录缺少候选编号")?;
    let dir = root.join(format!("{i:04}"));
    let draft = crate::input::read_json(&dir.join("candidate.json"))?;
    for value in [&result, &draft] {
        ensure!(
            value["stageId"] == info.id
                && value["contentHash"] == hash
                && value["seed"] == args.seed
                && value["goal"] == json!(args.goal)
                && same_indicators(info, value),
            "已有搜索的关卡、内容包、种子、目标或指标不同"
        );
    }
    let mut plan = Vec::new();
    let mut used = BTreeSet::new();
    let mut cells = BTreeSet::new();
    let prior = draft["formation"]
        .as_array()
        .or_else(|| draft["actions"].as_array())
        .context("已有候选缺少部署步骤")?;
    for a in prior.iter().filter(|a| a["type"] == "deploy") {
        let saved = draft["squad"]
            .as_array()
            .and_then(|s| s.iter().find(|m| m["charId"] == a["charId"]))
            .context("已有候选成员缺失")?;
        let id = units
            .iter()
            .position(|u| {
                saved["charId"] == u.char_id
                    && saved["skillIndex"] == u.skill_index
                    && member(u) == *saved
            })
            .context("已有候选与当前存档或技能练度不同")?;
        let cell = crate::model::Cell {
            row: i32::try_from(a["row"].as_i64().context("缺少行号")?)?,
            col: i32::try_from(a["col"].as_i64().context("缺少列号")?)?,
        };
        let direction = Direction::ALL
            .into_iter()
            .find(|d| json!(d) == a["direction"])
            .context("已有候选朝向无效")?;
        ensure!(
            used.insert(&units[id].char_id)
                && cells.insert(cell)
                && !map.excluded.contains(&units[id].char_id)
                && map
                    .tiles
                    .iter()
                    .any(|&(c, p)| c == cell && p.accepts(units[id].placement)),
            "已有部署不符合当前关卡"
        );
        plan.push(Deploy {
            operator: id,
            cell,
            direction,
        });
    }
    ensure!(
        !plan.is_empty() && plan.len() <= cap.min(map.deploy_limit),
        "已有候选人数不符合当前限制"
    );
    Ok((
        feedback(&result["native"], &dir),
        plan,
        leaked_types(&result["native"]),
    ))
}

pub fn solve(
    pkg: &Package,
    info: &StageInfo,
    map: &Geometry,
    choices: &[Vec<Operator>],
    args: &Args,
    start: Instant,
    static_stage: Option<&Stage>,
) -> Result<Value> {
    let mut units = Vec::new();
    let mut policies = Vec::new();
    for variants in choices {
        if variants
            .first()
            .is_some_and(|op| map.excluded.contains(&op.char_id))
        {
            continue;
        }
        let mut options: Vec<_> = variants.iter().map(|v| (v, skill_rating(pkg, v))).collect();
        options.sort_by(|a, b| b.1.total_cmp(&a.1));
        for (op, _) in options {
            if info.id == "main_01-07" && op.skill_index < 0 {
                continue;
            }
            let mut effective = op.clone();
            map.adjust_operator(&mut effective);
            units.push(effective);
            policies.push(policy(pkg, op));
        }
    }
    ensure!(!units.is_empty(), "输入名单里没有当前原生回放可用的干员");
    let cap = map
        .squad_limit
        .min(usize::from(args.max_squad))
        .min(usize::from(args.max_actions));
    let seed = args.search_seed.unwrap_or(args.seed as u32 as u64);
    let pool = LazyCell::new(|| proposals::ProposalPool::new(pkg, map, &units));
    let long_fight = !map.fire_corridors.is_empty();
    let hold = LazyCell::new(|| crate::hold::HoldPool::new(pkg, map, &units));
    let lingering_air = map.routes.iter().any(|lane| {
        lane.flying && lane.wait_seconds > (lane.first_arrival - lane.first_spawn) * 0.35
    });
    let initial_burst = usize::from(lingering_air && map.civilian_count > 0 && !long_fight);
    let burst = (long_fight || lingering_air)
        .then(|| LazyCell::new(|| crate::burst::BurstPool::new(pkg, map, &units)));
    let reserves = LazyCell::new(|| {
        let mut reserves = Vec::new();
        let Some(threat) = map.routes.iter().max_by(|a, b| a.hp.total_cmp(&b.hp)) else {
            return reserves;
        };
        let mut by_placement: [Vec<_>; 2] = Default::default();
        for (i, op) in units.iter().enumerate() {
            let power = reserve_strength(pkg, op, threat.def, threat.res);
            by_placement[usize::from(op.placement == Placement::Ranged)].push((i, power));
        }
        for mut options in by_placement {
            options.sort_by(|a, b| b.1.total_cmp(&a.1));
            reserves.extend(options.into_iter().take(32));
        }
        reserves
    });
    let mut workers = Vec::new();
    let mut identities = BTreeSet::new();
    for w in &args.verify_with {
        let path = w
            .canonicalize()
            .with_context(|| format!("打开原生 worker {}", w.display()))?;
        ensure!(
            identities.insert(path.clone()),
            "并行评估需要独立的 worker 目录"
        );
        ensure!(
            path.join("stage-manifest.json").is_file(),
            "worker 缺少 stage-manifest.json"
        );
        if info.id != "main_01-07" {
            let scenes = crate::input::read_json(&path.join("scene-catalog.json"))?;
            let selected = &scenes["byStage"][&info.id];
            ensure!(
                selected["status"] == "profiled"
                    && selected["levelId"]
                        .as_str()
                        .is_some_and(|level| level.eq_ignore_ascii_case(&info.level_id)),
                "{} 缺少 {} 对应的原生场景",
                w.display(),
                info.code
            );
        }
        workers.push(w);
    }
    if workers.is_empty() {
        let i = args.draft_index.unwrap_or(0);
        if let Some(previous) = &args.draft_feedback {
            let draft = crate::input::read_json(&previous.join("candidate.json"))?;
            ensure!(
                draft["stageId"] == info.id
                    && draft["seed"] == args.seed
                    && draft["goal"] == json!(args.goal)
                    && draft["contentHash"] == pkg.content_hash
                    && same_indicators(info, &draft),
                "原生反馈与本次关卡、种子、目标、内容包或指标不一致"
            );
            let result = crate::input::read_json(&previous.join("result.json"))?;
            let base = crate::adapt::previous_formation(&draft, &units);
            if let Some(next) = base.and_then(|plan| {
                crate::adapt::Losses::from_native(&result)
                    .and_then(|loss| crate::adapt::repair(map, &units, &plan, &loss))
            }) {
                let mut candidate = make_plan(
                    pkg,
                    info,
                    map,
                    &units,
                    &policies,
                    &next,
                    args,
                    &pkg.content_hash,
                    None,
                );
                candidate["redeploy"] = true.into();
                candidate["nativeFeedbackUsed"] = true.into();
                add_line_replacements(&mut candidate, map, &units, &policies, &next, cap);
                if info.matrix.is_some() {
                    add_opening_support(&mut candidate, &units, cap);
                }
                return Ok(candidate);
            }
        }
        let burst_plan = burst
            .as_ref()
            .filter(|_| (i % 3 == 0 || (!long_fight && i >= 10)) && !matches!(i, 12..=18))
            .map(|p| p.propose(i, cap, seed))
            .filter(|plan| !plan.is_empty());
        let is_burst = burst_plan.is_some();
        let mut plan = burst_plan.unwrap_or_else(|| {
            if (long_fight && i % 3 != 2) || matches!(i, 12..=17) {
                hold.propose(i, cap, seed)
            } else {
                pool.propose(None, if i == 18 { 0 } else { i }, cap, seed)
            }
        });
        if !is_burst && info.matrix.is_some() && i % 3 != 2 {
            plan = crate::opening::repair_pressure(pkg, map, &units, &plan, i);
        } else if !is_burst && !long_fight && matches!(i % 6, 4 | 5) {
            plan = crate::opening::repair(pkg, map, &units, &plan, i);
        }
        ensure!(!plan.is_empty(), "地图没有可部署此名单的格子");
        let mut candidate = make_plan(
            pkg,
            info,
            map,
            &units,
            &policies,
            &plan,
            args,
            &pkg.content_hash,
            None,
        );
        if is_burst {
            burst
                .as_ref()
                .unwrap()
                .complete(&mut candidate, &plan, cap, i);
        } else if long_fight || matches!(i, 12..=18) {
            candidate["redeploy"] = true.into();
            add_reserves(
                &mut candidate,
                &reserves,
                map,
                &units,
                &policies,
                &plan,
                cap,
            );
        }
        if !is_burst && !long_fight && !matches!(i, 12..=18) {
            add_line_replacements(&mut candidate, map, &units, &policies, &plan, cap);
        }
        if info.matrix.is_some() {
            add_opening_support(&mut candidate, &units, cap);
        }
        return Ok(candidate);
    }
    let root = args.native_output.clone().unwrap_or_else(|| {
        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        PathBuf::from(format!("tmp/battle-solver-{ms}-{}", std::process::id()))
    });
    if let Some(parent) = root.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    fs::create_dir(&root).with_context(|| format!("搜索输出须为新目录 {}", root.display()))?;
    let budget = usize::from(args.native_candidates);
    let draft_budget = usize::from(args.max_evaluations);
    let fixed_timeline = |limit, evaluations: &mut usize| -> Result<Option<(Vec<Deploy>, Value)>> {
        let Some(stage) = static_stage else {
            return Ok(None);
        };
        let mut report = crate::lightweight_report(pkg, stage, choices, info, args, limit)?;
        *evaluations += report["evaluations"].as_u64().unwrap_or(0) as usize;
        if report["status"] != "predicted" || report["expectedEnemies"] != map.expected {
            return Ok(None);
        }
        let plan = crate::adapt::previous_formation(&report, &units).filter(|plan| {
            !plan.is_empty()
                && plan.len() <= cap.min(map.deploy_limit)
                && plan.iter().all(|d| {
                    map.tiles.iter().any(|&(cell, tile)| {
                        cell == d.cell && tile.accepts(units[d.operator].placement)
                    })
                })
        });
        Ok(plan.map(|plan| {
            report["maxActions"] = args.max_actions.into();
            report["maxSeconds"] = args.max_seconds.into();
            (plan, report)
        }))
    };
    let mut lightweight_evaluations = 0;
    let mut fixed_candidate = fixed_timeline(draft_budget, &mut lightweight_evaluations)?;
    let mut seen = BTreeSet::new();
    let mut elites: Vec<(Feedback, Vec<Deploy>)> = Vec::new();
    let mut trace = Vec::new();
    let mut best = None;
    let mut best_score = None;
    let mut best_generated = None;
    let mut adaptive = None;
    let mut proposal = 0;
    let mut breaches = BTreeSet::new();
    if let Some(prev) = &args.continue_from {
        let (score, parent, failed) =
            previous(prev, args, info, &pkg.content_hash, &units, map, cap)?;
        elites.push((score, parent));
        breaches = failed;
    }
    let mut runs = 0;
    let mut dead_prefixes: Vec<(Vec<usize>, Vec<Deploy>)> = Vec::new();
    let mut pruned = 0;
    let mut suffix_sources: Vec<(Feedback, Vec<Deploy>, Value, Value)> = Vec::new();
    let mut suffix_seen = BTreeSet::new();
    let mut submitted = BTreeSet::new();
    let mut duplicates = 0;
    // Keep screened formations that did not get a worker in the current batch.
    let mut shortlist = Vec::<(f64, u8, Vec<Deploy>, Option<u64>, usize)>::new();
    let shortlist_limit = workers.len().saturating_mul(2).max(24);
    let mut failed_openers = BTreeSet::<&str>::new();
    while trace.len() < budget && (proposal < draft_budget || !shortlist.is_empty()) {
        let width = if fixed_candidate.is_some() {
            1
        } else {
            workers.len().min(budget - trace.len())
        };
        let mut batch = Vec::new();
        if let Some((plan, report)) = fixed_candidate.take() {
            let number = trace.len() + 1;
            batch.push((number, root.join(format!("{number:04}")), plan, report));
        }
        let drafts_per_worker = draft_budget.div_ceil(budget).clamp(1, 8);
        let until = (proposal + (width - batch.len()) * drafts_per_worker).min(draft_budget);
        let fresh_opener =
            |plan: &[Deploy]| !failed_openers.contains(units[plan[0].operator].char_id.as_str());
        // Variations of the same opener can hide a timing or DP bottleneck.
        let mut need_fresh = !failed_openers.is_empty()
            && !adaptive.as_deref().is_some_and(|plan| fresh_opener(plan))
            && !shortlist
                .iter()
                .any(|(_, _, plan, _, _)| fresh_opener(plan));
        while proposal < until {
            let i = proposal;
            proposal += 1;
            let fresh = std::mem::take(&mut need_fresh);
            if !fresh {
                if let Some(plan) = adaptive.take() {
                    shortlist.push((5e5, 3, plan, None, i));
                    continue;
                }
            }
            let parent = if fresh || elites.is_empty() || i % 5 == 0 {
                None
            } else {
                let j = if i % 4 == 0 {
                    (i / 4) % elites.len()
                } else {
                    0
                };
                let (score, plan) = &elites[j];
                let len = if i % 3 == 0 && score.3 > 0 {
                    let cutoff = score.3 as f64 / 1000.0 - 7.0;
                    deploy_times(map, &units, plan)
                        .iter()
                        .take_while(|&&t| t < cutoff)
                        .count()
                        .max(1)
                } else {
                    plan.len()
                };
                Some(&plan[..len])
            };
            let late = elites.first().filter(|(s, _)| {
                long_fight && s.2 as usize * 3 >= (map.expected - map.civilian_count) * 2
            });
            let repair = late.is_some() && (i % 6 == 1 || (args.continue_from.is_some() && i == 0));
            let from_burst = burst.is_some() && i % 4 == 0 && !repair;
            let from_hold = !from_burst
                && !repair
                && (long_fight || (!breaches.is_empty() && i >= 6))
                && (i % 3 == 0 || (elites.is_empty() && i % 3 == 1));
            let mut plan = if from_burst {
                burst
                    .as_ref()
                    .unwrap()
                    .propose(initial_burst + i / 4, cap, seed)
            } else if repair {
                late.unwrap().1.clone()
            } else if from_hold {
                hold.propose(i, cap, seed)
            } else {
                pool.propose(parent, i, cap, seed)
            };
            let first_exit = map
                .routes
                .iter()
                .filter(|l| !l.flying)
                .map(|l| l.first_arrival)
                .fold(f64::INFINITY, f64::min);
            let fast_opening = !from_burst && !long_fight && matches!(i % 6, 4 | 5);
            let rush = fast_opening
                && deploy_times(map, &units, &plan)
                    .get(1)
                    .is_some_and(|t| first_exit < t * 1.4);
            let pressure = info.matrix.is_some() && !from_burst && (fresh || i % 3 != 2);
            if pressure {
                plan = crate::opening::repair_pressure(pkg, map, &units, &plan, i);
            } else if fast_opening {
                plan = crate::opening::repair(pkg, map, &units, &plan, i);
            }
            let horizon = if repair {
                for d in &mut plan {
                    let current = &units[d.operator];
                    if !current.heals {
                        continue;
                    }
                    if let Some((idx, _)) = units
                        .iter()
                        .enumerate()
                        .filter(|(_, o)| o.char_id == current.char_id)
                        .max_by(|(a, _), (b, _)| {
                            policies[*a].defense.total_cmp(&policies[*b].defense)
                        })
                    {
                        if policies[idx].defense > policies[d.operator].defense {
                            d.operator = idx;
                        }
                    }
                }
                let t = late.unwrap().0 .3 as f64 / 1000.0;
                Some((t * [0.82, 0.93, 1.0][(i / 6) % 3]).round() as u64)
            } else {
                None
            };
            if plan.is_empty() || !seen.insert((plan.clone(), horizon)) {
                continue;
            }
            if (!long_fight || cap <= map.deploy_limit)
                && horizon.is_none()
                && dead_prefixes.iter().any(|(squad, prefix)| {
                    plan.starts_with(prefix)
                        && squad.iter().copied().eq(plan.iter().map(|d| d.operator))
                })
            {
                pruned += 1;
                continue;
            }
            let priority = if from_burst && i == 0 {
                3e5
            } else if repair {
                1e5
            } else if from_burst && (elites.is_empty() || trace.len() % 4 == 1) {
                2e5
            } else if pressure && (trace.is_empty() || fresh) {
                3e4
            } else if rush && (elites.is_empty() || !breaches.is_empty()) {
                1e4
            } else {
                0.0
            };
            let family = if from_burst { 2 } else { u8::from(from_hold) };
            shortlist.push((priority, family, plan, horizon, i));
        }
        if let (Some(generator), Some((_, base, draft, native))) = (&burst, suffix_sources.first())
        {
            for variant in 0..12 {
                let Some(report) = generator.repair(draft, native, variant) else {
                    break;
                };
                let signature = serde_json::to_string(&report["actions"])?;
                if !suffix_seen.insert(signature) {
                    continue;
                }
                let number = trace.len() + 1;
                batch.push((
                    number,
                    root.join(format!("{number:04}")),
                    base.clone(),
                    report,
                ));
                break;
            }
        }
        let left = width - batch.len();
        // A known losing prefix can also invalidate drafts queued before its result.
        shortlist.retain(|(_, _, plan, horizon, _)| {
            let dead = (!long_fight || cap <= map.deploy_limit)
                && horizon.is_none()
                && dead_prefixes.iter().any(|(squad, prefix)| {
                    plan.starts_with(prefix)
                        && squad.iter().copied().eq(plan.iter().map(|d| d.operator))
                });
            pruned += usize::from(dead);
            !dead
        });
        // Rescore after each batch: the newest native leaks can change which
        // route matters. Compute the score once per draft, not per comparison.
        let mut ranked: Vec<_> = shortlist
            .drain(..)
            .map(|entry| {
                let score = entry.0 + screen(map, &units, &entry.2, &breaches);
                (score, entry)
            })
            .collect();
        ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
        if left > 0 && !failed_openers.is_empty() {
            if let Some(next) = ranked
                .iter()
                .position(|(_, (_, _, plan, _, _))| fresh_opener(plan))
            {
                ranked[..=next].rotate_right(1);
            }
        }
        if left >= 2 && !ranked.is_empty() {
            if let Some(diverse) = ranked.iter().position(|d| d.1 .1 != ranked[0].1 .1) {
                let other = ranked.remove(diverse);
                ranked.insert(1, other);
            }
        }
        let mut ranked = ranked.into_iter();
        while batch.len() < width {
            let Some((_, (_, family, plan, horizon, i))) = ranked.next() else {
                break;
            };
            let mut report = make_plan(
                pkg,
                info,
                map,
                &units,
                &policies,
                &plan,
                args,
                &pkg.content_hash,
                horizon.map(|s| s as f64),
            );
            if family == 3 {
                report["redeploy"] = true.into();
                add_line_replacements(&mut report, map, &units, &policies, &plan, cap);
            } else if family == 2 {
                burst
                    .as_ref()
                    .unwrap()
                    .complete(&mut report, &plan, cap, initial_burst + i / 4);
            } else if long_fight || family == 1 {
                report["redeploy"] = true.into();
                if let Some(lane) = map.routes.iter().max_by(|a, b| a.hp.total_cmp(&b.hp)) {
                    let guards: Vec<_> = plan
                        .iter()
                        .filter(|d| {
                            policies[d.operator].manual && policies[d.operator].defense >= 2.0
                        })
                        .map(|d| &units[d.operator].char_id)
                        .collect();
                    if long_fight && horizon.is_none() && !guards.is_empty() {
                        set_phase_guards(&mut report, &lane.enemies, guards);
                    }
                }
                add_reserves(&mut report, &reserves, map, &units, &policies, &plan, cap);
            } else {
                add_line_replacements(&mut report, map, &units, &policies, &plan, cap);
            }
            if info.matrix.is_some() {
                add_opening_support(&mut report, &units, cap);
            }
            // An adaptive repair can produce the same native input as a previous
            // draft. Compare after adding skills and reserves before spending a slot.
            if !submitted.insert(serde_json::to_vec(&report)?) {
                duplicates += 1;
                continue;
            }
            let number = trace.len() + batch.len() + 1;
            let path = root.join(format!("{number:04}"));
            batch.push((number, path, plan, report));
        }
        shortlist.extend(ranked.take(shortlist_limit).map(|(_, draft)| draft));
        if batch.is_empty() {
            continue;
        }
        failed_openers.clear();
        let results = std::thread::scope(|scope| {
            let handles: Vec<_> = workers
                .iter()
                .zip(&batch)
                .map(|(w, (_, path, _, r))| {
                    scope.spawn(move || verify(w, path, r, args.low_latency))
                })
                .collect();
            handles
                .into_iter()
                .map(|h| {
                    h.join()
                        .expect("原生评估线程异常")
                        .unwrap_or_else(|e| json!({"status":"error","error":format!("{e:#}")}))
                })
                .collect::<Vec<_>>()
        });
        for ((number, path, plan, mut report), native) in batch.into_iter().zip(results) {
            fs::create_dir_all(&path)?;
            report["formation"] = json!(plan
                .iter()
                .map(
                    |d| json!({"type":"deploy", "charId":units[d.operator].char_id,
                "row":d.cell.row,"col":d.cell.col,"direction":d.direction})
                )
                .collect::<Vec<_>>());
            save(&path.join("candidate.json"), &report)?;
            let score = feedback(&native, &path);
            let generated = report.get("prediction").is_none();
            let default_budget = usize::from(crate::DEFAULT_EVALUATION_BUDGET);
            let retry_budget = (draft_budget - lightweight_evaluations).min(default_budget);
            // A second fixed timeline must leave a slot for an ordinary native candidate.
            if !generated
                && number == 1
                && budget >= 3
                && draft_budget > default_budget
                && retry_budget > 0
                && native["status"] == "not-cleared"
                && native["won"] == true
            {
                fixed_candidate = fixed_timeline(retry_budget, &mut lightweight_evaluations)?
                    .filter(|(_, alternate)| {
                        alternate["squad"] != report["squad"]
                            || alternate["actions"] != report["actions"]
                    });
            }
            if generated && failed_opening(map, plan.len(), &native) {
                failed_openers.insert(units[plan[0].operator].char_id.as_str());
            }
            if generated
                && number < budget
                && proposal < draft_budget
                && !long_fight
                && map.civilians.is_empty()
                && native["status"] != "verified"
                && (best_generated.is_none_or(|(_, best)| score >= best) || adaptive.is_none())
            {
                adaptive = crate::adapt::Losses::from_native(&native)
                    .and_then(|loss| crate::adapt::repair(map, &units, &plan, &loss));
            }
            if long_fight
                && native["status"] != "verified"
                && native["resolvedActions"].is_array()
                && (score.2 as usize + 1 >= map.expected - map.civilian_count)
            {
                suffix_sources.push((score, plan.clone(), report.clone(), native.clone()));
                suffix_sources.sort_by_key(|s| Reverse(s.0));
                suffix_sources.truncate(4);
            }
            if native["feedback"]["gameResult"] == 2 && report["deployAnyReady"] != true {
                if let Some(consumed) = native["plannedActionsConsumed"].as_u64() {
                    // Keep the next attempted command and the entire ordered roster,
                    // because undeployed squad talents and a delayed deployment can matter.
                    let prefix = (consumed as usize + 1).min(plan.len());
                    if prefix < plan.len() {
                        dead_prefixes.push((
                            plan.iter().map(|d| d.operator).collect(),
                            plan[..prefix].to_vec(),
                        ));
                    }
                }
            }
            let kills = native["killedEnemies"]
                .as_i64()
                .or(native["feedback"]["killedEnemies"].as_i64());
            runs += usize::from(
                path.join("generation/probe/result.json").exists()
                    || path.join("probe/result.json").exists(),
            ) + usize::from(path.join("strict/probe/result.json").exists());
            let summary = json!({"candidate":number,"status":native["status"],"killed":kills,
                "seconds":score.3 as f64/1000.0,"remainingLife":native["remainingLife"].as_i64()
                .or(native["feedback"]["remainingLife"].as_i64()),"error":native["error"]});
            eprintln!(
                "#{number} {} · {} 个目标 · {:.1} 游戏秒",
                native["status"].as_str().unwrap_or("?"),
                kills.map_or_else(|| "未知".into(), |k| k.to_string()),
                score.3 as f64 / 1000.0
            );
            trace.push(summary);
            // A failed fixed replay ranks as a result without steering the native opening.
            if generated && score.0 > 0 {
                elites.push((score, plan));
                elites.sort_by_key(|e| Reverse(e.0));
                elites.truncate(5);
            }
            let settled = info.matrix.is_some()
                && matches!(native["status"].as_str(), Some("verified" | "not-cleared"));
            let rank = (settled, score);
            if generated && best_generated.is_none_or(|best| rank > best) {
                best_generated = Some(rank);
                breaches = leaked_types(&native);
            }
            if best_score.is_none_or(|best| rank > best) {
                best_score = Some(rank);
                if let Some(resolved) = native["resolvedActions"].as_array() {
                    let mut actions = resolved.clone();
                    for action in &mut actions {
                        let Some(actor) = report["squad"]
                            .as_array()
                            .and_then(|s| s.iter().find(|o| o["charId"] == action["charId"]))
                        else {
                            if let Some(name) = action["charId"]
                                .as_str()
                                .and_then(|id| pkg.record("character_table", "Characters", id))
                                .and_then(|record| record.str("Name"))
                            {
                                action["name"] = json!(name);
                            }
                            continue;
                        };
                        let Some(op) = units.iter().find(|op| {
                            actor["charId"] == op.char_id && actor["skillIndex"] == op.skill_index
                        }) else {
                            continue;
                        };
                        action["name"] = json!(op.name);
                        if action["type"] == "deploy" {
                            action["cost"] = json!(op.cost);
                            if let Some(dir) = crate::model::Direction::ALL
                                .into_iter()
                                .find(|d| json!(d) == action["direction"])
                            {
                                action["facing"] = json!(dir.label());
                            }
                        } else if action["type"] == "skill" {
                            action["skillId"] = json!(op.skill_id);
                            action["skillName"] = json!(op.skill_name);
                        }
                    }
                    report["actions"] = json!(actions);
                    let fields = report.as_object_mut().unwrap();
                    fields.remove("autoSkills");
                    fields.remove("deployOnReady");
                    fields.remove("deployAnyReady");
                    fields.remove("stageToolTiles");
                    fields.remove("skillTargetTiles");
                    fields.remove("relocateDeployments");
                    fields.remove("nightLighting");
                    fields.remove("redeploy");
                    fields.remove("stanceSkills");
                    fields.remove("emergencySkills");
                    fields.remove("skillNotBefore");
                    fields.remove("reserves");
                    fields.remove("phaseGuards");
                    fields.remove("tokenTiles");
                    fields.remove("protectedTypes");
                }
                report["status"] = match native["status"].as_str() {
                    Some("verified") => "verified",
                    Some("not-cleared") => "not-found",
                    _ => "unverified",
                }
                .into();
                report["candidate"] = json!(number);
                report["native"] = native;
                best = Some(report);
            }
        }
        if let Some(r) = best.as_mut() {
            r["evaluations"] = json!(trace.len());
            r["drafts"] = json!(proposal);
            if lightweight_evaluations > 0 {
                r["lightweightEvaluations"] = json!(lightweight_evaluations);
            }
            r["nativeRuns"] = json!(runs);
            r["searchSeed"] = json!(seed);
            r["prunedAfterDefeat"] = json!(pruned);
            r["duplicateNativeCandidates"] = json!(duplicates);
            r["nativeAttempts"] = json!(trace);
            r["nativeOutput"] = json!(root);
            r["continuedFrom"] = json!(args.continue_from);
            r["elapsedMs"] = json!(start.elapsed().as_millis() as u64);
            save(&root.join("solution.json"), r)?;
            if r["status"] == "verified" {
                break;
            }
        }
    }
    best.context("预算内没有可部署的不同候选")
}

#[cfg(test)]
mod phase_guard_tests {
    use super::*;

    #[test]
    fn guards_only_reference_distinct_final_squad_members() {
        let a = "deployed".to_owned();
        let dropped = "pruned-from-deck".to_owned();
        let mut candidate = json!({"squad":[{"charId": a}]});
        set_phase_guards(&mut candidate, &["boss".into()], vec![&dropped, &a, &a]);
        assert_eq!(
            candidate["phaseGuards"],
            json!({"enemies":["boss"],"skills":["deployed"]})
        );
        let mut empty = json!({"squad":[{"charId": a}]});
        set_phase_guards(&mut empty, &["boss".into()], vec![&dropped]);
        assert!(empty.get("phaseGuards").is_none());
    }
}
