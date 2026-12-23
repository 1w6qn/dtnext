//! 关卡池依赖 Stages 的内容包顺序。官服抓包中跨列边的纵向距离可大于一格。
//! 后期主题 rogue_4 到 rogue_6 的布局和权重缺少足量官服样本。

use crate::rlv2::content::RogueTables;
use dtnext_rules_core::prelude::*;
use super::event_kind::*;
use super::pools::{PoolKind, RunPoolConfig};

use config::listed;
mod graph {
    use super::*;

    /// Wire coordinates are stable across both drivers. Movement never changes the
    /// client's node identifiers, even when an encounter temporarily changes kind.
    #[derive(Clone, Copy, Eq, PartialEq)]
    pub(in crate::rlv2) struct NodeCoord {
        pub(in crate::rlv2) x: i64,
        pub(in crate::rlv2) y: i64,
    }

    impl NodeCoord {
        pub(in crate::rlv2) const fn new(x: i64, y: i64) -> Self { Self { x, y } }

        pub(in crate::rlv2) fn parse(pos: &Value) -> Option<Self> {
            Some(Self::new(pos.field_i64("x")?, pos.field_i64("y")?))
        }

        pub(in crate::rlv2) fn index(self) -> Option<i64> {
            (self.x >= 0 && (0..100).contains(&self.y)).then_some(())?;
            self.x.checked_mul(100)?.checked_add(self.y)
        }

        pub(in crate::rlv2) fn position(self) -> Value {
            json!({"x": self.x,"y": self.y})
        }

        pub(in crate::rlv2) fn edge(self, locked: bool) -> Value {
            let mut edge = self.position();
            if locked { edge["key"] = json!(true); }
            edge
        }
    }

