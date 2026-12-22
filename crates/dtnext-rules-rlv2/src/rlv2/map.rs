//! 关卡池依赖 Stages 的内容包顺序。官服抓包中跨列边的纵向距离可大于一格。
//! 后期主题 rogue_4 到 rogue_6 的布局和权重缺少足量官服样本。

use crate::rlv2::content::RogueTables;
use dtnext_rules_core::prelude::*;
use super::content::stage_pool;
use super::event_kind::*;
use super::pools::{PoolKind, RunPoolConfig};

mod castle;
mod config;
mod rogue5;
mod investigation;
pub(super) use investigation::generate_investigation;
pub(super) use rogue5::battle_pool as jiyuan_battle_pool;
pub mod rogue6;
pub(crate) use castle::{generate_castle_zone, mask_castle_zone, refresh_castle_fog};
use config::FloorConfig;
pub use config::{MapConfig, RunMapConfig};

fn missing_layout(theme: &str, floor: i64, kind: &str) -> RuleError {
    RuleError::bad_request(format!("所选原包无法核对 {theme} 第 {floor} 层{kind}的完整节点、连边与抽取规则，不能生成新地图"))
}

pub(super) fn custom_floor_config(
    state: &mut PlayerState, pkg: &Package, theme: &str, floor: i64, kind: &str,
) -> RuleResult<RunMapConfig> {
    if !pkg.allows_custom_rlv2_layouts() {
        return Err(missing_layout(theme, floor, kind));
    }
    let snapshot = crate::ext::ext_get(state, &["rlv2", "run", "mapConfigV1"])
        .ok_or_else(|| missing_layout(theme, floor, kind))?;
    let config = RunMapConfig::from_snapshot(theme, &snapshot)?;
    if config.floor(floor).is_none() {
        return Err(missing_layout(theme, floor, kind));
    }
    Ok(config)
}

pub(crate) use rogue5::Rogue5FloorOptions;
use rogue6::{ROGUE6_F1_FAR, ROGUE6_F1_NEAR, rogue6_types};
pub use rogue6::{
    Rogue6Floor, Rogue6FloorOptions, Rogue6Route, generate_rogue6_floor, rogue6_portal_templates,
};

struct Rng {
    state: u64,
}

impl Rng {
    fn new(seed: u64, key: &str) -> Self {
        Self {
            state: fnv1a(seed, key) | 1,
        }
    }

    fn next_f64(&mut self) -> f64 {
        crate::random::next_f64(&mut self.state)
    }

    fn below(&mut self, n: usize) -> usize {
        if n <= 1 {
            0
        } else {
            (self.next_f64() * n as f64) as usize
        }
    }

    fn chance(&mut self, p: f64) -> bool {
        self.next_f64() < p
    }
}

fn fnv1a(seed: u64, key: &str) -> u64 {
    let mut hash: u64 = 0xCBF2_9CE4_8422_2325;
    for byte in seed.to_le_bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
    }
    for byte in key.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
    }
    hash
}

fn max_zone(theme: &str) -> Option<i64> {
    match theme {
        "rogue_1" | "rogue_6" => Some(6),
        "rogue_2" | "rogue_3" => Some(7),
        "rogue_4" | "rogue_5" => Some(8),
        _ => None,
    }
}

/// 生成公开地图与可选的迷雾真相，真相只能写入 dnExt。
pub(crate) fn generate_zone(
    pkg: &Package,
    theme: &str,
    zone: i64,
    seed: u64,
    config: Option<&RunMapConfig>,
    rogue5_options: Rogue5FloorOptions,
) -> RuleResult<(Value, Option<Value>)> {
    if zone < 1 {
        return Err(RuleError::bad_request(format!("非法层号：{zone}")));
    }
    let Some(detail) = pkg.rogue_detail(theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let max_zone = max_zone(theme)
        .ok_or_else(|| RuleError::bad_request(format!("未知集成战略主题：{theme}")))?;
    if zone > max_zone {
        return Err(RuleError::bad_request(format!(
            "主题 {theme} 只有 {max_zone} 层，请求第 {zone} 层"
        )));
    }
    let default = FloorConfig::default();
    let rules = config.and_then(|config| config.floor(zone)).unwrap_or(&default);
    let seed = if zone == 1 { seed } else { fnv1a(seed, &format!("map|zone|{theme}|{zone}")) };
    let grid = match (theme, zone) {
        ("rogue_2", 1) => grid_rogue2(&detail, seed, rules),
        ("rogue_3", 1) => grid_rogue3(&detail, seed, rules),
        ("rogue_4", 1) => grid_rogue4(&detail, seed, rules),
        ("rogue_2", _) => grid_rogue2_zone(&detail, zone, seed, rules, 0),
        ("rogue_3", _) => grid_rogue3_zone(&detail, zone, seed, rules),
        ("rogue_4", _) => grid_rogue4_zone_inner(&detail, zone, seed, rules, false),
        ("rogue_5", _) => return Ok((rogue5::generate(&detail, zone, seed, rules, rogue5_options)?, None)),
        _ => return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}"))),
    };
    let truth = (theme == "rogue_3").then(|| grid.truth());
    Ok((grid.into_zone(), truth))
}

pub(crate) fn generate_rogue2_run_zone(detail: &Record<'_>, zone: i64, seed: u64, config: Option<&RunMapConfig>, variations: Vec<String>) -> Value {
    let default = FloorConfig::default();
    let rules = config.and_then(|config| config.floor(zone)).unwrap_or(&default);
    let seed = fnv1a(seed, &format!("map|zone|rogue_2|{zone}"));
    let bonus_columns = if variations.iter().any(|id| id == "rogue_2_variation_1") { 2 } else { 0 };
    let mut grid = grid_rogue2_zone(detail, zone, seed, rules, bonus_columns);
    grid.variation = variations;
    grid.into_zone()
}

