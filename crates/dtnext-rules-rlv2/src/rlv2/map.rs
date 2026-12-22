//! 关卡池依赖 Stages 的内容包顺序。官服抓包中跨列边的纵向距离可大于一格。
//! 后期主题 rogue_4 到 rogue_6 的布局和权重缺少足量官服样本。

use crate::rlv2::content::RogueTables;
use dtnext_rules_core::prelude::*;
use super::content::stage_pool;
use super::event_kind::*;
use super::pools::{PoolKind, RunPoolConfig};

mod listed;
mod graph;
pub(super) use graph::{NodeCoord, ZoneGraph};
mod bosses;
pub(super) use bosses::linked_ending;
mod rogue_1;
mod config;
mod rogue_5;
mod rogue_3_investigation;
pub(super) use rogue_3_investigation::generate_investigation;
pub(super) use rogue_5::battle_pool as rogue_5_battle_pool;
pub mod rogue_6;
pub(crate) use rogue_1::{generate_rogue_1_zone, mask_rogue_1_zone, refresh_rogue_1_fog};
use config::FloorConfig;
pub use config::{MapConfig, RunMapConfig};

/// Validate the explicit custom templates before a server accepts runs. No state
/// is opened or mutated, and validation never opts an original-package run in.
pub(crate) fn validate_catalog() -> RuleResult {
    listed::validate()?;
    rogue_3_investigation::validate_catalog()?;
    rogue_6::validate_catalog()
}

fn missing_layout(theme: &str, floor: i64, kind: &str) -> RuleError {
    RuleError::bad_request(format!("所选原包无法核对 {theme} 第 {floor} 层{kind}的完整节点、连边与抽取规则，不能生成新地图"))
}