    /// The node/link view is read-only: policy differs (next columns versus
    /// path traversal), but both use the same stored edges and wire coordinates.
    pub(in crate::rlv2) struct ZoneGraph<'a> {
        nodes: &'a Map<String, Value>,
    }

    impl<'a> ZoneGraph<'a> {
        pub(in crate::rlv2) fn new(nodes: &'a Map<String, Value>) -> Self { Self { nodes } }

        pub(in crate::rlv2) fn at(&self, coordinate: NodeCoord) -> Option<(&'a String, &'a Value)> {
            self.nodes.iter().find(|(_, n)| NodeCoord::parse(&n["pos"]) == Some(coordinate))
        }

        pub(in crate::rlv2) fn contains_at(&self, coordinate: NodeCoord, mut accept: impl FnMut(&Value)->bool) -> bool {
            self.nodes.values().any(|node| NodeCoord::parse(&node["pos"]) == Some(coordinate) && accept(node))
        }

        pub(in crate::rlv2) fn edge_to(from: &'a Value, destination: NodeCoord) -> Option<&'a Value> {
            from.field_array("next")?.iter().find(|edge| NodeCoord::parse(edge) == Some(destination))
        }

        pub(in crate::rlv2) fn left(&self) -> Option<i64> {
            self.nodes.values().filter_map(|node| node["pos"].field_i64("x")).min()
        }
    }
}
mod stages;
pub(super) use stages::stage_pool;
pub(super) use stages::{bind_boss_variants, change_stage, stage_ending};
pub(super) use graph::{NodeCoord, ZoneGraph};
use stages::bosses;
pub(super) use bosses::linked_ending;
#[path = "rogue_1/route.rs"]
mod rogue_1;
#[path = "rogue_2/route.rs"]
mod rogue_2;
#[path = "rogue_3/route.rs"]
mod rogue_3;
#[path = "rogue_4/route.rs"]
mod rogue_4;
pub(super) use rogue_3::generate_rogue_3_portal_zone;
pub(super) use rogue_4::generate_rogue_4_hidden_zone;
pub(super) use rogue_2::{generate_rogue_2_hidden_zone, generate_rogue_2_run_zone};
mod config;
#[path = "rogue_5/route.rs"]
mod rogue_5;
use rogue_3::investigation as rogue_3_investigation;
pub(super) use rogue_3_investigation::generate_investigation;
pub(super) use rogue_5::{battle_pool as rogue_5_battle_pool, generate_run_zone as generate_garden_zone};
#[path = "rogue_6/route.rs"]
pub mod rogue_6;
pub(super) use rogue_1::generate_rogue_1_zone;
pub(crate) use rogue_1::{mask_rogue_1_zone, refresh_rogue_1_fog};
use config::FloorConfig;
pub use config::{MapConfig, RunMapConfig};

pub(super) use listed::{ColumnMaps, decode_columns};
pub(super) use rogue_3_investigation::{Routes as InvestigationRoutes, decode_investigation};

/// The selected package must register the destination for a new portal map.
/// Some native special zones (e.g. the sky's link branch) are not portals in this list.
pub(in crate::rlv2) fn registered_portal(detail: &Record<'_>, zone: &str) -> bool {
    detail.dict_record("Zones", zone).is_some()
        && detail.table("GameConst").and_then(|row| row.list("PortalZones"))
            .is_some_and(|portals| (0..portals.len()).any(|index| portals.str(index) == Some(zone)))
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
    if pkg.rogue_detail(theme).and_then(|detail| detail.dict_record("Zones", &format!("zone_{floor}"))).is_none() {
        return Err(missing_layout(theme, floor, kind));
    }
    let snapshot = crate::ext::ext_get(state, &["rlv2", "run", "mapConfigV1"])
        .ok_or_else(|| missing_layout(theme, floor, kind))?;
    let config = RunMapConfig::from_snapshot(pkg, theme, &snapshot)?;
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

type DrawOpening = fn(&ColumnMaps, &Record<'_>, u64, &FloorConfig) -> Grid;
type DrawFloor = fn(&ColumnMaps, &Record<'_>, i64, u64, &FloorConfig) -> RuleResult<Grid>;
type NextMainFloor = fn(&Value, i64, bool) -> Option<i64>;

struct ColumnLayout { open: DrawOpening, rest: DrawFloor, truth: bool }

type StageSource = fn(&Record<'_>, i64, PoolKind, &str) -> StageCandidates;
enum StageCandidates {
    Standard,
    AlreadyBound,
    Actual(Vec<String>),
}
const STANDARD_STAGES: StageSource = |_, _, _, _| StageCandidates::Standard;

pub(in crate::rlv2) struct MapDriver {
    topology: MapTopology,
    max_floor: i64,
    layout: Option<ColumnLayout>,
    next: NextMainFloor,
    stages: StageSource,
}

pub(super) const CASTLE: MapDriver = MapDriver {
    topology: MapTopology::DirectedColumns, max_floor: 6, layout: None,
    next: super::exploration::policy::rogue_1_next,
    stages: rogue_1::override_stage_candidates,
};
pub(super) const LINEAR: MapDriver = MapDriver {
    topology: MapTopology::DirectedColumns, max_floor: 7,
    layout: Some(ColumnLayout { open: rogue_2::opening, rest: rogue_2::draw, truth: false }),
    next: next_linear, stages: STANDARD_STAGES,
};
pub(super) const FOGGED_COLUMNS: MapDriver = MapDriver {
    topology: MapTopology::DirectedColumns, max_floor: 7,
    layout: Some(ColumnLayout { open: rogue_3::opening, rest: rogue_3::draw, truth: true }),
    next: super::exploration::policy::rogue_3_next, stages: STANDARD_STAGES,
};
pub(super) const TRAVEL_COLUMNS: MapDriver = MapDriver {
    topology: MapTopology::DirectedColumns, max_floor: 8,
    layout: Some(ColumnLayout { open: rogue_4::opening, rest: rogue_4::draw, truth: false }),
    next: super::exploration::policy::rogue_4_next, stages: STANDARD_STAGES,
};
pub(super) const GARDEN: MapDriver = MapDriver {
    topology: MapTopology::DirectedColumns, max_floor: 8, layout: None,
    next: super::exploration::policy::rogue_5_next, stages: rogue_5::override_stage_candidates,
};
pub(super) const WALKABLE: MapDriver = MapDriver {
    topology: MapTopology::WalkableGrid, max_floor: 6, layout: None,
    next: next_grid, stages: rogue_6::override_stage_candidates,
};

fn map_driver(theme: &str) -> Option<&'static MapDriver> {
    Some(super::exploration::policy::for_theme(theme)?.map)
}

pub(super) fn topology(theme: &str) -> Option<MapTopology> {
    Some(map_driver(theme)?.topology)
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
fn next_grid(current: &Value, zone: i64, recalled: bool) -> Option<i64> {
    if (1000..1006).contains(&zone) {
        Some(zone - 998 - i64::from(recalled))
    } else {
        next_linear(current, zone, false)
    }
}

/// 生成公开地图与可选的迷雾真相，真相只能写入 dnExt。
pub(crate) fn generate_zone(
    pkg: &Package, theme: &str, zone: i64, seed: u64, config: Option<&RunMapConfig>,
) -> RuleResult<(Value, Option<Value>)> {
    with_main_floor(pkg, theme, zone, seed, config, |detail, seed, rules, driver| {
        let layout = driver.layout.as_ref()
            .ok_or_else(|| RuleError::bad_request(format!("当前主题 {theme} 需要带对局状态的地图驱动")))?;
        let cols = &super::catalog::loaded(pkg)?.columns;
        let grid = if zone == 1 { (layout.open)(cols, detail, seed, rules) } else { (layout.rest)(cols, detail, zone, seed, rules)? };
        let truth = layout.truth.then(|| grid.truth());
        Ok((grid.into_zone(), truth))
    })
}

fn with_main_floor<T>(
    pkg: &Package, theme: &str, zone: i64, seed: u64, config: Option<&RunMapConfig>,
    build: impl FnOnce(&Record<'_>, u64, &FloorConfig, &MapDriver) -> RuleResult<T>,
) -> RuleResult<T> {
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
    build(&detail, seed, rules, driver)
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
    let Some(driver) = map_driver(theme) else { return; };
    let Some(zone_key) = driver.topology.zone_index(zone).map(|zone| zone.to_string()) else {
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
        if !config.has_pool(kind) { return None; }
        let pool = match (driver.stages)(detail, zone, kind, prefix_kind) {
            StageCandidates::AlreadyBound => return None,
            StageCandidates::Actual(pool) => pool,
            StageCandidates::Standard => stage_pool(detail, &format!("ro{}_{prefix_kind}_{zone}_", theme_number(theme))),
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

    fn mask_column_truth(&mut self) {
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

    fn build_edges(&mut self, cols: &ColumnMaps, fixed_full: bool, vertical: Vertical, rules: &FloorConfig) {
        let fixed_full = fixed_full && rules.forward_edge_percent.is_none();
        let branch = percent(rules.forward_edge_percent.unwrap_or(cols.edge_percent.default_forward));
        let zone = self.zone;
        for x in 0..self.columns.len().saturating_sub(1) {
            let right = self.columns[x + 1].len();
            let left = &mut self.columns[x];
            if right == 0 || left.is_empty() { continue; }
            if fixed_full {
                for src in left {
                    for dst in 0..right { src.add_edge(x + 1, dst, false); }
                }
                continue;
            }

            // A monotone walk covers both ordered columns without crossing. Branch
            // density is local configuration, not a fitted or official probability.
            let mut rng = Rng::new(self.seed, &format!("map|column_edges|{zone}|{x}"));
            let (mut i, mut j) = (0, 0);
            loop {
                left[i].add_edge(x + 1, j, false);
                let (di, dj) = (left.len() - 1 - i, right - 1 - j);
                match (di, dj) {
                    (0, 0) => break,
                    (0, _) => j += 1,
                    (_, 0) => i += 1,
                    _ if !rng.chance(branch) => { i += 1; j += 1; }
                    _ if rng.below(di + dj) < di => i += 1,
                    _ => j += 1,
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

fn column_weights<'a>(cols: &'a ColumnMaps, theme: &str, zone: i64) -> &'a [(i64, i64)] {
    cols.weights(theme, zone)
}

fn hidden_kind_of(ty: i64) -> i64 {
    if ty & 0b111 != 0 { 2 } else { 1 }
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
pub(super) fn shop_stages<'a>(cols: &'a ColumnMaps, theme: &str) -> Option<[&'a str; 2]> {
    let rows = cols.shop_battles.stages.get(theme)?;
    Some([&rows[0], &rows[1]])
}

pub(super) fn shop_stage(cols: &ColumnMaps, detail: &Record<'_>, theme: &str, floor: i64) -> Option<String> {
    let stage = shop_stages(cols, theme)?[usize::from(floor >= cols.shop_battles.late_from_floor)];
    detail.list("Stages")?.find_by_str("Key", stage)?;
    Some(stage.to_owned())
}

fn assign_shop_stage(
    cols: &ColumnMaps,
    grid: &mut Grid,
    detail: &Record<'_>,
    theme: &str,
    zone: i64,
    x: usize,
    y: usize,
) {
    if let Some(stage) = shop_stage(cols, detail, theme, zone) {
        grid.set_stage(x, y, stage);
    }
}

fn fill_mid_columns(
    cols: &ColumnMaps,
    grid: &mut Grid,
    detail: &Record<'_>,
    theme: &str,
    zone: i64,
    seed: u64,
    rules: &FloorConfig,
    weights: &[(i64, i64)],
) {
    let columns = grid.columns.len().saturating_sub(1);
    for x in 0..columns {
        for y in 0..grid.columns[x].len() {
            let mut rng = Rng::new(seed, &format!("map|node_type|{theme}|{zone}|{x}|{y}"));
            let ty = pick_weighted(&mut rng, weights, rules);
            grid.set_type(x, y, ty);
            if ty == BATTLE_SHOP {
                assign_shop_stage(cols, grid, detail, theme, zone, x, y);
            }
            assign_battle_stage(grid, detail, theme, zone, seed, x, y, ty);
        }
    }
}

fn fill_tail(cols: &ColumnMaps, grid: &mut Grid, detail: &Record<'_>, theme: &str, zone: i64, tail: &[i64]) {
    let last = grid.columns.len() - 1;
    let n = theme_number(theme);
    let boss = first_stage(detail, &format!("ro{n}_b_{zone}"));
    for (y, &ty) in tail.iter().enumerate() {
        grid.set_type(last, y, ty);
        if ty == BATTLE_SHOP {
            assign_shop_stage(cols, grid, detail, theme, zone, last, y);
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
    cols: &'a ColumnMaps,
    theme: &'static str,
    detail: &'a Record<'a>,
    zone: i64,
    seed: u64,
    rules: &'a FloorConfig,
}

impl ColumnDraw<'_> {
    /// Shared draw → overrides → tail → edges pipeline. Hooks run after the
    /// original draws, so changing later cells does not change RNG consumption.
    fn build(self, heights: Vec<usize>, tail: &[i64], vertical: Vertical, adjust: impl FnOnce(&mut Grid)) -> Grid {
        let weights = column_weights(self.cols, self.theme, self.zone);
        self.build_with_weights(heights, tail, vertical, weights, adjust)
    }

    fn build_with_weights(
        self, mut heights: Vec<usize>, tail: &[i64], vertical: Vertical,
        weights: &[(i64, i64)], adjust: impl FnOnce(&mut Grid),
    ) -> Grid {
        heights.push(tail.len());
        let mut grid = Grid::new(self.seed,self.zone,heights);
        fill_mid_columns(self.cols, &mut grid,self.detail,self.theme,self.zone,self.seed,self.rules,weights);
        adjust(&mut grid);
        fill_tail(self.cols, &mut grid,self.detail,self.theme,self.zone,tail);
        grid.build_edges(self.cols, false,vertical,self.rules);
        grid
    }
}