pub(crate) fn generate_rogue2_hidden_zone(detail: &Record<'_>, seed: u64) -> Option<Value> {
    let mut grid = Grid::new(seed, 7, vec![2, 2, 2, 1]);
    for y in 0..2 {
        grid.set_type(0, y, WISH);
        for x in 1..=2 {
            grid.set_type(x, y, BATTLE_NORMAL);
            let mut rng = Rng::new(seed, &format!("map|hidden_battle|{x}|{y}"));
            let floor = 5 + rng.below(2);
            let stages = stage_pool(detail, &format!("ro2_n_{floor}_"));
            grid.set_stage(x, y, pick_stage(&mut rng, &stages)?);
        }
    }
    let mut rng = Rng::new(seed, "map|hidden_boss");
    let bosses = ["ro2_b_8", "ro2_b_9", "ro2_b_10"].into_iter()
        .filter_map(|stage| first_stage(detail, stage))
        .collect::<Vec<_>>();
    grid.set_type(3, 0, BATTLE_BOSS);
    grid.set_stage(3, 0, pick_stage(&mut rng, &bosses)?);
    grid.set_zone_end(3, 0);
    grid.build_edges(true, Vertical::None, &FloorConfig::default());
    Some(grid.into_zone())
}

pub(crate) fn generate_rogue3_portal_zone(
    detail: &Record<'_>,
    zone_id: &str,
    zone_index: i64,
    seed: u64,
    pool_config: Option<&RunPoolConfig>,
) -> Option<(Value, Value)> {
    let mut parts = zone_id.strip_prefix("zone_s_")?.split('_');
    let floor = parts.next()?.parse::<i64>().ok().filter(|floor| (2..=6).contains(floor))?;
    let layout = parts.next()?;
    let heights = match layout {
        "1a" | "3c" => vec![2, 3],
        "1b" => vec![2, 3, 2],
        "1c" | "2a" | "2c" => vec![2, 2, 2],
        "1d" => vec![2, 3, 1],
        "1e" => vec![2, 2, 1],
        "2b" => vec![3, 3],
        "3a" => vec![3, 1],
        "3b" => vec![3, 2],
        _ => return None,
    };
    let mut grid = Grid::new(seed, zone_index, heights);
    let last = grid.columns.len() - 1;
    let mut fixed_rng = Rng::new(seed, &format!("portal|types|{zone_index}"));
    for (x, column) in grid.columns.iter_mut().enumerate() {
        for (y, node) in column.iter_mut().enumerate() {
            let mut rng = Rng::new(seed, &format!("sami|portal|{zone_id}|{x}|{y}"));
            node.kind = match zone_id {
                "zone_s_3_1a_1" => match (x, y) {
                    (0, 0) | (1, 2) => BATTLE_ELITE,
                    (0, 1) => BATTLE_NORMAL,
                    (1, 0) => [EXPEDITION, BATTLE_ELITE][fixed_rng.below(2)],
                    _ => [EXPEDITION, BATTLE_NORMAL][fixed_rng.below(2)],
                },
                "zone_s_2_2a_2" => match (x, y) {
                    (0, 1) | (2, _) => REST,
                    _ => INCIDENT,
                },
                _ => match (layout, x) {
                    ("2b", _) => BATTLE_SHOP,
                    ("2a" | "2c", _) => [INCIDENT, REST, SACRIFICE][rng.below(3)],
                    ("3a", x) if x == last => WISH,
                    (id, x) if id.starts_with('3') || x == 0 => [BATTLE_NORMAL, BATTLE_ELITE][rng.below(2)],
                    (_, x) if x == last => [INCIDENT, ENTERTAINMENT][rng.below(2)],
                    _ => [BATTLE_NORMAL, INCIDENT, REST, EXPEDITION][rng.below(4)],
                },
            };
            node.stage = portal_stage(detail, floor, node.kind, seed, zone_index, &format!("{x}:{y}"), pool_config);
            node.zone_end = x == last;
        }
    }
    match zone_id {
        "zone_s_3_1a_1" => {
            for node in &mut grid.columns[1] {
                node.visibility = Some(2);
            }
            grid.add_edge(0, 0, 1, 0, false);
            grid.add_edge(0, 0, 1, 1, false);
            grid.add_edge(0, 1, 1, 2, false);
        }
        "zone_s_2_2a_2" => {
            for y in 0..2 {
                for x in 1..=2 {
                    grid.columns[x][y].visibility = Some(1);
                    grid.add_edge(x - 1, y, x, y, false);
                }
            }
        }
        _ => {
            grid.mask_sami();
            grid.build_edges(false, Vertical::None, &FloorConfig::default());
        }
    }
    Some(project_sami_portal(grid, zone_id))
}

