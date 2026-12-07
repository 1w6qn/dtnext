use std::cell::LazyCell;
use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Result, ensure};
use dtnext_data::Package;
use serde_json::{Value, json};

use crate::input::StageInfo;
use crate::level::Geometry;
use crate::model::{Deploy, Direction, Placement};
use crate::operator_data::{blackboard, selected_skill};
use crate::roster::Operator;
use crate::simulation::attack_cells;
use crate::{Args, member, proposals};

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
struct SkillPolicy {
    manual: bool,
    stance: bool,
    emergency: bool,
    duration: f64,
    defense: f64,
}

fn policy(pkg: &Package, op: &Operator) -> SkillPolicy {
    let skill = selected_skill(pkg, op);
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
    let Some(data) = selected_skill(pkg, op) else {
        return 0.0;
    };
    let manual = data.i64("SkillType") == Some(1);
    let duration = f64::from(data.f32("Duration").unwrap_or(0.0));
    let sp = data.table("SpData");
    let cost = sp.and_then(|r| r.i64("SpCost")).unwrap_or(0).max(1) as f64;
    let initial = sp.and_then(|r| r.i64("InitSp")).unwrap_or(0) as f64;
    let stats = blackboard(Some(data));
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
    let skill = selected_skill(pkg, op);
    let values = blackboard(skill);
    let value = |k: &str| values.get(k).copied().unwrap_or(0.0);
    let desc = skill.and_then(|s| s.str("Description")).unwrap_or("");
    let sp = skill.and_then(|s| s.table("SpData"));
    let wait = sp.map_or(0, |r| {
        r.i64("SpCost").unwrap_or(0) - r.i64("InitSp").unwrap_or(0)
    });
    let burst = 1.0 / (1.0 + wait.max(0) as f64 / 15.0);
    let scale = values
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
            let skill_range = selected_skill(pkg, op)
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
            report["stageToolTiles"] = json!(
                sites
                    .into_iter()
                    .take(24)
                    .map(|(_, cell)| cell)
                    .collect::<Vec<_>>()
            );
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

pub fn solve(
    pkg: &Package,
    info: &StageInfo,
    map: &Geometry,
    choices: &[Vec<Operator>],
    args: &Args,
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
        if let Some(mut candidate) = burst.as_ref().and_then(|p| p.repair(&draft, &result, i)) {
            candidate["status"] = "candidate".into();
            candidate["native"] = Value::Null;
            candidate["nativeFeedbackUsed"] = true.into();
            return Ok(candidate);
        }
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
    Ok(candidate)
}