pub(super) fn custom_floor_config(
    state: &mut PlayerState, pkg: &Package, theme: &str, floor: i64, kind: &str,
) -> RuleResult<RunMapConfig> {
    if !pkg.allows_custom_rlv2_layouts() {
        return Err(missing_layout(theme, floor, kind));
    }
    listed::validate()?;
    if pkg.rogue_detail(theme).and_then(|detail| detail.dict_record("Zones", &format!("zone_{floor}"))).is_none() {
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

pub(crate) use rogue_5::Rogue5FloorOptions;
use rogue_6::rogue_6_types;
pub use rogue_6::{
    Rogue6Floor, Rogue6FloorOptions, Rogue6Route, generate_rogue_6_floor, rogue_6_portal_templates,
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

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum MapTopology {
    DirectedColumns,
    WalkableGrid,
}

impl MapTopology {
    pub(super) fn zone_index(self, floor: i64) -> Option<i64> {
        match self {
            Self::DirectedColumns => Some(floor),
            // Wire region key, not the native zone ID (route VI can use zone_7).
            Self::WalkableGrid => floor.checked_add(999),
        }
    }
}

type DrawOpening = fn(&Record<'_>, u64, &FloorConfig) -> Grid;
type DrawFloor = fn(&Record<'_>, i64, u64, &FloorConfig) -> RuleResult<Grid>;
type NextMainFloor = fn(&Value, i64, bool) -> Option<i64>;

enum LayoutDriver {
    Columns { open: DrawOpening, rest: DrawFloor, truth: bool },
    Castle,
    Garden,
    Grid,
}

struct MapDriver {
    topology: MapTopology,
    max_floor: i64,
    has_move_load: bool,
    layout: LayoutDriver,
    next: NextMainFloor,
}

static DRIVERS: [MapDriver; 6] = [
    MapDriver { topology: MapTopology::DirectedColumns, max_floor: 6, has_move_load: false,
        layout: LayoutDriver::Castle, next: next_castle },
    MapDriver { topology: MapTopology::DirectedColumns, max_floor: 7, has_move_load: false,
        layout: LayoutDriver::Columns { open: grid_rogue_2, rest: draw_rogue_2, truth: false }, next: next_linear },
    MapDriver { topology: MapTopology::DirectedColumns, max_floor: 7, has_move_load: false,
        layout: LayoutDriver::Columns { open: grid_rogue_3, rest: draw_rogue_3, truth: true }, next: next_sami },
    MapDriver { topology: MapTopology::DirectedColumns, max_floor: 8, has_move_load: true,
        layout: LayoutDriver::Columns { open: grid_rogue_4, rest: draw_rogue_4, truth: false }, next: next_sarkaz },
    MapDriver { topology: MapTopology::DirectedColumns, max_floor: 8, has_move_load: false,
        layout: LayoutDriver::Garden, next: next_garden },
    MapDriver { topology: MapTopology::WalkableGrid, max_floor: 6, has_move_load: false,
        layout: LayoutDriver::Grid, next: next_grid },
];

fn map_driver(theme: &str) -> Option<&'static MapDriver> {
    Some(&DRIVERS[super::runtime::profile::Topic::parse(theme)? as usize])
}

pub(super) fn topology(theme: &str) -> Option<MapTopology> {
    Some(map_driver(theme)?.topology)
}

pub(super) fn has_move_load(theme: &str) -> bool {
    map_driver(theme).is_some_and(|driver| driver.has_move_load)
}

fn max_zone(theme: &str) -> Option<i64> {
    Some(map_driver(theme)?.max_floor)
}

pub(super) fn next_main_floor(theme: &str, current: &Value, zone: i64, recalled: bool, replacing: bool) -> Option<i64> {
    if replacing { return Some(zone); }
    (map_driver(theme)?.next)(current, zone, recalled)
}

fn next_linear(_: &Value, zone: i64, _: bool) -> Option<i64> {
    zone.checked_add(1)
}
fn next_castle(current: &Value, zone: i64, _: bool) -> Option<i64> {
    (!(zone >= 6 || zone == 5 && !super::rogue_1_endings::continues(current))).then(|| zone + 1)
}
fn next_sami(current: &Value, zone: i64, _: bool) -> Option<i64> {
    super::rogue_3_story::next_floor(current, zone)
}
fn next_sarkaz(current: &Value, zone: i64, _: bool) -> Option<i64> {
    Some(super::rogue_4_story::next_floor(current, zone))
}
fn next_garden(current: &Value, zone: i64, _: bool) -> Option<i64> {
    Some(super::rogue_5_mechanics::next_floor(current, zone))
}
fn next_grid(current: &Value, zone: i64, recalled: bool) -> Option<i64> {
    if (1000..1006).contains(&zone) {
        Some(zone - 998 - i64::from(recalled))
    } else {
        next_linear(current, zone, false)
    }
}

fn draw_rogue_2(detail: &Record<'_>, zone: i64, seed: u64, floor: &FloorConfig) -> RuleResult<Grid> {
    Ok(grid_rogue_2_zone(detail, zone, seed, floor, 0))
}
fn draw_rogue_3(detail: &Record<'_>, zone: i64, seed: u64, floor: &FloorConfig) -> RuleResult<Grid> {
    Ok(grid_rogue_3_zone(detail, zone, seed, floor))
}
fn draw_rogue_4(detail: &Record<'_>, zone: i64, seed: u64, floor: &FloorConfig) -> RuleResult<Grid> {
    grid_rogue_4_zone_inner(detail, zone, seed, floor, false)
        .or_bad_request("当前原包无法匹配萨卡兹楼层首领")
}

/// 生成公开地图与可选的迷雾真相，真相只能写入 dnExt。
pub(crate) fn generate_zone(
    pkg: &Package,
    theme: &str,
    zone: i64,
    seed: u64,
    config: Option<&RunMapConfig>,
    rogue_5_options: Rogue5FloorOptions,
) -> RuleResult<(Value, Option<Value>)> {
    if zone < 1 {
        return Err(RuleError::bad_request(format!("非法层号：{zone}")));
    }
    let Some(detail) = pkg.rogue_detail(theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let driver = map_driver(theme)
        .ok_or_else(|| RuleError::bad_request(format!("未知集成战略主题：{theme}")))?;
    let max_zone = driver.max_floor;
    if zone > max_zone {
        return Err(RuleError::bad_request(format!(
            "主题 {theme} 只有 {max_zone} 层，请求第 {zone} 层"
        )));
    }
    let default = FloorConfig::default();
    let rules = config.and_then(|config| config.floor(zone)).unwrap_or(&default);
    let seed = if zone == 1 { seed } else { fnv1a(seed, &format!("map|zone|{theme}|{zone}")) };
    match driver.layout {
        LayoutDriver::Columns { open, rest, truth } => {
            let grid = if zone == 1 { open(&detail, seed, rules) } else { rest(&detail, zone, seed, rules)? };
            let truth = truth.then(|| grid.truth());
            Ok((grid.into_zone(), truth))
        }
        LayoutDriver::Garden => Ok((rogue_5::generate(&detail, zone, seed, rules, rogue_5_options)?, None)),
        LayoutDriver::Castle | LayoutDriver::Grid => {
            Err(RuleError::bad_request(format!("当前主题 {theme} 需要带对局状态的地图驱动")))
        }
    }
}

pub(crate) fn generate_rogue_2_run_zone(detail: &Record<'_>, zone: i64, seed: u64, config: Option<&RunMapConfig>, variations: Vec<String>) -> Value {
    let default = FloorConfig::default();
    let rules = config.and_then(|config| config.floor(zone)).unwrap_or(&default);
    let seed = fnv1a(seed, &format!("map|zone|rogue_2|{zone}"));
    let bonus_columns = if variations.iter().any(|id| id == "rogue_2_variation_1") { 2 } else { 0 };
    let mut grid = grid_rogue_2_zone(detail, zone, seed, rules, bonus_columns);
    grid.variation = variations;
    grid.into_zone()
}

pub(crate) fn generate_rogue_2_hidden_zone(detail: &Record<'_>, seed: u64) -> Option<Value> {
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

pub(crate) fn generate_rogue_3_portal_zone(
    detail: &Record<'_>,
    zone_id: &str,
    zone_index: i64,
    seed: u64,
    pool_config: Option<&RunPoolConfig>,
) -> Option<(Value, Value)> {
    detail.dict_record("Zones", zone_id)?;
    let mut parts = zone_id.strip_prefix("zone_s_")?.split('_');
    let floor = parts.next()?.parse::<i64>().ok().filter(|floor| (2..=6).contains(floor))?;
    let layout = parts.next()?;
    let heights = listed::try_rules()?.rogue_3_portal_heights.get(layout)?.clone();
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
            grid.mask_rogue_3();
            grid.build_edges(false, Vertical::None, &FloorConfig::default());
        }
    }
    Some(project_rogue_3_portal(grid, zone_id))
}

fn project_rogue_3_portal(mut grid: Grid, zone_id: &str) -> (Value, Value) {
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
pub(crate) fn generate_rogue_4_hidden_zone(
    detail: &Record<'_>,
    zone_id: &str,
    zone_index: i64,
    source_floor: i64,
    seed: u64,
    layout_index: usize,
) -> Option<Value> {
    detail.dict_record("Zones", zone_id)?;
    if zone_id == "zone_portal_travel_1" {
        let mut grid = grid_rogue_4_zone_inner(detail, 4, seed, &FloorConfig::default(), true)?;
        grid.zone = zone_index;
        return Some(grid.into_zone_with_id(zone_id));
    }
    let layout = listed::try_rules()?.rogue_4_hidden.get(layout_index)?;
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
    let Some(zone_key) = topology(theme).and_then(|driver| driver.zone_index(zone)).map(|zone|zone.to_string()) else {
        return;
    };
    let Some(nodes) = generated
        .get_mut("zones")
        .and_then(|zones| zones.get_mut(&zone_key))
        .and_then(|zone| zone.get_mut("nodes"))
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    let truth_nodes = truth
        .and_then(|value| value.get_mut("nodes"))
        .and_then(Value::as_object_mut);
    replace_stage_candidates(nodes, truth_nodes, config, seed, |_, truth_type| {
        let (kind, prefix_kind) = if truth_type & BATTLE_BOSS != 0 {
            (PoolKind::StageBoss, "b")
        } else if truth_type & BATTLE_ELITE != 0 {
            (PoolKind::StageElite, "e")
        } else if truth_type & BATTLE_NORMAL != 0 {
            (PoolKind::StageNormal, "n")
        } else {
            return None;
        };
        // Story bosses are bound by route, not a random battle pool.
        if kind == PoolKind::StageBoss
            && (matches!(theme, "rogue_5" | "rogue_6") || theme == "rogue_1" && zone >= 5) {
            return None;
        }
        if !config.has_pool(kind) { return None; }
        let pool = if theme == "rogue_1" && kind == PoolKind::StageBoss {
            rogue_1::midgame_boss_pool(detail)
        } else if theme == "rogue_5" && matches!(zone, 6 | 7) {
            rogue_5::battle_pool(detail, zone, prefix_kind)
        } else {
            stage_pool(detail, &format!("ro{}_{prefix_kind}_{zone}_", theme_number(theme)))
        };
        Some((kind,std::borrow::Cow::Owned(pool)))
    });
}

/// Both generators consume the same slot/seed override. A hidden stage is
/// never written to the public column map merely because its pool changed.
fn replace_stage_candidates<'a>(
    nodes: &mut Map<String,Value>,
    mut truth_nodes: Option<&mut Map<String,Value>>,
    config: &RunPoolConfig,
    seed: u64,
    mut candidates: impl FnMut(&str,i64) -> Option<(PoolKind,std::borrow::Cow<'a,[String]>)>,
) {
    for (index, node) in nodes {
        let public_kind = node.field_i64("type").unwrap_or(0);
        let truth_kind = truth_nodes.as_ref().and_then(|nodes| nodes.get(index))
            .and_then(|value| value.field_i64("type")).unwrap_or(public_kind);
        let Some((kind,candidates))=candidates(index,truth_kind).filter(|(kind,_)|config.has_pool(*kind)) else {continue;};
        let stage = weighted_stage(&candidates,config,kind,seed,index);
        let expose = public_kind & (BATTLE_NORMAL | BATTLE_ELITE | BATTLE_BOSS) != 0;
        if let Some(map) = node.as_object_mut() {
            if let Some(stage) = stage.as_ref().filter(|_| expose) {
                map.insert("stage".into(),json!(stage));
            } else {
                map.remove("stage");
            }
        }
        if let Some(map) = truth_nodes.as_deref_mut().and_then(|truth| truth.get_mut(index)).and_then(Value::as_object_mut) {
            if let Some(stage) = stage {
                map.insert("stage".into(),json!(stage));
            } else {
                map.remove("stage");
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
        let next = self.next.into_iter().map(|(x, y, key)|
            NodeCoord::new(x as i64,y as i64).edge(key)).collect::<Vec<_>>();
        let hidden = self.visibility.is_some_and(|value| value != 0);
        let mut node = json!({
            "index": index, "pos": NodeCoord::new(x as i64,y as i64).position(), "next": next,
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

    fn mask_rogue_3(&mut self) {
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
        let forward = percent(rules.forward_edge_percent.unwrap_or(listed::rules().edge_percent.default_forward));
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
    listed::try_rules().and_then(|data| data.base_weights.get(theme))
        .map_or(&[], |group| group[usize::from(zone != 1)].as_slice())
}

fn grid_rogue_2(detail: &Record<'_>, seed: u64, rules: &FloorConfig) -> Grid {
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
            let ty = if shop_used {
                let without_shop: Vec<_> = table.iter().copied().filter(|&(kind, _)| kind != BATTLE_SHOP).collect();
                pick_weighted(&mut rng, &without_shop, rules)
            } else {
                pick_weighted(&mut rng, table, rules)
            };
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
    grid.build_edges(false, Vertical::ChanceFrom(0, percent(listed::rules().edge_percent.rogue_2_vertical)), rules);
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

fn rogue_3_opening_heights(seed: u64) -> Vec<usize> {
    // 抓包 6 份样本只有 2/3/2、2/3/3、2/2/3 三种列高组合（节点数 9 或 10），
    // 从不存在 2/2 的中间列：h1 偏向 3，h1=2 时 h2 强制 3。
    let mut rng = Rng::new(seed, "map|y_size|rogue_3|1|1");
    let h1 = if rng.chance(percent(listed::rules().rogue_3_opening.first_tall_percent)) { 3 } else { 2 };
    let mut rng = Rng::new(seed, "map|y_size|rogue_3|1|2");
    let h2 = if h1 == 2 {
        3
    } else if rng.chance(percent(listed::rules().rogue_3_opening.second_tall_percent)) {
        3
    } else {
        2
    };
    vec![2, h1, h2, 2]
}

fn grid_rogue_3(detail: &Record<'_>, seed: u64, rules: &FloorConfig) -> Grid {
    let mut grid = Grid::new(seed, 1, rogue_3_opening_heights(seed));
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
    grid.mask_rogue_3();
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

fn grid_rogue_4(detail: &Record<'_>, seed: u64, rules: &FloorConfig) -> Grid {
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
    grid.build_edges(false, Vertical::ChanceFrom(1, percent(listed::rules().edge_percent.rogue_4_vertical)), rules);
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
    let rows = listed::try_rules()?.shop_battles.stages.get(theme)?;
    Some([&rows[0], &rows[1]])
}

pub(super) fn shop_stage(detail: &Record<'_>, theme: &str, floor: i64) -> Option<String> {
    let stage = shop_stages(theme)?[usize::from(floor >= listed::try_rules()?.shop_battles.late_from_floor)];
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

struct ColumnDraw<'a> {
    theme: &'static str,
    detail: &'a Record<'a>,
    zone: i64,
    seed: u64,
    rules: &'a FloorConfig,
}

impl ColumnDraw<'_> {
    /// Shared draw → overrides → tail → edges pipeline. Hooks run after the
    /// original draws, so changing later cells does not change RNG consumption.
    fn build(self, mut heights: Vec<usize>, tail: &[i64], vertical: Vertical, adjust: impl FnOnce(&mut Grid)) -> Grid {
        heights.push(tail.len());
        let mut grid = Grid::new(self.seed,self.zone,heights);
        fill_mid_columns(&mut grid,self.detail,self.theme,self.zone,self.seed,self.rules);
        adjust(&mut grid);
        fill_tail(&mut grid,self.detail,self.theme,self.zone,tail);
        grid.build_edges(false,vertical,self.rules);
        grid
    }
}

/// 层尾依据抓包。第六层缺少样本，暂按第七层处理。
fn grid_rogue_2_zone(detail: &Record<'_>, zone: i64, seed: u64, rules: &FloorConfig, bonus_columns: usize) -> Grid {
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
    let (columns, max_branch, tail) = listed::rules().draw_floor("rogue_2", zone);
    let (columns, max_branch) = (*columns, *max_branch);
    let mut heights = zone_heights(seed, "rogue_2", zone, columns - 1, max_branch, rules);
    heights.extend((0..bonus_columns).map(|position| 1 + Rng::new(seed, &format!("map|echo|{zone}|{position}")).below(max_branch)));
    ColumnDraw {theme:"rogue_2",detail,zone,seed,rules}.build(
        heights, tail, Vertical::ChanceFrom(1, percent(listed::rules().edge_percent.rogue_2_vertical)),
        |_| {},
    )
}

/// 官服抓包中第二层末有两处得偿所愿，第四层末另有一处诡意行商。
fn grid_rogue_3_zone(detail: &Record<'_>, zone: i64, seed: u64, rules: &FloorConfig) -> Grid {
    let (columns, max_branch, tail) = listed::rules().draw_floor("rogue_3", zone);
    let (columns, max_branch) = (*columns, *max_branch);
    let heights = if zone == 6 {
        vec![1, 2, 2]
    } else {
        zone_heights(seed, "rogue_3", zone, columns - 1, max_branch, rules)
    };
    let mut grid = ColumnDraw {theme:"rogue_3",detail,zone,seed,rules}.build(heights, tail, Vertical::From(1), |grid| {
        if zone >= 6 {
            grid.set_type(0, 0, BATTLE_SHOP);
            assign_shop_stage(grid, detail, "rogue_3", zone, 0, 0);
            if zone == 6 {
                grid.set_type(1, 0, REST);
                grid.set_type(1, 1, INCIDENT);
                grid.set_type(2, 1, BATTLE_ELITE);
                list_assign_battle_stage(grid, detail, "rogue_3", 6, seed, 2, 1);
            }
            grid.set_type(2, 0, BATTLE_NORMAL);
            list_assign_battle_stage(grid, detail, "rogue_3", 6, seed, 2, 0);
        }
    });
    grid.mask_rogue_3();
    grid
}

type R4Column = Option<Vec<i64>>;

fn rogue_4_layout(zone: i64) -> &'static [R4Column] {
    let d = listed::rules();
    let key = zone.to_string();
    let key = d.rogue_4_layout_alias.get(&key).unwrap_or(&key);
    d.rogue_4_layouts.get(key).unwrap_or(&d.rogue_4_layouts["other"])
}

fn rogue_4_allowed(zone: i64, ty: i64) -> bool {
    listed::rules().rogue_4_draw_kinds.contains(&ty) && !matches!((zone, ty), (2, DUEL | PORTAL) | (6 | 7, PORTAL))
}

fn grid_rogue_4_zone_inner(
    detail: &Record<'_>, zone: i64, seed: u64, rules: &FloorConfig, travel: bool,
) -> Option<Grid> {
    let columns = rogue_4_layout(zone);
    let rows = |column: &R4Column| column.as_ref().map_or(listed::rules().rogue_4_draw_height, Vec::len);
    let heights = columns.iter().map(rows).collect();
    let mut grid = Grid::new(seed, zone, heights);
    let mut normal = stage_pool(detail, &format!("ro4_n_{zone}_")).into_iter().cycle();
    let mut elite = stage_pool(detail, &format!("ro4_e_{zone}_")).into_iter().cycle();
    let mut duel = stage_pool(detail, "ro4_duel_");
    duel.retain(|id| id != "ro4_duel_b");
    let boss_pool = if zone <= 4 {
        bosses::middle(detail, "rogue_4", false)
    } else {
        bosses::ending(detail, "rogue_4", &zone.to_string(), "").unwrap_or_default()
    };
    let mut boss_rng = Rng::new(seed, "map|rogue4|mid-boss");
    let boss = pick_stage(&mut boss_rng, &boss_pool);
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
        let pool: Vec<_> = listed::rules().rogue_4_draw_kinds.iter().copied()
            .filter(|&ty| rogue_4_allowed(zone, ty) && !(travel && ty == PORTAL))
            .filter(|&ty| battle_column.is_none_or(|battle| {
                matches!(ty, BATTLE_NORMAL | BATTLE_ELITE) == (x == battle)
            }))
            .collect();
        for y in 0..rows(column) {
            let ty = match column {
                Some(kinds) => kinds[y],
                None => {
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
                BATTLE_BOSS => Some(boss.clone()?),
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
    let vertical = if travel { Vertical::None } else { Vertical::ChanceFrom(1, percent(listed::rules().edge_percent.rogue_4_vertical)) };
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
    Some(grid)
}