fn project_sami_portal(mut grid: Grid, zone_id: &str) -> (Value, Value) {
    if let Some((layout, suffix)) = zone_id.rsplit_once('_') {
        let variation = if layout.ends_with("_2b") {
            "variation_shop".to_owned()
        } else if layout.ends_with("_2a") || layout.ends_with("_2c") {
            "variation_shelter".to_owned()
        } else {
            format!("variation_{suffix}")
        };
        grid.variation = vec![variation];
    }
    let truth = grid.truth();
    (grid.into_zone_with_id(zone_id), truth)
}
pub(crate) fn generate_rogue4_hidden_zone(
    detail: &Record<'_>,
    zone_id: &str,
    zone_index: i64,
    source_floor: i64,
    seed: u64,
    layout_index: usize,
) -> Option<Value> {
    if zone_id == "zone_portal_travel_1" {
        let mut grid = grid_rogue4_zone_inner(detail, 4, seed, &FloorConfig::default(), true);
        grid.zone = zone_index;
        return Some(grid.into_zone_with_id(zone_id));
    }
    let layouts: &[&[&[i64]]] = &[
        &[&[REST], &[SHOP], &[BATTLE_NORMAL, BATTLE_NORMAL], &[INCIDENT]],
        &[&[DUEL], &[WISH, WISH], &[BATTLE_ELITE]],
        &[&[BATTLE_NORMAL, BATTLE_NORMAL], &[WISH], &[BATTLE_ELITE]],
        &[&[BATTLE_NORMAL], &[WISH], &[BATTLE_ELITE]],
        &[&[BATTLE_ELITE, BATTLE_ELITE], &[STORY, STORY], &[BATTLE_BOSS]],
        &[&[INCIDENT], &[INCIDENT], &[INCIDENT], &[STORY]],
    ];
    let layout = *layouts.get(layout_index)?;
    let heights = layout.iter().map(|column| column.len()).collect::<Vec<_>>();
    let mut grid = Grid::new(seed, zone_index, heights);
    let mut normal = stage_pool(detail, &format!("ro4_n_{source_floor}_"));
    let elite_floor = if layout_index == 4 { 4 } else { source_floor };
    let mut elite = stage_pool(detail, &format!("ro4_e_{elite_floor}_"));
    let mut duel = stage_pool(detail, "ro4_duel_");
    duel.retain(|id| id != "ro4_duel_b");
    let boss = stage_pool(detail, &format!("ro4_b_{source_floor}"));
    if normal.is_empty() {
        normal = stage_pool(detail, "ro4_n_");
    }
    if elite.is_empty() {
        elite = stage_pool(detail, "ro4_e_");
    }
    let mut boss = boss;
    if boss.is_empty() {
        boss = stage_pool(detail, "ro4_b_");
    }
    let ed3_boss = if layout_index == 4 {
        stage_pool(detail, "ro4_t_7").into_iter().next()
    } else {
        None
    };
    for (x, column) in layout.iter().enumerate() {
        for (y, ty) in column.iter().enumerate() {
            grid.set_type(x, y, *ty);
            if x + 1 == layout.len() {
                grid.set_zone_end(x, y);
            }
            let pool = match ty {
                &SHOP => {
                    assign_shop_stage(&mut grid, detail, "rogue_4", source_floor, x, y);
                    continue;
                }
                &BATTLE_NORMAL => &normal,
                &BATTLE_ELITE => &elite,
                &DUEL => &duel,
                &BATTLE_BOSS => &boss,
                _ => continue,
            };
            if *ty == BATTLE_BOSS {
                if let Some(stage) = ed3_boss.as_ref() {
                    grid.set_stage(x, y, stage.clone());
                    continue;
                }
            }
            let mut rng = Rng::new(seed, &format!("hidden-stage|{x}|{y}"));
            if let Some(stage) = pick_stage(&mut rng, pool) {
                grid.set_stage(x, y, stage);
            }
        }
    }
    grid.build_edges(true, Vertical::None, &FloorConfig::default());
    Some(grid.into_zone_with_id(zone_id))
}

fn portal_stage(
    detail: &Record<'_>,
    floor: i64,
    node_type: i64,
    seed: u64,
    zone_index: i64,
    node_key: &str,
    pool_config: Option<&RunPoolConfig>,
) -> Option<String> {
    let (prefix, kind) = match node_type {
        BATTLE_SHOP => return shop_stage(detail, "rogue_3", floor),
        BATTLE_NORMAL => ("n", PoolKind::StageNormal),
        BATTLE_ELITE => ("e", PoolKind::StageElite),
        _ => return None,
    };
    let pool = stage_pool(detail, &format!("ro3_{prefix}_{floor}_"));
    if let Some(config) = pool_config.filter(|config| config.has_pool(kind)) {
        return weighted_stage(
            &pool,
            config,
            kind,
            seed,
            &format!("portal|stage|{zone_index}|{node_key}"),
        );
    }
    let mut rng = Rng::new(seed, &format!("portal|stage|{zone_index}|{node_key}"));
    pick_stage(&mut rng, &pool)
}

pub(crate) fn apply_stage_pool_config(
    generated: &mut Value,
    truth: Option<&mut Value>,
    detail: &Record<'_>,
    theme: &str,
    zone: i64,
    seed: u64,
    config: &RunPoolConfig,
) {
    let zone_key = if theme == "rogue_6" {
        (999 + zone).to_string()
    } else {
        zone.to_string()
    };
    let Some(nodes) = generated
        .get_mut("zones")
        .and_then(|zones| zones.get_mut(&zone_key))
        .and_then(|zone| zone.get_mut("nodes"))
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    let mut truth_nodes = truth
        .and_then(|value| value.get_mut("nodes"))
        .and_then(Value::as_object_mut);
    for (index, node) in nodes.iter_mut() {
        let public_type = node.field_i64("type").unwrap_or(0);
        let truth_type = truth_nodes
            .as_ref()
            .and_then(|map| map.get(index))
            .and_then(|value| value.get("type"))
            .and_then(Value::as_i64)
            .unwrap_or(public_type);
        let kind = if truth_type & BATTLE_BOSS != 0 {
            PoolKind::StageBoss
        } else if truth_type & BATTLE_ELITE != 0 {
            PoolKind::StageElite
        } else if truth_type & BATTLE_NORMAL != 0 {
            PoolKind::StageNormal
        } else {
            continue;
        };
        // 剧情线路指定的首领不能被通用池换成另一结局。
        let story_boss = matches!(theme, "rogue_5" | "rogue_6")
            || (theme == "rogue_1" && zone >= 5);
        if (story_boss && kind == PoolKind::StageBoss) || !config.has_pool(kind) {
            continue;
        }
        let prefix_kind = match kind {
            PoolKind::StageBoss => "b",
            PoolKind::StageElite => "e",
            PoolKind::StageNormal => "n",
            _ => continue,
        };
        let pool = if theme == "rogue_1" && kind == PoolKind::StageBoss {
            castle::midgame_boss_pool(detail)
        } else if theme == "rogue_5" && matches!(zone, 6 | 7) {
            rogue5::battle_pool(detail, zone, prefix_kind)
        } else {
            stage_pool(detail, &format!("ro{}_{prefix_kind}_{zone}_", theme_number(theme)))
        };
        let Some(stage) = weighted_stage(&pool, config, kind, seed, index) else {
            node.as_object_mut().map(|object| object.remove("stage"));
            if let Some(map) = truth_nodes.as_deref_mut() {
                if let Some(value) = map.get_mut(index) {
                    value.as_object_mut().map(|object| object.remove("stage"));
                }
            }
            continue;
        };
        if public_type & (BATTLE_NORMAL | BATTLE_ELITE | BATTLE_BOSS) != 0 {
            node["stage"] = json!(stage.clone());
        } else if let Some(object) = node.as_object_mut() {
            object.remove("stage");
        }
        if let Some(map) = truth_nodes.as_deref_mut() {
            if let Some(value) = map.get_mut(index) {
                if let Some(object) = value.as_object_mut() {
                    object.insert("stage".into(), json!(stage));
                }
            }
        }
    }
}

