use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

// 2.8.01 同版 ACT3 资源的十二张主图均为 36×55。按 TileKey 矩阵逐格匹配
// *_sub_01/02/03 得到这些副本左下角与尺寸。仅用于标示部署所在区域，不推断座位或回合。
pub(super) fn has_layout(meta: &Value) -> bool {
    let Some(stage) = meta["stageId"].as_str() else {
        return false;
    };
    let key = stage
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    meta["app"]["version"] == "2.8.01"
        && key
            .strip_prefix("level_act3autochess_m")
            .is_some_and(|n| n.len() == 2 && n.parse::<u8>().is_ok_and(|v| (1..=12).contains(&v)))
}

#[derive(Deserialize)]
struct Cell {
    row: i32,
    col: i32,
}

impl Cell {
    fn region(&self) -> Option<(&'static str, [i32; 2])> {
        for (name, h, w, rows, cols) in [
            ("sub_01", 7, 20, &[0, 29][..], &[0, 35][..]),
            ("sub_02", 6, 21, &[8][..], &[17][..]),
            ("sub_03", 13, 21, &[15][..], &[0, 34][..]),
        ] {
            for &y in rows {
                for &x in cols {
                    if (y..y + h).contains(&self.row) && (x..x + w).contains(&self.col) {
                        return Some((name, [y, x]));
                    }
                }
            }
        }
        None
    }
}

#[derive(Default, Serialize)]
pub(super) struct Geometry {
    copies: BTreeMap<&'static str, BTreeSet<[i32; 2]>>,
    unplaced: u64,
}

impl Geometry {
    pub(super) fn region(&self) -> &'static str {
        if self.unplaced == 0 && self.copies.len() == 1 {
            self.copies.keys().next().copied().unwrap()
        } else {
            "mixed_or_unknown"
        }
    }
}

#[derive(Default, Deserialize)]
struct Actor<'a> {
    #[serde(borrow)]
    side: Option<&'a str>,
    #[serde(borrow)]
    id: Option<&'a str>,
    inst: Option<i64>,
}

impl Actor<'_> {
    fn family(&self) -> &str {
        self.id
            .and_then(|id| id.split_once('_'))
            .map_or("", |(kind, _)| kind)
    }

    fn label(&self) -> Option<&str> {
        self.side.filter(|s| !matches!(*s, "none" | ""))
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Event<'a> {
    #[serde(borrow)]
    src: Option<Actor<'a>>,
    #[serde(borrow)]
    dst: Option<Actor<'a>>,
    #[serde(borrow)]
    enemy_id: Option<&'a str>,
    position: Option<Cell>,
}

#[derive(Default, Serialize)]
pub(super) struct Sides {
    enemy_to_enemy: u64,
    missing_or_none: u64,
    other: u64,
    both_enemy_by_template: BTreeMap<&'static str, u64>,
}

impl Sides {
    fn count(&mut self, src: &Actor<'_>, dst: &Actor<'_>) {
        match (src.label(), dst.label()) {
            (Some("enemy"), Some("enemy")) => self.enemy_to_enemy += 1,
            (Some(_), Some(_)) => {
                self.other += 1;
                return;
            }
            _ => {
                self.missing_or_none += 1;
                return;
            }
        }
        let same = src
            .inst
            .zip(dst.inst)
            .is_some_and(|(a, b)| a > 0 && a == b && src.id == dst.id);
        let key = match (src.family(), dst.family()) {
            ("char", "enemy") => "char_to_enemy",
            ("enemy", "char") => "enemy_to_char",
            ("enemy", "enemy") if same => "enemy_same_id_inst",
            ("enemy", "enemy") => "enemy_pair_other",
            ("char", "char") if same => "char_same_id_inst",
            ("char", "char") => "char_pair_other",
            ("token", "enemy") => "token_to_enemy",
            ("enemy", "token") => "enemy_to_token",
            _ => "other",
        };
        *self.both_enemy_by_template.entry(key).or_default() += 1;
    }
}

#[derive(Default)]
struct Spawns {
    open: u64,
    last_exit: Option<i64>,
    spawned: u64,
    leaked: u64,
}

#[derive(Default, Serialize)]
struct Carry {
    matched_by_enemy_id: u64,
    leaks_without_spawn: u64,
    spawns_beyond_leaks: u64,
}

impl Carry {
    fn compare(previous: &BTreeMap<String, u64>, current: &BTreeMap<String, Spawns>) -> Self {
        let mut result = Self::default();
        for (id, enemy) in current {
            let leaked = previous.get(id).copied().unwrap_or_default();
            result.matched_by_enemy_id += leaked.min(enemy.spawned);
            result.spawns_beyond_leaks += enemy.spawned.saturating_sub(leaked);
        }
        result.leaks_without_spawn = previous.values().sum::<u64>() - result.matched_by_enemy_id;
        result
    }
}

#[derive(Default, Serialize)]
pub(super) struct Checks {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) deployment_layout: Option<Geometry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    preceding_sub_01_leaks: Option<Carry>,
    pub(super) bounded_template_counts: bool,
    unreadable_events: u64,
    missing_enemy_id: u64,
    exits_without_prior_spawn: u64,
    spawns_without_exit: u64,
    char_hits_after_deploy_and_spawn: u64,
    char_hits_missing_template_link: u64,
    char_hits_matching_deploy_inst: u64,
    char_hits_without_open_spawn: u64,
    of_which_same_tick_as_exit: u64,
    skill_casts_matching_deploy_inst: u64,
}

