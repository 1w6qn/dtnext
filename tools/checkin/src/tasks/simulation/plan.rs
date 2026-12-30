use super::{array, first_number, first_str, int, n, s, Cell, Member, Stage};
use anyhow::{ensure, Result};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

const ROLES: [&str; 8] = [
    "PIONEER", "TANK", "WARRIOR", "SNIPER", "CASTER", "MEDIC", "SUPPORT", "SPECIAL",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Deploy,
    Skill,
    Retreat,
    Reset,
    Usage,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Trigger {
    pub kills: i64,
    pub cost: f64,
    pub delta: f64,
    pub elapsed: f64,
    pub delay: f64,
    pub post_delay: f64,
    pub cooling: Option<usize>,
    pub timeout: Option<f64>,
}

#[derive(Clone, Copy)]
pub(super) struct Order {
    pub kind: Action,
    pub time: f64,
    pub member: usize,
    pub cell: Cell,
    pub direction: i32,
    pub cost: f64,
    pub usage: Option<i64>,
    pub times: i64,
    pub trigger: Trigger,
}

pub(super) struct Deployment {
    pub label: &'static str,
    pub actions: Vec<Order>,
    pub replay: bool,
    pub automatic: bool,
}

pub(super) fn script(
    stage: &Stage,
    roster: &mut Vec<Member>,
    script: &Value,
    replay: bool,
    strict: bool,
    notes: &mut Vec<String>,
) -> Result<Deployment> {
    let mut actions = Vec::new();
    let mut by_unique = HashMap::new();
    let mut by_cell = HashMap::new();
    let mut ignored = 0;
    for op in array(script) {
        let kind = match s(&op["kind"]) {
            "deploy" => Action::Deploy,
            "skill" => Action::Skill,
            "retreat" => Action::Retreat,
            "reset" => Action::Reset,
            "skillusage" => Action::Usage,
            _ => match op["op"].as_i64() {
                Some(0) => Action::Deploy,
                Some(1) => Action::Skill,
                Some(2) => Action::Retreat,
                _ => continue,
            },
        };
        let sign = &op["signiture"];
        let uid = first_number(&[&sign["uniqueId"], &op["uniqueId"]], -1.0) as i64;
        let char_id = first_str(&[&sign["charId"], &op["charId"]]);
        let cell = Cell(
            first_number(&[&op["pos"]["row"], &op["row"]], -1.0) as i32,
            first_number(&[&op["pos"]["col"], &op["col"]], -1.0) as i32,
        );
        let index = if kind == Action::Reset {
            Some(0)
        } else if char_id.starts_with("token_") || char_id.starts_with("trap_") {
            if kind == Action::Deploy {
                match super::roster::append_token(roster, char_id, None) {
                    Ok(index) => Some(index),
                    Err(error) if strict => return Err(error),
                    Err(error) => {
                        notes.push(format!("跳过召唤物 {char_id}（{error}）"));
                        None
                    }
                }
            } else {
                by_cell
                    .get(&cell)
                    .or_else(|| by_unique.get(&uid))
                    .copied()
                    .filter(|&id: &usize| roster[id].id == char_id)
                    .or_else(|| roster.iter().rposition(|m| m.id == char_id))
            }
        } else {
            roster
                .iter()
                .position(|m| m.id == char_id)
                .or_else(|| by_unique.get(&uid).copied())
                .or_else(|| roster.iter().position(|m| m.inst == uid))
                .or_else(|| {
                    (kind != Action::Deploy)
                        .then(|| by_cell.get(&cell).copied())
                        .flatten()
                })
        };
        let Some(member) = index else {
            ignored += 1;
            continue;
        };
        let mut cost = 0.0;
        if kind == Action::Deploy {
            if !stage.allows(cell, roster[member].position) {
                if !replay {
                    continue;
                }
                notes.push(format!(
                    "{} 录像中的部署格与地形表不符，沿用录像坐标",
                    roster[member].id
                ));
            }
            if uid >= 0 {
                by_unique.insert(uid, member);
            }
            by_cell.insert(cell, member);
            cost = op["cost"].as_f64().unwrap_or(roster[member].cost).max(0.0);
        }
        let t = &op["trigger"];
        let trigger = Trigger {
            kills: int(&t["kills"]),
            cost: n(&t["costs"]),
            delta: n(&t["costChanges"]),
            elapsed: n(&t["elapsedTime"]),
            delay: n(&t["preDelay"]),
            post_delay: n(&t["postDelay"]),
            cooling: t["cooling"].as_u64().map(|v| v as usize),
            timeout: t["timeout"].as_f64().filter(|v| *v >= 0.0),
        };
        actions.push(Order {
            kind,
            member,
            cell,
            cost,
            direction: (int(&op["direction"]) as i32).rem_euclid(4),
            time: op["time"]
                .as_f64()
                .unwrap_or_else(|| n(&op["timestamp"]) / 1000.0),
            usage: op["skillUsage"].as_i64(),
            times: int(&op["skillTimes"]).max(1),
            trigger,
        });
    }
    if ignored > 0 {
        ensure!(!strict, "严格推演有 {ignored} 个动作无法关联到编队");
        notes.push(format!("忽略 {ignored} 个无法关联到编队的操作"));
    }
    ensure!(
        actions.iter().any(|a| a.kind == Action::Deploy),
        "作战记录中没有可定位的部署操作"
    );
    actions.sort_by(|a, b| a.time.total_cmp(&b.time));
    Ok(Deployment {
        label: if replay {
            "录像推演"
        } else {
            "作业推演"
        },
        actions,
        replay,
        automatic: false,
    })
}

struct Tile {
    cell: Cell,
    distance: i32,
    progress: f64,
    incoming: i32,
}

fn direction(at: Cell, from: Cell) -> i32 {
    let dr = from.0 - at.0;
    let dc = from.1 - at.1;
    if dr.abs() >= dc.abs() {
        if dr < 0 {
            0
        } else {
            2
        }
    } else if dc < 0 {
        3
    } else {
        1
    }
}

struct Board {
    tiles: Vec<Tile>,
    route: Vec<Cell>,
}

impl Board {
    fn new(stage: &Stage) -> Self {
        let mut route = Vec::new();
        let mut seen = HashSet::new();
        let mut progress = HashMap::new();
        let main = stage
            .routes
            .iter()
            .enumerate()
            .max_by_key(|(index, r)| (r.points.len(), std::cmp::Reverse(*index)))
            .unwrap()
            .0;
        for (index, path) in stage.routes.iter().enumerate() {
            let steps = path.length as usize;
            let mut previous = None;
            for step in 0..=steps {
                let (row, col) = path.position(step as f64);
                let cell = Cell(row.round() as i32, col.round() as i32);
                if seen.insert(cell) {
                    route.push(cell);
                }
                if index == main || !progress.contains_key(&cell) {
                    progress.insert(
                        cell,
                        (
                            step as f64 / steps.max(1) as f64,
                            previous.map_or(2, |p| direction(cell, p)),
                        ),
                    );
                }
                previous = Some(cell);
            }
        }
        let mut tiles = Vec::new();
        for row in 0..stage.rows {
            for col in 0..stage.cols {
                let cell = Cell(row, col);
                if !stage.allows(cell, "ALL") {
                    continue;
                }
                let Some(nearest) = route.iter().min_by_key(|&&p| p.distance(cell)) else {
                    continue;
                };
                let (fraction, incoming) = progress[nearest];
                tiles.push(Tile {
                    cell,
                    distance: cell.distance(*nearest),
                    progress: fraction,
                    incoming: if *nearest == cell {
                        incoming
                    } else {
                        direction(cell, *nearest)
                    },
                });
            }
        }
        tiles.sort_by_key(|tile| tile.distance);
        Self { tiles, route }
    }

    fn pick(
        &self,
        stage: &Stage,
        member: &Member,
        variant: usize,
        used: &HashSet<Cell>,
        frontline: &[Cell],
    ) -> Option<(Cell, i32)> {
        let allowed = self
            .tiles
            .iter()
            .filter(|t| !used.contains(&t.cell) && stage.allows(t.cell, member.position));
        if member.melee() {
            let score = |tile: &Tile| match variant {
                0 => -tile.progress,
                1 => (tile.progress - 0.55).abs(),
                _ => tile.progress,
            };
            return allowed
                .min_by(|a, b| {
                    a.distance
                        .cmp(&b.distance)
                        .then_with(|| score(a).total_cmp(&score(b)))
                })
                .map(|tile| (tile.cell, tile.incoming));
        }
        let mut best = None;
        let mut score = -1;
        for tile in allowed {
            for direction in 0..4 {
                let covered = |&&p: &&Cell| member.covers(tile.cell, direction, p, false);
                let hits = self.route.iter().filter(covered).count() as i32;
                let allies = frontline.iter().filter(covered).count() as i32;
                let value = if member.role == "MEDIC" {
                    allies * 100 + hits
                } else {
                    hits * 10
                };
                if value > score {
                    score = value;
                    best = Some((tile.cell, direction));
                }
            }
        }
        best
    }
}

fn score(member: &Member) -> f64 {
    let utility = match member.role {
        "MEDIC" => 0.6,
        "PIONEER" => 0.4,
        "TANK" => 0.35,
        _ => 0.0,
    };
    member.stats.atk / member.stats.interval.max(0.2) * member.stats.speed.max(20.0)
        / 100.0
        / (10.0 + member.cost)
        + (member.stats.hp + 4.0 * member.stats.def).ln_1p() * 0.08
        + utility
}

fn teams(roster: &[Member], size: usize, budget: usize) -> Vec<Vec<usize>> {
    let mut order: Vec<_> = (0..roster.len()).collect();
    order.sort_by(|&a, &b| {
        score(&roster[b])
            .total_cmp(&score(&roster[a]))
            .then_with(|| roster[a].id.cmp(&roster[b].id))
    });
    let top = order[..size].to_vec();
    let mut balanced = Vec::new();
    for role in ROLES {
        if let Some(&id) = order.iter().find(|&&i| roster[i].role == role) {
            balanced.push(id);
        }
    }
    for &id in &order {
        if !balanced.contains(&id) {
            balanced.push(id);
        }
    }
    balanced.truncate(size);
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    let mut emit = |mut team: Vec<usize>| {
        let mut key = team.clone();
        key.sort_unstable();
        if seen.insert(key) {
            team.sort_by_key(|i| order.iter().position(|id| i == id));
            result.push(team);
        }
        result.len() >= budget
    };
    if emit(top.clone()) || emit(balanced.clone()) {
        return result;
    }
    for seed in [top, balanced] {
        for index in (0..size).rev() {
            for &replacement in order.iter().filter(|id| !seed.contains(id)) {
                let mut team = seed.clone();
                team[index] = replacement;
                if emit(team) {
                    return result;
                }
            }
        }
    }
    let pool = &order[..(size + 8).min(order.len())];
    for count in (1..=size).rev() {
        let mut indices: Vec<_> = (0..count).collect();
        loop {
            if emit(indices.iter().map(|&i| pool[i]).collect()) {
                return result;
            }
            let Some(index) = (0..count)
                .rev()
                .find(|&i| indices[i] < pool.len() - count + i)
            else {
                break;
            };
            indices[index] += 1;
            for next in index + 1..count {
                indices[next] = indices[next - 1] + 1;
            }
        }
    }
    result
}

pub(super) fn candidates(
    stage: &Stage,
    roster: &[Member],
    mode: &str,
    buffs: &Value,
) -> Result<Vec<Deployment>> {
    let variants = buffs["variants"].as_u64().unwrap_or(3).clamp(1, 3) as usize;
    let budget = buffs["maxEvaluations"]
        .as_u64()
        .unwrap_or(192)
        .clamp(1, 2000) as usize;
    let search = matches!(mode, "quest" | "campaign") || buffs["maxEvaluations"].is_number();
    let board = Board::new(stage);
    let teams = if search {
        let size =
            (buffs["maxSquadSize"].as_u64().unwrap_or(12).clamp(1, 12) as usize).min(stage.limit);
        teams(roster, size, budget)
    } else {
        vec![(0..roster.len()).collect()]
    };
    let mut plans = Vec::new();
    let mut seen = HashSet::new();
    for mut team in teams {
        team.sort_by_key(|&id| {
            ROLES
                .iter()
                .position(|&role| roster[id].role == role)
                .unwrap_or(ROLES.len())
        });
        for variant in 0..variants {
            let mut used = HashSet::new();
            let mut frontline = Vec::new();
            let mut actions = Vec::new();
            let mut dp = stage.initial_cost;
            let mut at = 0.0_f64;
            for &id in &team {
                if actions.len() >= stage.limit {
                    break;
                }
                let member = &roster[id];
                if member.cost > stage.max_cost {
                    continue;
                }
                let Some((cell, direction)) = board.pick(stage, member, variant, &used, &frontline)
                else {
                    continue;
                };
                let mut time = (2.0 + 2.5 * actions.len() as f64).max(at);
                dp = (dp + (time - at) / stage.cost_interval).min(stage.max_cost);
                if dp < member.cost && stage.cost_interval.is_finite() {
                    time += (member.cost - dp) * stage.cost_interval;
                    dp = member.cost;
                }
                if time > stage.horizon {
                    break;
                }
                at = time;
                dp = (dp - member.cost).max(0.0);
                actions.push(Order {
                    kind: Action::Deploy,
                    time,
                    member: id,
                    cell,
                    direction,
                    cost: member.cost,
                    usage: Some(if buffs["manualSkills"] == "unused" {
                        0
                    } else {
                        1
                    }),
                    times: 1,
                    trigger: Trigger::default(),
                });
                used.insert(cell);
                if member.melee() {
                    frontline.push(cell);
                }
            }
            let key: Vec<_> = actions
                .iter()
                .map(|a| (a.member, a.cell, a.direction))
                .collect();
            if !actions.is_empty() && seen.insert(key) {
                plans.push(Deployment {
                    label: ["堵出口", "中段", "靠出生点"][variant],
                    actions,
                    replay: false,
                    automatic: true,
                });
            }
            if plans.len() >= budget {
                return Ok(plans);
            }
        }
    }
    Ok(plans)
}