fn weighted_stage(
    pool: &[String],
    config: &RunPoolConfig,
    kind: PoolKind,
    seed: u64,
    key: &str,
) -> Option<String> {
    if pool.is_empty() {
        return None;
    }
    let total: usize = pool
        .iter()
        .map(|id| usize::from(config.weight(kind, id).unwrap_or(1)))
        .sum();
    if total == 0 {
        return None;
    }
    let mut rng = Rng::new(seed, &format!("map|stage-pool|{key}"));
    let mut selected = rng.below(total);
    for id in pool {
        let weight = usize::from(config.weight(kind, id).unwrap_or(1));
        if selected < weight {
            return Some(id.clone());
        }
        selected -= weight;
    }
    None
}

enum Vertical {
    None,
    From(usize),
    ChanceFrom(usize, f64),
}

struct Node {
    kind: i64,
    stage: Option<String>,
    visibility: Option<i64>,
    zone_end: bool,
    next: Vec<(usize, usize, bool)>,
}

impl Node {
    fn add_edge(&mut self, x: usize, y: usize, key: bool) {
        if let Some(edge) = self.next.iter_mut().find(|edge| (edge.0, edge.1) == (x, y)) {
            edge.2 |= key;
        } else {
            self.next.push((x, y, key));
        }
    }

    fn project(mut self, x: usize, y: usize, index: &str) -> Value {
        // 层尾节点不公开纵向边。迷雾只遮蔽下发内容，预分配关卡仍保留在真相中。
        if self.zone_end {
            self.next.clear();
        }
        self.next.sort_by_key(|&(tx, ty, _)| (tx, ty));
        let next = self.next.into_iter().map(|(x, y, key)| {
            let mut edge = json!({"x":x,"y":y});
            if key {
                edge["key"] = json!(true);
            }
            edge
        }).collect::<Vec<_>>();
        let hidden = self.visibility.is_some_and(|value| value != 0);
        let mut node = json!({
            "index": index, "pos": {"x":x,"y":y}, "next": next,
            "type": if hidden { UNKNOWN } else { self.kind },
        });
        if let Some(stage) = self.stage.filter(|_| !hidden) {
            node["stage"] = Value::String(stage);
        }
        if let Some(visibility) = self.visibility {
            node["visibility"] = json!(visibility);
        }
        if self.zone_end {
            node["zone_end"] = json!(true);
        }
        node
    }
}

struct Grid {
    seed: u64,
    zone: i64,
    variation: Vec<String>,
    columns: Vec<Vec<Node>>,
}

impl Grid {
    fn new(seed: u64, zone: i64, heights: Vec<usize>) -> Self {
        let columns = heights.into_iter().map(|height| {
            (0..height).map(|_| Node {
                kind: INCIDENT,
                stage: None,
                visibility: None,
                zone_end: false,
                next: Vec::new(),
            }).collect()
        }).collect();
        Self { seed, zone, columns, variation: Vec::new() }
    }

    fn set_type(&mut self, x: usize, y: usize, ty: i64) {
        self.columns[x][y].kind = ty;
    }

    fn set_stage(&mut self, x: usize, y: usize, stage: String) {
        self.columns[x][y].stage = Some(stage);
    }

    fn mask_sami(&mut self) {
        for (x, column) in self.columns.iter_mut().enumerate() {
            for node in column {
                node.visibility = Some(if x == 0 { 0 } else { hidden_kind_of(node.kind) });
            }
        }
    }

    fn truth(&self) -> Value {
        let mut nodes = Map::new();
        for (x, column) in self.columns.iter().enumerate() {
            for (y, cell) in column.iter().enumerate() {
                let mut node = json!({"type":cell.kind});
                if let Some(stage) = &cell.stage {
                    node["stage"] = json!(stage);
                }
                nodes.insert((x * 100 + y).to_string(), node);
            }
        }
        json!({"nodes":nodes})
    }

    fn set_zone_end(&mut self, x: usize, y: usize) {
        self.columns[x][y].zone_end = true;
    }

    fn add_edge(&mut self, x: usize, y: usize, tx: usize, ty: usize, key: bool) {
        self.columns[x][y].add_edge(tx, ty, key);
    }

    fn build_edges(&mut self, full: bool, vertical: Vertical, rules: &FloorConfig) {
        let full = full && rules.forward_edge_percent.is_none();
        let forward = rules.forward_edge_percent.map_or(0.5, percent);
        let zone = self.zone;
        for x in 0..self.columns.len().saturating_sub(1) {
            let nxt = self.columns[x + 1].len();
            let column = &mut self.columns[x];
            let mut covered = vec![false; nxt];
            for (y, node) in column.iter_mut().enumerate() {
                let mut targets: Vec<_> = (0..nxt).collect();
                if !full {
                    let mut rng = Rng::new(self.seed, &format!("map|edge|{zone}|{zone}|{x}|{y}"));
                    let take = if nxt >= 2 && rng.chance(forward) { 2 } else { 1 };
                    targets.sort_by_key(|&ty| (y.abs_diff(ty), ty));
                    targets.truncate(take);
                }
                for ty in targets {
                    node.add_edge(x + 1, ty, false);
                    covered[ty] = true;
                }
            }
            for (ty, reached) in covered.into_iter().enumerate() {
                if !reached {
                    let y = ty.min(column.len().saturating_sub(1));
                    column[y].add_edge(x + 1, ty, false);
                }
            }
        }

        let (start, chance) = match vertical {
            Vertical::None => return,
            Vertical::From(start) => (start, None),
            Vertical::ChanceFrom(start, p) => (start, Some(p)),
        };
        let chance = rules.vertical_edge_percent.map(percent).or(chance);
        for (x, column) in self.columns.iter_mut().enumerate().skip(start) {
            for y in 0..column.len().saturating_sub(1) {
                if chance.is_none_or(|p| Rng::new(self.seed, &format!("map|vert|{zone}|{x}|{y}")).chance(p)) {
                    column[y].add_edge(x, y + 1, true);
                    column[y + 1].add_edge(x, y, true);
                }
            }
        }
    }