impl Checks {
    pub(super) fn counts_closed(&self) -> bool {
        self.unreadable_events == 0
            && self.missing_enemy_id == 0
            && self.exits_without_prior_spawn == 0
            && self.spawns_without_exit == 0
    }
}

// deploy 和 skill_cast 的 inst 可直接比较。伤害回调的 inst 可能属于另一序列，
// 同名棋子也可同时在场。这里只匹配原值并单独计数，不从回调顺序重建实例映射。
#[derive(Default)]
pub(super) struct Trace {
    deployed: BTreeMap<String, BTreeSet<i64>>,
    enemies: BTreeMap<String, Spawns>,
    checks: Checks,
    previous_leaks: Option<BTreeMap<String, u64>>,
}

impl Trace {
    pub(super) fn observe(
        &mut self,
        line: &[u8],
        kind: &str,
        tick: Option<i64>,
        layout: bool,
        sides: &mut Sides,
    ) {
        if !matches!(
            kind,
            "deploy" | "spawn" | "kill" | "leak" | "enemy_finish" | "damage" | "skill_cast"
        ) {
            return;
        }
        let event = serde_json::from_slice::<Event<'_>>(line).unwrap_or_else(|_| {
            self.checks.unreadable_events += 1;
            Event::default()
        });
        let src = event.src.unwrap_or_default();
        match kind {
            "deploy" => {
                if layout {
                    let seen = self
                        .checks
                        .deployment_layout
                        .get_or_insert_with(Geometry::default);
                    match event.position.as_ref().and_then(Cell::region) {
                        Some((name, cell)) => {
                            seen.copies.entry(name).or_default().insert(cell);
                        }
                        None => seen.unplaced += 1,
                    }
                }
                if let Some(id) = src.id.filter(|s| !s.is_empty()) {
                    let instances = self.deployed.entry(id.to_owned()).or_default();
                    if let Some(inst) = src.inst.filter(|&v| v > 0) {
                        instances.insert(inst);
                    }
                }
            }
            "spawn" | "kill" | "leak" | "enemy_finish" => {
                let Some(id) = event.enemy_id.filter(|s| !s.is_empty()) else {
                    self.checks.missing_enemy_id += 1;
                    return;
                };
                let spawns = self.enemies.entry(id.to_owned()).or_default();
                if kind == "spawn" {
                    spawns.spawned += 1;
                    spawns.open += 1;
                } else {
                    spawns.last_exit = tick;
                    spawns.leaked += u64::from(kind == "leak");
                    if spawns.open > 0 {
                        spawns.open -= 1;
                    } else {
                        self.checks.exits_without_prior_spawn += 1;
                    }
                }
            }
            "damage" | "skill_cast" => {
                let deployed = src.id.and_then(|id| self.deployed.get(id));
                let exact = deployed
                    .zip(src.inst)
                    .is_some_and(|(ids, id)| ids.contains(&id));
                if kind == "skill_cast" {
                    self.checks.skill_casts_matching_deploy_inst += u64::from(exact);
                    return;
                }
                let dst = event.dst.unwrap_or_default();
                sides.count(&src, &dst);
                if src.family() != "char" || dst.family() != "enemy" {
                    return;
                }
                self.checks.char_hits_matching_deploy_inst += u64::from(exact);
                let seen = dst.id.and_then(|id| self.enemies.get(id));
                if deployed.is_some() && seen.is_some_and(|e| e.spawned > 0) {
                    self.checks.char_hits_after_deploy_and_spawn += 1;
                } else {
                    self.checks.char_hits_missing_template_link += 1;
                }
                if seen.is_none_or(|e| e.open == 0) {
                    self.checks.char_hits_without_open_spawn += 1;
                    if tick.is_some() && seen.and_then(|e| e.last_exit) == tick {
                        self.checks.of_which_same_tick_as_exit += 1;
                    }
                }
            }
            _ => unreachable!(),
        }
    }

    pub(super) fn finish(&mut self, combat: bool) -> Checks {
        let mut trace = std::mem::take(self);
        trace.checks.spawns_without_exit = trace.enemies.values().map(|v| v.open).sum();
        // 仅对相邻两个战斗候选比较模板多重集。只传递上一段明确的 leak，绝不借清场事件补齐。
        if combat && trace.checks.missing_enemy_id == 0 && trace.checks.unreadable_events == 0 {
            match trace
                .checks
                .deployment_layout
                .as_ref()
                .map(Geometry::region)
            {
                Some("sub_01") => {
                    self.previous_leaks = Some(
                        trace
                            .enemies
                            .into_iter()
                            .filter(|(_, e)| e.leaked > 0)
                            .map(|(id, e)| (id, e.leaked))
                            .collect(),
                    );
                }
                Some("sub_02") => {
                    if let Some(previous) = trace.previous_leaks {
                        trace.checks.preceding_sub_01_leaks =
                            Some(Carry::compare(&previous, &trace.enemies));
                    }
                }
                _ => {}
            }
        }
        trace.checks
    }
}