    fn into_zone(self) -> Value {
        let id = format!("zone_{}", self.zone);
        self.into_zone_with_id(&id)
    }

    fn into_zone_with_id(self, zone_id: &str) -> Value {
        let mut nodes = Map::new();
        for (x, column) in self.columns.into_iter().enumerate() {
            for (y, cell) in column.into_iter().enumerate() {
                let index = (x * 100 + y).to_string();
                let node = cell.project(x, y, &index);
                nodes.insert(index, node);
            }
        }
        json!({"zones":{(self.zone.to_string()):{
            "id":zone_id, "index":self.zone, "nodes":nodes, "variation":self.variation
        }}})
    }
}

fn pick_stage(rng: &mut Rng, pool: &[String]) -> Option<String> {
    if pool.is_empty() {
        None
    } else {
        Some(pool[rng.below(pool.len())].clone())
    }
}

fn percent(value: u8) -> f64 {
    f64::from(value) / 100.0
}

fn pick_weighted(rng: &mut Rng, table: &[(i64, i64)], rules: &FloorConfig) -> i64 {
    let total: i64 = table
        .iter()
        .map(|&(ty, weight)| weight * rules.weight(ty))
        .sum();
    let mut roll = rng.next_f64() * total as f64;
    for &(ty, weight) in table {
        roll -= (weight * rules.weight(ty)) as f64;
        if roll < 0.0 {
            return ty;
        }
    }
    table.last().map(|(ty, _)| *ty).unwrap_or(INCIDENT)
}

fn pick_uniform(rng: &mut Rng, types: &[i64], rules: &FloorConfig) -> i64 {
    if types.iter().all(|&ty| rules.weight(ty) == 1) {
        types[rng.below(types.len())]
    } else {
        let weights: Vec<_> = types.iter().map(|&ty| (ty, 1)).collect();
        pick_weighted(rng, &weights, rules)
    }
}

fn column_weights(theme: &str, zone: i64) -> &'static [(i64, i64)] {
    match (theme, zone) {
        ("rogue_1", 1..=5) => castle::node_weights(zone),
        ("rogue_2", 1) => &[
            (BATTLE_NORMAL, 60),
            (BATTLE_ELITE, 15),
            (INCIDENT, 20),
            (WISH, 20),
            (BATTLE_SHOP, 10),
        ],
        ("rogue_3", 1) => &[
            (BATTLE_NORMAL, 60),
            (BATTLE_ELITE, 15),
            (INCIDENT, 20),
            (ENTERTAINMENT, 10),
        ],
        ("rogue_2", 2..) => &[
            (BATTLE_NORMAL, 60),
            (BATTLE_ELITE, 15),
            (INCIDENT, 20),
            (WISH, 20),
            (REST, 20),
            (SACRIFICE, 10),
            (EXPEDITION, 10),
            (BATTLE_SHOP, 10),
            (PORTAL, 10),
            (16_384, 10),
        ],
        ("rogue_3", 2..) => &[
            (BATTLE_NORMAL, 60),
            (BATTLE_ELITE, 15),
            (INCIDENT, 20),
            (WISH, 20),
            (REST, 20),
            (SACRIFICE, 10),
            (EXPEDITION, 10),
            (BATTLE_SHOP, 10),
            (PORTAL, 10),
            (STORY_HIDDEN, 10),
            (ENTERTAINMENT, 10),
            (UNKNOWN, 10),
        ],
        _ => &[],
    }
}

fn grid_rogue2(detail: &Record<'_>, seed: u64, rules: &FloorConfig) -> Grid {
    let mut rng = Rng::new(seed, "map|y_size|rogue_2|1|2");
    let x2 = if rng.chance(0.5) { 3 } else { 1 };
    let mut grid = Grid::new(seed, 1, vec![1, 2, x2, 2, 1]);
    if x2 == 3 {
        grid.variation = vec![
            String::from("rogue_2_variation_5"),
            String::from("rogue_2_variation_3"),
        ];
    }
    let normal = stage_pool(detail, "ro2_n_1_");
    let mut rng = Rng::new(seed, "map|normal_stage|rogue_2|1|0|0");
    grid.set_type(0, 0, BATTLE_NORMAL);
    if let Some(stage) = pick_stage(&mut rng, &normal) {
        grid.set_stage(0, 0, stage);
    }
    let mut shop_used = false;
    for x in 1..=3 {
        for y in 0..grid.columns[x].len() {
            let mut rng = Rng::new(seed, &format!("map|node_type|rogue_2|1|{x}|{y}"));
            let table = column_weights("rogue_2", 1);
            let table = if shop_used {
                &table[..table.len() - 1]
            } else {
                table
            };
            let ty = pick_weighted(&mut rng, table, rules);
            if ty == BATTLE_SHOP {
                shop_used = true;
            }
            grid.set_type(x, y, ty);
            if ty == BATTLE_SHOP {
                assign_shop_stage(&mut grid, detail, "rogue_2", 1, x, y);
            }
        }
    }
    grid.set_type(4, 0, BATTLE_SHOP);
    assign_shop_stage(&mut grid, detail, "rogue_2", 1, 4, 0);
    grid.set_zone_end(4, 0);
    grid.build_edges(false, Vertical::ChanceFrom(0, 0.3), rules);
    if !grid.variation.is_empty() {
        let mut rng = Rng::new(seed, "map|variation_edge|rogue_2|1");
        let ty = rng.below(grid.columns[1].len());
        grid.add_edge(0, 0, 1, ty, true);
        // 覆盖边密度时，幻觉的锁路不能吃掉入口最后一条免费出边。
        if rules.forward_edge_percent.is_some() && grid.columns[0][0].next.iter().all(|edge| edge.2) {
            grid.add_edge(0, 0, 1, 1 - ty, false);
        }
    }
    grid
}

fn sami_opening_heights(seed: u64) -> Vec<usize> {
    // 抓包 6 份样本只有 2/3/2、2/3/3、2/2/3 三种列高组合（节点数 9 或 10），
    // 从不存在 2/2 的中间列：h1 偏向 3，h1=2 时 h2 强制 3。
    let mut rng = Rng::new(seed, "map|y_size|rogue_3|1|1");
    let h1 = if rng.chance(0.66) { 3 } else { 2 };
    let mut rng = Rng::new(seed, "map|y_size|rogue_3|1|2");
    let h2 = if h1 == 2 {
        3
    } else if rng.chance(0.5) {
        3
    } else {
        2
    };
    vec![2, h1, h2, 2]
}

fn grid_rogue3(detail: &Record<'_>, seed: u64, rules: &FloorConfig) -> Grid {
    let mut grid = Grid::new(seed, 1, sami_opening_heights(seed));
    let normal = stage_pool(detail, "ro3_n_1_");
    let n = normal.len();
    if n > 0 {
        let i1 = Rng::new(seed, "map|normal_stage|rogue_3|1|0|0").below(n);
        let i2_raw = Rng::new(seed, "map|normal_stage|rogue_3|1|0|1").below(n);
        let i2 = if i2_raw == i1 { (i1 + 1) % n } else { i2_raw };
        grid.set_stage(0, 0, normal[i1].clone());
        grid.set_stage(0, 1, normal[i2].clone());
    }
    grid.set_type(0, 0, BATTLE_NORMAL);
    grid.set_type(0, 1, BATTLE_NORMAL);
    for x in 1..=2 {
        for y in 0..grid.columns[x].len() {
            let mut rng = Rng::new(seed, &format!("map|node_type|rogue_3|1|{x}|{y}"));
            let ty = pick_weighted(&mut rng, column_weights("rogue_3", 1), rules);
            grid.set_type(x, y, ty);
        }
    }
    grid.set_type(3, 0, BATTLE_SHOP);
    grid.set_type(3, 1, BATTLE_SHOP);
    for y in 0..2 {
        assign_shop_stage(&mut grid, detail, "rogue_3", 1, 3, y);
    }
    grid.build_edges(false, Vertical::From(1), rules);
    for x in 1..=2 {
        for y in 0..grid.columns[x].len() {
            list_assign_battle_stage(&mut grid, detail, "rogue_3", 1, seed, x, y);
        }
    }
    grid.mask_sami();
    grid.set_zone_end(3, 0);
    grid.set_zone_end(3, 1);
    grid
}

fn list_assign_battle_stage(
    grid: &mut Grid,
    detail: &Record<'_>,
    theme: &str,
    zone: i64,
    seed: u64,
    x: usize,
    y: usize,
) {
    let ty = grid.columns[x][y].kind;
    assign_battle_stage(grid, detail, theme, zone, seed, x, y, ty);
}

fn hidden_kind_of(ty: i64) -> i64 {
    if ty & 0b111 != 0 { 2 } else { 1 }
}

fn grid_rogue4(detail: &Record<'_>, seed: u64, rules: &FloorConfig) -> Grid {
    let mut rng = Rng::new(seed, "map|rogue4|first-floor");
    let heights = vec![2, 2 + rng.below(2), 2 + rng.below(2), 1];
    let mut grid = Grid::new(seed, 1, heights.clone());
    let normal = stage_pool(detail, "ro4_n_1_");
    let elite = stage_pool(detail, "ro4_e_1_");
    for (x, height) in heights.into_iter().take(3).enumerate() {
        for y in 0..height {
            let kind = if x == 0 { BATTLE_NORMAL } else {
                pick_uniform(&mut rng, &[BATTLE_NORMAL, BATTLE_ELITE, INCIDENT], rules)
            };
            grid.set_type(x, y, kind);
            let pool = match kind {
                BATTLE_NORMAL => &normal,
                BATTLE_ELITE => &elite,
                _ => continue,
            };
            if let Some(stage) = pick_stage(&mut rng, pool) {
                grid.set_stage(x, y, stage);
            }
        }
    }
    grid.set_type(3, 0, BATTLE_SHOP);
    assign_shop_stage(&mut grid, detail, "rogue_4", 1, 3, 0);
    grid.set_zone_end(3, 0);
    grid.build_edges(false, Vertical::ChanceFrom(1, 0.5), rules);
    grid
}

fn theme_number(theme: &str) -> &str {
    theme.strip_prefix("rogue_").unwrap_or(theme)
}

fn zone_heights(
    seed: u64,
    theme: &str,
    zone: i64,
    columns: usize,
    max_branch: usize,
    rules: &FloorConfig,
) -> Vec<usize> {
    if let Some(heights) = &rules.column_heights {
        return heights.clone();
    }
    (0..columns)
        .map(|x| {
            let mut rng = Rng::new(seed, &format!("map|y_size|{theme}|{zone}|{x}"));
            rng.below(max_branch) + 1
        })
        .collect()
}

fn first_stage(detail: &Record<'_>, prefix: &str) -> Option<String> {
    stage_pool(detail, prefix).into_iter().next()
}

fn assign_battle_stage(
    grid: &mut Grid,
    detail: &Record<'_>,
    theme: &str,
    zone: i64,
    seed: u64,
    x: usize,
    y: usize,
    ty: i64,
) {
    if ty != BATTLE_NORMAL && ty != BATTLE_ELITE {
        return;
    }
    let n = theme_number(theme);
    let (pool, salt) = if ty == BATTLE_NORMAL {
        (
            stage_pool(detail, &format!("ro{n}_n_{zone}_")),
            "normal_stage",
        )
    } else {
        (
            stage_pool(detail, &format!("ro{n}_e_{zone}_")),
            "elite_stage",
        )
    };
    let mut rng = Rng::new(seed, &format!("map|{salt}|{theme}|{zone}|{x}|{y}"));
    if let Some(stage) = pick_stage(&mut rng, &pool) {
        grid.set_stage(x, y, stage);
    }
}

/// PRTS 国服四主题「诡意行商」（2026-12 核对）均从第四层切换关卡。
/// 内容包 Stages 提供关卡和名称，没有商店到关卡的对应表。
pub(super) fn shop_stages(theme: &str) -> Option<[&'static str; 2]> {
    Some(match theme {
        "rogue_2" => ["ro2_ev_4", "ro2_ev_5"],
        "rogue_3" => ["ro3_ev_6", "ro3_ev_7"],
        "rogue_4" => ["ro4_ev_1", "ro4_ev_2"],
        "rogue_5" => ["ro5_ev_1", "ro5_ev_2"],
        "rogue_6" => ["ro6_t_6", "ro6_t_7"],
        _ => return None,
    })
}

pub(super) fn shop_stage(detail: &Record<'_>, theme: &str, floor: i64) -> Option<String> {
    let stage = shop_stages(theme)?[usize::from(floor >= 4)];
    detail.list("Stages")?.find_by_str("Key", stage)?;
    Some(stage.to_owned())
}

fn assign_shop_stage(
    grid: &mut Grid,
    detail: &Record<'_>,
    theme: &str,
    zone: i64,
    x: usize,
    y: usize,
) {
    if let Some(stage) = shop_stage(detail, theme, zone) {
        grid.set_stage(x, y, stage);
    }
}

fn fill_mid_columns(
    grid: &mut Grid,
    detail: &Record<'_>,
    theme: &str,
    zone: i64,
    seed: u64,
    rules: &FloorConfig,
) {
    let weights = column_weights(theme, zone);
    let columns = grid.columns.len().saturating_sub(1);
    for x in 0..columns {
        for y in 0..grid.columns[x].len() {
            let mut rng = Rng::new(seed, &format!("map|node_type|{theme}|{zone}|{x}|{y}"));
            let ty = pick_weighted(&mut rng, weights, rules);
            grid.set_type(x, y, ty);
            if ty == BATTLE_SHOP {
                assign_shop_stage(grid, detail, theme, zone, x, y);
            }
            assign_battle_stage(grid, detail, theme, zone, seed, x, y, ty);
        }
    }
}

fn fill_tail(grid: &mut Grid, detail: &Record<'_>, theme: &str, zone: i64, tail: &[i64]) {
    let last = grid.columns.len() - 1;
    let n = theme_number(theme);
    let boss = first_stage(detail, &format!("ro{n}_b_{zone}"));
    for (y, &ty) in tail.iter().enumerate() {
        grid.set_type(last, y, ty);
        if ty == BATTLE_SHOP {
            assign_shop_stage(grid, detail, theme, zone, last, y);
        }
        grid.set_zone_end(last, y);
        if ty == BATTLE_BOSS {
            if let Some(stage) = &boss {
                grid.set_stage(last, y, stage.clone());
            }
        }
    }
}

/// 层尾依据抓包。第六层缺少样本，暂按第七层处理。
fn grid_rogue2_zone(detail: &Record<'_>, zone: i64, seed: u64, rules: &FloorConfig, bonus_columns: usize) -> Grid {
    if zone == 6 {
        let mut grid = Grid::new(seed, 6, vec![1, 1, 1, 1]);
        for (x, node) in [BATTLE_SHOP, REST, BATTLE_NORMAL, BATTLE_BOSS].into_iter().enumerate() {
            grid.set_type(x, 0, node);
        }
        assign_shop_stage(&mut grid, detail, "rogue_2", zone, 0, 0);
        assign_battle_stage(&mut grid, detail, "rogue_2", zone, seed, 2, 0, BATTLE_NORMAL);
        fill_tail(&mut grid, detail, "rogue_2", zone, &[BATTLE_BOSS]);
        grid.build_edges(false, Vertical::None, rules);
        return grid;
    }
    let (columns, max_branch, tail) = match zone {
        2 => (5usize, 3usize, vec![WISH, WISH]),
        3 => (6, 4, vec![BATTLE_BOSS]),
        4 => (6, 4, vec![WISH, WISH]),
        5 => (7, 4, vec![BATTLE_BOSS]),
        _ => (4, 2, vec![BATTLE_BOSS]),
    };
    let mut heights = zone_heights(seed, "rogue_2", zone, columns - 1, max_branch, rules);
    heights.extend((0..bonus_columns).map(|position| 1 + Rng::new(seed, &format!("map|echo|{zone}|{position}")).below(max_branch)));
    heights.push(tail.len());
    let mut grid = Grid::new(seed, zone, heights);
    fill_mid_columns(&mut grid, detail, "rogue_2", zone, seed, rules);
    fill_tail(&mut grid, detail, "rogue_2", zone, &tail);
    grid.build_edges(false, Vertical::ChanceFrom(1, 0.3), rules);
    grid
}

/// 官服抓包中第二层末有两处得偿所愿，第四层末另有一处诡意行商。
fn grid_rogue3_zone(detail: &Record<'_>, zone: i64, seed: u64, rules: &FloorConfig) -> Grid {
    let (columns, max_branch, tail) = match zone {
        2 => (4usize, 3usize, vec![WISH, WISH]),
        3 => (5, 4, vec![BATTLE_BOSS]),
        4 => (5, 4, vec![WISH, WISH, BATTLE_SHOP]),
        5 => (6, 4, vec![BATTLE_BOSS]),
        6 => (4, 2, vec![BATTLE_BOSS]),
        _ => (5, 1, vec![BATTLE_BOSS]),
    };
    let mut heights = if zone == 6 {
        vec![1, 2, 2]
    } else {
        zone_heights(seed, "rogue_3", zone, columns - 1, max_branch, rules)
    };
    heights.push(tail.len());
    let mut grid = Grid::new(seed, zone, heights);
    fill_mid_columns(&mut grid, detail, "rogue_3", zone, seed, rules);
    if zone >= 6 {
        grid.set_type(0, 0, BATTLE_SHOP);
        assign_shop_stage(&mut grid, detail, "rogue_3", zone, 0, 0);
        if zone == 6 {
            grid.set_type(1, 0, REST);
            grid.set_type(1, 1, INCIDENT);
            grid.set_type(2, 1, BATTLE_ELITE);
            list_assign_battle_stage(&mut grid, detail, "rogue_3", 6, seed, 2, 1);
        }
        grid.set_type(2, 0, BATTLE_NORMAL);
        list_assign_battle_stage(&mut grid, detail, "rogue_3", 6, seed, 2, 0);
    }
    fill_tail(&mut grid, detail, "rogue_3", zone, &tail);
    grid.build_edges(false, Vertical::From(1), rules);
    grid.mask_sami();
    grid
}

const ANY4: [i64; 10] = [
    BATTLE_NORMAL,
    BATTLE_ELITE,
    INCIDENT,
    REST,
    WISH,
    SACRIFICE,
    EXPEDITION,
    DUEL,
    ENTERTAINMENT,
    PORTAL,
];

#[derive(Clone, Copy)]
enum R4Column {
    Fixed(&'static [i64]),
    Draw,
}

impl R4Column {
    fn rows(self) -> usize {
        match self {
            Self::Fixed(types) => types.len(),
            Self::Draw => 2,
        }
    }
}

fn rogue4_layout(zone: i64) -> &'static [R4Column] {
    use R4Column::{Draw, Fixed};
    const START: R4Column = Fixed(&[BATTLE_NORMAL, INCIDENT, BATTLE_NORMAL]);
    const MIX: R4Column = Fixed(&[ALCHEMY]);
    const BOSS: R4Column = Fixed(&[BATTLE_BOSS]);
    match zone {
        2 => &[Fixed(&[STORY]), Draw, Draw, Draw, MIX],
        3 => &[START, Draw, Draw, Draw, MIX, BOSS],
        4 => &[START, Draw, Draw, Draw, Fixed(&[WISH]), MIX],
        5 => &[START, Draw, Draw, Draw, Draw, MIX, Fixed(&[STORY]), BOSS],
        6 | 7 => &[
            Fixed(&[BATTLE_SHOP]),
            Fixed(&[INCIDENT, REST]),
            Fixed(&[BATTLE_NORMAL, BATTLE_ELITE]),
            Fixed(&[ALCHEMY, ALCHEMY]),
            BOSS,
        ],
        _ => &[BOSS],
    }
}

fn rogue4_allowed(zone: i64, ty: i64) -> bool {
    ANY4.contains(&ty) && !matches!((zone, ty), (2, DUEL | PORTAL) | (6 | 7, PORTAL))
}

fn grid_rogue4_zone_inner(
    detail: &Record<'_>, zone: i64, seed: u64, rules: &FloorConfig, travel: bool,
) -> Grid {
    let columns = rogue4_layout(zone);
    let heights = columns.iter().map(|column| column.rows()).collect();
    let mut grid = Grid::new(seed, zone, heights);
    let mut normal = stage_pool(detail, &format!("ro4_n_{zone}_")).into_iter().cycle();
    let mut elite = stage_pool(detail, &format!("ro4_e_{zone}_")).into_iter().cycle();
    let mut duel = stage_pool(detail, "ro4_duel_");
    duel.retain(|id| id != "ro4_duel_b");
    let boss = match zone {
        2..=4 => {
            let mut rng = Rng::new(seed, "map|rogue4|mid-boss");
            ["ro4_b_1", "ro4_b_2", "ro4_b_3"][rng.below(3)]
        }
        5 => "ro4_b_4",
        6 => "ro4_b_6",
        7 => "ro4_b_7",
        _ => "ro4_b_8",
    };
    let mut required = match zone {
        3 => Some(SACRIFICE),
        5 => Some(DUEL),
        _ => None,
    };
    // 四层前四列恰有两列战斗，入口固定，另选一列。
    let battle_column = (zone == 4 && !travel).then(|| {
        Rng::new(seed, "map|rogue4|fourth-floor-battle-column").below(3) + 1
    });
    for (x, column) in columns.iter().enumerate() {
        let pool: Vec<_> = ANY4.iter().copied()
            .filter(|&ty| rogue4_allowed(zone, ty) && !(travel && ty == PORTAL))
            .filter(|&ty| battle_column.is_none_or(|battle| {
                matches!(ty, BATTLE_NORMAL | BATTLE_ELITE) == (x == battle)
            }))
            .collect();
        for y in 0..column.rows() {
            let ty = match column {
                R4Column::Fixed(kinds) => kinds[y],
                R4Column::Draw => {
                    let mut rng = Rng::new(seed, &format!("map|node_type|rogue_4|{zone}|{x}|{y}"));
                    let draw = pick_uniform(&mut rng, &pool, rules);
                    required.take().unwrap_or(draw)
                }
            };
            grid.set_type(x, y, ty);
            let stage = match ty {
                BATTLE_SHOP => shop_stage(detail, "rogue_4", zone),
                BATTLE_NORMAL => normal.next(),
                BATTLE_ELITE => elite.next(),
                DUEL => {
                    let mut rng = Rng::new(seed, &format!("map|duel_stage|rogue_4|{zone}|{x}|{y}"));
                    pick_stage(&mut rng, &duel)
                }
                BATTLE_BOSS => Some(boss.to_owned()),
                _ => None,
            };
            if let Some(stage) = stage {
                grid.set_stage(x, y, stage);
            }
            if x + 1 == columns.len() {
                grid.set_zone_end(x, y);
            }
        }
    }
    let vertical = if travel { Vertical::None } else { Vertical::ChanceFrom(1, 0.5) };
    grid.build_edges(false, vertical, rules);
    let limit = match zone {
        2 => 3,
        3..=5 => 4,
        6 | 7 => 2,
        _ => 1,
    };
    for node in grid.columns.iter_mut().flatten() {
        node.next.truncate(limit);
    }
    grid
}
