use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

use anyhow::{bail, ensure, Context, Result};
use dtnext_data::Package;
use serde_json::Value;

use crate::{roster::Operator, Cell, Placement};
mod crates;
mod runes;
pub use crates::{crate_variants, CrateLayout};

#[derive(Clone)]
pub struct Stage {
    pub map_height: usize,
    pub tiles: Vec<(Cell, Placement)>,
    pub routes: Vec<Route>,
    pub waves: Vec<Wave>,
    pub enemies: BTreeMap<String, Enemy>,
    pub initial_dp: f32,
    pub max_dp: f32,
    pub dp_interval: f32,
    pub dp_per_kill: f32,
    pub trial_devices: BTreeSet<String>,
    pub trial_mechanics: BTreeSet<String>,
    pub deploy_limit: usize,
    pub life_points: i32,
    pub excluded: BTreeSet<String>,
    pub warnings: Vec<String>,
    pub squad_limit: usize,
    operator_adjustments: BTreeMap<String, runes::OperatorAdjustments>,
}

impl Stage {
    pub fn adjust_operator(&self, op: &mut Operator) {
        if let Some(adjustments) = self.operator_adjustments.get(&op.char_id) {
            adjustments.apply(op);
        }
    }
}

#[derive(Clone, Debug)]
pub struct Geometry {
    pub map_height: usize,
    pub warnings: Vec<String>,
    pub tiles: Vec<(Cell, Placement)>,
    pub night: bool,
    pub night_lighting: bool,
    pub routes: Vec<Lane>,
    /// 同一格上所有平民的计划停留人秒。
    pub civilians: Vec<(Cell, f64)>,
    pub fire_corridors: Vec<FireCorridor>,
    /// 关卡排程计数，包括抵达终点时也记入击杀计数的平民。
    pub expected: usize,
    pub exact_count: bool,
    pub civilian_count: usize,
    pub protected_types: BTreeSet<String>,
    pub deploy_limit: usize,
    pub initial_dp: f64,
    pub max_dp: f64,
    pub dp_interval: f64,
    pub life_points: i32,
    pub excluded: BTreeSet<String>,
    pub squad_limit: usize,
    operator_adjustments: BTreeMap<String, runes::OperatorAdjustments>,
}

impl Geometry {
    pub fn adjust_operator(&self, op: &mut Operator) {
        if let Some(adjustments) = self.operator_adjustments.get(&op.char_id) {
            adjustments.apply(op);
        }
    }
}

#[derive(Clone, Debug)]
pub struct FireCorridor {
    pub civilian: Cell,
    pub weight: f64,
    /// 不息恶火从场地左边缘逐行向右，按碰撞先后排列可部署格。
    pub blockers: Vec<Cell>,
}

#[derive(Clone, Debug)]
pub struct Lane {
    pub cells: Vec<Cell>,
    pub flying: bool,
    pub harmless: bool,
    pub count: usize,
    pub enemies: Vec<String>,
    /// 面板按本路线各类敌人的实际出兵数加权。速度单位为格/秒。
    pub hp: f64,
    pub def: f64,
    pub res: f64,
    pub attack_radius: f64,
    pub speed: f64,
    pub wait_seconds: f64,
    pub wait_cells: Vec<(Cell, f64)>,
    /// 前波若须等清场，实战出生时间可能晚于排程下界。
    pub first_spawn: f64,
    /// 草案生成按格心路程、静态移速和相对停留估计最早抵达。
    pub first_arrival: f64,
    /// 评估完整阵容时计入定时停驻，按路线顺序缓存格子与暴露区间。
    pub screen_arrival: f64,
    pub screen_windows: Vec<(Cell, f64, f64)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LevelUse {
    StaticBattle,
    NativeGeometry,
}

const URSUS_CIVILIAN: &str = "enemy_3001_upeopl";
const MAX_SPAWNS: usize = 65_535;

pub fn has_escorts(level: &Value) -> bool {
    level["enemyDbRefs"]
        .as_array()
        .is_some_and(|refs| refs.iter().any(|entry| entry["id"] == URSUS_CIVILIAN))
        || level["waves"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|wave| wave["fragments"].as_array().into_iter().flatten())
            .flat_map(|fragment| fragment["actions"].as_array().into_iter().flatten())
            .any(|action| action["isUnharmfulAndAlwaysCountAsKilled"] == true)
}

fn is_night_map(level: &Value) -> bool {
    level["mapData"]["tags"]
        .as_array()
        .is_some_and(|tags| tags.iter().any(|tag| tag == "night"))
}

#[derive(Debug)]
pub struct NativeOnly(String);

impl std::fmt::Display for NativeOnly {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for NativeOnly {}

macro_rules! model_supports {
    ($condition:expr, $($arg:tt)+) => {
        ensure!($condition, NativeOnly(format!($($arg)+)))
    };
}

mod trial;

#[derive(Clone)]
pub struct Enemy {
    pub hp: f32,
    pub atk: f32,
    pub def: f32,
    pub res: f32,
    pub speed: f32,
    pub interval: f32,
    pub range: f32,
    pub arts: bool,
    pub ranged: bool,
    pub life_loss: i32,
    pub block_cost: i32,
    flying: bool,
}

#[derive(Clone, Default)]
pub struct Route {
    pub flying: bool,
    pub points: Vec<Waypoint>,
}

#[derive(Clone, Copy)]
pub enum Waypoint {
    Move(Cell),
    Disappear,
    Appear(Cell),
    Wait(f32),
    WaitUntil { clock: RouteClock, seconds: f32 },
}

#[derive(Clone, Copy)]
pub enum RouteClock {
    Battle,
    Wave,
    Fragment,
}

impl RouteClock {
    pub fn origin(self, wave_start: f64, fragment_start: f64) -> f64 {
        match self {
            Self::Battle => 0.0,
            Self::Wave => wave_start,
            Self::Fragment => fragment_start,
        }
    }
}

#[derive(Clone)]
pub struct Wave {
    pub spawns: Vec<Spawn>,
    exact_count: bool,
    /// 本波最后一个排程动作发生的相对秒数。清场/超时后才开始 post_delay。
    pub duration: f32,
    pub max_wait: f32,
    pub post_delay: f32,
}

#[derive(Clone)]
pub struct Spawn {
    pub time: f32,
    pub fragment_start: f32,
    pub enemy: String,
    pub route: usize,
    pub blocks_wave: bool,
    always_killed: bool,
    count: usize,
}

fn array(value: &Value) -> Result<&[Value]> {
    match value {
        Value::Null => Ok(&[]),
        Value::Array(items) => Ok(items),
        _ => bail!("关卡数组格式错误"),
    }
}

fn nonempty(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

fn number(value: &Value, key: &str, default: f32) -> Result<f32> {
    if value[key].is_null() {
        return Ok(default);
    }
    let n = value[key]
        .as_f64()
        .with_context(|| format!("{key} 应为数值"))? as f32;
    ensure!(n.is_finite(), "{key} 超出数值范围");
    Ok(n)
}

fn integer(value: &Value, key: &str, default: i32) -> Result<i32> {
    match value.get(key) {
        Some(n) => n
            .as_i64()
            .and_then(|i| i32::try_from(i).ok())
            .with_context(|| format!("{key} 应为整数")),
        None => Ok(default),
    }
}

fn enum_name<'a>(value: &'a Value, names: &[&'static str]) -> Result<&'a str> {
    if let Some(s) = value.as_str() {
        return Ok(s);
    }
    value
        .as_u64()
        .and_then(|i| names.get(usize::try_from(i).ok()?))
        .copied()
        .with_context(|| format!("无法识别枚举 {value}"))
}

// New integer tags from a later content release may control native events.
fn schedule_tag<'a>(value: &'a Value, names: &[&'static str]) -> Result<&'a str> {
    if let Some(tag) = value.as_u64() {
        return Ok(usize::try_from(tag)
            .ok()
            .and_then(|i| names.get(i))
            .copied()
            .unwrap_or("UNKNOWN"));
    }
    enum_name(value, names)
}

fn cell(value: &Value) -> Result<Cell> {
    Ok(Cell {
        row: value["row"]
            .as_i64()
            .and_then(|n| n.try_into().ok())
            .context("缺少有效 row")?,
        col: value["col"]
            .as_i64()
            .and_then(|n| n.try_into().ok())
            .context("缺少有效 col")?,
    })
}

const MOTION_MASK: &[&str] = &["NONE", "WALK_ONLY", "FLY_ONLY", "ALL"];

fn motion_mask(value: &Value) -> Result<u8> {
    let name = enum_name(value, MOTION_MASK)?;
    MOTION_MASK
        .iter()
        .position(|&s| s == name)
        .map(|n| n as u8)
        .with_context(|| format!("未知通行类型 {name}"))
}

struct Grid {
    height: usize,
    width: usize,
    tiles: Vec<(Cell, Placement)>,
    passable: Vec<u8>,
    blocked_edges: BTreeMap<(Cell, Cell), u8>,
}

impl Grid {
    fn load(
        map: &Value,
        unavailable: &BTreeSet<Cell>,
        warnings: &mut BTreeSet<String>,
    ) -> Result<Self> {
        let defs = array(&map["tiles"])?;
        let rows = array(&map["map"])?;
        let width = rows
            .first()
            .and_then(Value::as_array)
            .context("缺少地图行")?
            .len();
        ensure!(
            width > 0 && width <= i32::MAX as usize && rows.len() <= i32::MAX as usize,
            "地图尺寸无效"
        );
        let mut grid = Self {
            height: rows.len(),
            width,
            tiles: Vec::new(),
            passable: Vec::with_capacity(width.checked_mul(rows.len()).context("地图尺寸溢出")?),
            blocked_edges: BTreeMap::new(),
        };
        // map 的首行在画面顶部，路径和预设单位的 row 则从底部开始。
        for (row, indices) in rows.iter().rev().enumerate() {
            let indices = array(indices)?;
            ensure!(indices.len() == width, "地图各行宽度不同");
            for (col, index) in indices.iter().enumerate() {
                let pos = Cell {
                    row: row as i32,
                    col: col as i32,
                };
                let tile = index
                    .as_u64()
                    .and_then(|i| defs.get(usize::try_from(i).ok()?))
                    .with_context(|| format!("地格 {pos:?} 的索引 {index} 无效"))?;
                let tile_key = tile["tileKey"].as_str().context("缺少 tileKey")?;
                let mut pass = motion_mask(&tile["passableMask"])?;
                match tile_key {
                    "tile_forbidden" | "tile_floor" | "tile_road" | "tile_wall" | "tile_empty"
                    | "tile_start" | "tile_end" | "tile_flystart" | "tile_fence"
                    | "tile_fence_bound" | "tile_telin" | "tile_telout" => {}
                    "tile_hole" => pass &= !1, // 固定路线走入坑洞时按不可模拟处理。
                    other => {
                        warnings.insert(format!("地形 {other} 仅计入部署与通行属性"));
                    }
                }
                if nonempty(&tile["effects"]) {
                    warnings.insert(format!("地形 {tile_key} 的附加效果未模拟"));
                }
                grid.passable.push(pass);
                ensure!(
                    tile["playerSideMask"].is_null()
                        || tile["playerSideMask"] == "ALL"
                        || tile["playerSideMask"] == 0,
                    "不支持多人分区部署"
                );
                let kind =
                    match enum_name(&tile["buildableType"], &["NONE", "MELEE", "RANGED", "ALL"])? {
                        "NONE" => continue,
                        "MELEE" => Placement::Melee,
                        "RANGED" => Placement::Ranged,
                        "ALL" => Placement::All,
                        other => bail!("未知部署类型 {other}"),
                    };
                // PRTS BB-2：接驳地块部署需要已在场的干员维持锁链，静态候选只用独立部署格。
                if matches!(tile_key, "tile_merope" | "tile_rarope") {
                    continue;
                }
                if !unavailable.contains(&pos) && tile["isNonebuildableLike"] != true {
                    grid.tiles.push((pos, kind));
                }
            }
        }
        for edge in array(&map["blockEdges"])? {
            let from = cell(&edge["pos"])?;
            ensure!(grid.index(from).is_some(), "阻断边起点 {from:?} 超出地图");
            let (dr, dc) = match enum_name(&edge["direction"], &["UP", "RIGHT", "DOWN", "LEFT"])? {
                "UP" => (1, 0),
                "RIGHT" => (0, 1),
                "DOWN" => (-1, 0),
                "LEFT" => (0, -1),
                other => bail!("未知阻断边方向 {other}"),
            };
            let to = Cell {
                row: from.row + dr,
                col: from.col + dc,
            };
            *grid
                .blocked_edges
                .entry((from.min(to), from.max(to)))
                .or_default() |= motion_mask(&edge["blockMask"])?;
        }
        Ok(grid)
    }

    fn index(&self, cell: Cell) -> Option<usize> {
        let row = cell.row as usize;
        let col = cell.col as usize;
        (row < self.height && col < self.width).then(|| row * self.width + col)
    }

    fn can_step(&self, from: Cell, to: Cell, mask: u8) -> bool {
        self.index(to)
            .is_some_and(|index| self.passable[index] & mask != 0)
            && (self.blocked_edges.is_empty()
                || self
                    .blocked_edges
                    .get(&(from.min(to), from.max(to)))
                    .copied()
                    .unwrap_or(0)
                    & mask
                    == 0)
    }

    fn path(
        &self,
        start: Cell,
        goal: Cell,
        mask: u8,
        diagonal: bool,
        usage: LevelUse,
    ) -> Result<Vec<Cell>> {
        ensure!(
            self.index(start).is_some() && self.index(goal).is_some(),
            "路径端点 {start:?} 或 {goal:?} 超出地图"
        );
        if start == goal {
            return Ok(Vec::new());
        }
        let mut frontier = BinaryHeap::from([Reverse((0_u64, start))]);
        let mut distance = vec![u64::MAX; self.passable.len()];
        let mut parent = vec![start; self.passable.len()];
        distance[self.index(start).unwrap()] = 0;
        while let Some(Reverse((cost, here))) = frontier.pop() {
            if here == goal {
                let mut path = Vec::new();
                let mut pos = goal;
                while pos != start {
                    path.push(pos);
                    pos = parent[self.index(pos).unwrap()];
                }
                path.reverse();
                return Ok(path);
            }
            if distance[self.index(here).unwrap()] != cost {
                continue;
            }
            for (dr, dc) in [
                (0, 1),
                (1, 0),
                (0, -1),
                (-1, 0),
                (1, 1),
                (1, -1),
                (-1, 1),
                (-1, -1),
            ] {
                let next = Cell {
                    row: here.row + dr,
                    col: here.col + dc,
                };
                if !self.can_step(here, next, mask) {
                    continue;
                }
                let is_diagonal = dr != 0 && dc != 0;
                if is_diagonal {
                    let sides = [
                        Cell {
                            row: here.row,
                            col: next.col,
                        },
                        Cell {
                            row: next.row,
                            col: here.col,
                        },
                    ];
                    if !diagonal
                        || !sides
                            .iter()
                            .all(|&p| self.can_step(here, p, mask) && self.can_step(p, next, mask))
                    {
                        continue;
                    }
                }
                let new_cost = cost + if is_diagonal { 1414 } else { 1000 };
                let next_index = self.index(next).unwrap();
                if new_cost < distance[next_index] {
                    distance[next_index] = new_cost;
                    parent[next_index] = here;
                    frontier.push(Reverse((new_cost, next)));
                }
            }
        }
        if usage == LevelUse::NativeGeometry {
            // 动态地图可能在开战后开放通路。保留官方路径端点，以直线距离估计到达时间。
            return Ok(vec![goal]);
        }
        bail!(NativeOnly(format!(
            "路径 {start:?} 到 {goal:?} 的动态通行状态需要原生推演"
        )))
    }
}

fn offset_is_set(offset: &Value) -> bool {
    ["x", "y"]
        .iter()
        .any(|key| offset[key].as_f64().is_some_and(|v| v != 0.0))
}

fn load_route(
    raw: &Value,
    grid: &Grid,
    ignore_start_tile: bool,
    usage: LevelUse,
    warnings: &mut BTreeSet<String>,
) -> Result<Route> {
    let flying = match enum_name(&raw["motionMode"], &["WALK", "FLY", "E_NUM"])? {
        "WALK" => false,
        "FLY" => true,
        other => bail!("出兵使用了无效移动类型 {other}"),
    };
    let mask = if flying { 2 } else { 1 };
    let mut current = cell(&raw["startPosition"])?;
    let start_mask = grid
        .index(current)
        .map(|i| grid.passable[i])
        .with_context(|| format!("出生点 {current:?} 超出地图"))?;
    model_supports!(
        usage == LevelUse::NativeGeometry || ignore_start_tile || start_mask & mask != 0,
        "出生点 {current:?} 不允许此移动类型"
    );
    let mut points = vec![Waypoint::Move(current)];
    let diagonal = raw["allowDiagonalMove"].as_bool().unwrap_or(true);
    let mut has_offset =
        offset_is_set(&raw["spawnRandomRange"]) || offset_is_set(&raw["spawnOffset"]);
    let checkpoints = array(&raw["checkpoints"])?;
    let mut hidden = false;
    for checkpoint in checkpoints {
        match schedule_tag(
            &checkpoint["type"],
            &[
                "MOVE",
                "WAIT_FOR_SECONDS",
                "WAIT_FOR_PLAY_TIME",
                "WAIT_CURRENT_FRAGMENT_TIME",
                "WAIT_CURRENT_WAVE_TIME",
                "DISAPPEAR",
                "APPEAR_AT_POS",
                "ALERT",
                "PATROL_MOVE",
                "WAIT_BOSSRUSH_WAVE",
                "MAP_OFFSET_MOVE",
            ],
        )? {
            "MOVE" => {
                model_supports!(
                    !hidden || usage == LevelUse::NativeGeometry,
                    "消失期间发生移动，需要原生判定何时解除传送"
                );
                let next = cell(&checkpoint["position"])?;
                points.extend(
                    grid.path(current, next, mask, diagonal, usage)?
                        .into_iter()
                        .map(Waypoint::Move),
                );
                current = next;
                has_offset |= offset_is_set(&checkpoint["reachOffset"])
                    || checkpoint["randomizeReachOffset"] == true
                    || number(checkpoint, "reachDistance", 0.0)? != 0.0;
            }
            "WAIT_FOR_SECONDS" => {
                let wait = number(checkpoint, "time", 0.0)?;
                ensure!(wait >= 0.0, "路线等待时长无效");
                points.push(Waypoint::Wait(wait));
            }
            tag @ ("WAIT_FOR_PLAY_TIME"
            | "WAIT_CURRENT_FRAGMENT_TIME"
            | "WAIT_CURRENT_WAVE_TIME") => {
                let seconds = number(checkpoint, "time", 0.0)?;
                ensure!(seconds >= 0.0, "路线等待时刻无效");
                let clock = match tag {
                    "WAIT_FOR_PLAY_TIME" => RouteClock::Battle,
                    "WAIT_CURRENT_FRAGMENT_TIME" => RouteClock::Fragment,
                    _ => RouteClock::Wave,
                };
                points.push(Waypoint::WaitUntil { clock, seconds });
            }
            "DISAPPEAR" => {
                model_supports!(!hidden || usage == LevelUse::NativeGeometry, "重复进入传送");
                hidden = true;
                points.push(Waypoint::Disappear);
                let wait = number(checkpoint, "time", 0.0)?;
                ensure!(wait >= 0.0, "传送等待时长无效");
                if wait > 0.0 {
                    points.push(Waypoint::Wait(wait));
                }
            }
            "APPEAR_AT_POS" => {
                model_supports!(hidden || usage == LevelUse::NativeGeometry, "缺少对应传送入口");
                let next = cell(&checkpoint["position"])?;
                let i = grid.index(next).context("再出现位置超出地图")?;
                model_supports!(
                    usage == LevelUse::NativeGeometry || grid.passable[i] & mask != 0,
                    "传送出口 {next:?} 不允许此移动类型"
                );
                has_offset |= offset_is_set(&checkpoint["reachOffset"])
                    || checkpoint["randomizeReachOffset"] == true;
                hidden = false;
                points.push(Waypoint::Appear(next));
                current = next;
            }
            other if usage == LevelUse::NativeGeometry => {
                warnings.insert(format!("路径指令 {other} 由原生执行，候选沿已知路径点布防"));
            }
            other => bail!(NativeOnly(format!("路径指令 {other} 需要原生推演"))),
        }
    }
    model_supports!(!hidden || usage == LevelUse::NativeGeometry, "路线缺少传送出口");
    points.extend(
        grid.path(current, cell(&raw["endPosition"])?, mask, diagonal, usage)?
            .into_iter()
            .map(Waypoint::Move),
    );
    if has_offset {
        warnings.insert("路线含出生或到达偏移，按格心行进".into());
    }
    Ok(Route { flying, points })
}

const ACTIONS: &[&str] = &[
    "SPAWN",
    "PREVIEW_CURSOR",
    "STORY",
    "TUTORIAL",
    "PLAY_BGM",
    "DISPLAY_ENEMY_INFO",
    "ACTIVATE_PREDEFINED",
    "PLAY_OPERA",
    "TRIGGER_PREDEFINED",
    "BATTLE_EVENTS",
    "WITHDRAW_PREDEFINED",
    "DIALOG",
    "SHOW_ALL_HIDDEN_CARDS",
    "EMPTY",
    "E_NUM",
];

fn non_spawning_action(kind: &str) -> bool {
    matches!(
        kind,
        "PREVIEW_CURSOR"
            | "STORY"
            | "TUTORIAL"
            | "PLAY_BGM"
            | "DISPLAY_ENEMY_INFO"
            | "ACTIVATE_PREDEFINED"
            | "PLAY_OPERA"
            | "TRIGGER_PREDEFINED"
            | "WITHDRAW_PREDEFINED"
            | "DIALOG"
            | "SHOW_ALL_HIDDEN_CARDS"
            | "EMPTY"
    )
}

fn load_wave(
    raw: &Value,
    remaining: &mut usize,
    usage: LevelUse,
    hidden_groups: Option<&BTreeMap<String, bool>>,
    mut estimate_warnings: Option<&mut BTreeSet<String>>,
    mut trial: Option<&mut trial::Trial<'_>>,
) -> Result<Wave> {
    let mut exact_count = true;
    let mut end = number(raw, "preDelay", 0.0)?;
    ensure!(end >= 0.0, "波次 preDelay 为负");
    let mut spawns = Vec::new();
    for fragment in array(&raw["fragments"])? {
        let delay = number(fragment, "preDelay", 0.0)?;
        ensure!(delay >= 0.0, "fragment 的 preDelay 为负");
        let start = end + delay;
        end = start;
        // 同一 fragment 的动作并行，最后一个动作执行完再等待下一段 preDelay。
        for a in array(&fragment["actions"])? {
            let kind = schedule_tag(&a["actionType"], ACTIONS)?;
            if hidden_groups.is_some_and(|groups| {
                a["hiddenGroup"]
                    .as_str()
                    .is_some_and(|group| !group.is_empty() && groups.get(group) != Some(&true))
            }) {
                continue;
            }
            if usage == LevelUse::StaticBattle {
                for key in [
                    "hiddenGroup",
                    "randomSpawnGroupKey",
                    "randomSpawnGroupPackKey",
                ] {
                    model_supports!(
                        !nonempty(&a[key]),
                        "{key}={} 的出兵条件需要原生推演",
                        a[key]
                    );
                }
                for key in ["randomType", "refreshType"] {
                    model_supports!(
                        a[key].is_null() || a[key] == "ALWAYS" || a[key] == 0,
                        "暂不支持 {key}={} 的出兵条件",
                        a[key]
                    );
                }
                if a["blockFragment"] == true {
                    let Some(warnings) = estimate_warnings.as_deref_mut().filter(|_| matches!(kind, "SPAWN" | "PREVIEW_CURSOR" | "DISPLAY_ENEMY_INFO" | "STORY")) else {
                        return Err(NativeOnly(format!("动作 {kind} 阻塞出兵片段，需原生推演")).into());
                    };
                    warnings.insert("已按静态排程估计 blockFragment 出兵，后续波次和开技时机须实机确认".into());
                }
                model_supports!(
                    a["managedByScheduler"] != false
                        && a["useExtraRoute"] != true
                        && a["forceBlockWaveInBranch"] != true,
                    "暂不支持动态执行或额外路径的动作 {kind}"
                );
            } else if kind == "SPAWN" {
                exact_count &= (hidden_groups.is_some() || !nonempty(&a["hiddenGroup"]))
                    && ["randomSpawnGroupKey", "randomSpawnGroupPackKey"]
                        .iter()
                        .all(|k| !nonempty(&a[k]))
                    && ["randomType", "refreshType"]
                        .iter()
                        .all(|k| a[k].is_null() || a[k] == "ALWAYS" || a[k] == 0);
            } else if !non_spawning_action(kind) {
                exact_count = false;
            }
            let count: usize = integer(a, "count", 1)?.try_into().context("动作数量为负")?;
            let delay = number(a, "preDelay", 0.0)?;
            let interval = number(a, "interval", 0.0)?;
            ensure!(delay >= 0.0 && interval >= 0.0, "{kind} 时序为负");
            let first = start + delay;
            end = end.max(first + interval * count.saturating_sub(1) as f32);
            match kind {
                "PREVIEW_CURSOR" | "STORY" | "PLAY_BGM" | "DISPLAY_ENEMY_INFO" | "EMPTY" => {
                    continue
                }
                "SPAWN" => {}
                _ if usage == LevelUse::NativeGeometry => continue,
                "ACTIVATE_PREDEFINED" | "TRIGGER_PREDEFINED" if trial.is_some() => {
                    trial.as_deref_mut().unwrap().predefined(kind, a)?;
                    continue;
                }
                other => bail!(NativeOnly(format!("关卡动作 {other} 需要原生推演"))),
            }
            let enemy = a["key"]
                .as_str()
                .filter(|key| !key.is_empty())
                .context("SPAWN 缺少敌人 ID")?;
            ensure!(
                a["isUnharmfulAndAlwaysCountAsKilled"] != true || usage == LevelUse::NativeGeometry,
                "暂不支持自动记为击杀的目标 {enemy}"
            );
            let route = a["routeIndex"]
                .as_u64()
                .and_then(|n| n.try_into().ok())
                .context("SPAWN 路线索引无效")?;
            *remaining = remaining
                .checked_sub(count)
                .with_context(|| format!("出兵数量超过 {MAX_SPAWNS}"))?;
            // Geometry uses only the count and first arrival, including for long spawn trains.
            let groups = if usage == LevelUse::NativeGeometry {
                count.min(1)
            } else {
                count
            };
            for i in 0..groups {
                spawns.push(Spawn {
                    count: if usage == LevelUse::NativeGeometry {
                        count
                    } else {
                        1
                    },
                    time: first + interval * i as f32,
                    fragment_start: start,
                    enemy: enemy.to_owned(),
                    route,
                    blocks_wave: a["dontBlockWave"] != true,
                    always_killed: a["isUnharmfulAndAlwaysCountAsKilled"] == true,
                });
            }
        }
    }
    ensure!(end.is_finite(), "波次时序超出范围");
    spawns.sort_by(|a, b| a.time.total_cmp(&b.time));
    Ok(Wave {
        spawns,
        exact_count,
        duration: end,
        max_wait: number(raw, "maxTimeWaitingForNextWave", -1.0)?,
        post_delay: number(raw, "postDelay", 0.0)?.max(0.0),
    })
}

// 关卡 JSON 的 Undefinable 写作 m_defined/m_value，包的 Record::json 写作 mDefined/mValue。
// 即使 m_value 是 0，只要该层声明了它就必须覆盖。
fn apply_enemy_fields(fields: &mut Value, layer: &Value) -> Result<()> {
    let Some(obj) = layer.as_object() else {
        ensure!(layer.is_null(), "敌人属性格式错误");
        return Ok(());
    };
    for (key, mut value) in obj {
        if key == "attributes" {
            apply_enemy_fields(fields, value)?;
            continue;
        }
        if let Some(defined) = value.get("m_defined").or_else(|| value.get("mDefined")) {
            if defined != true {
                continue;
            }
            value = value
                .get("m_value")
                .or_else(|| value.get("mValue"))
                .context("已定义敌人属性缺少值")?;
        }
        if !nonempty(value) {
            continue;
        }
        let field = if key == "def_" { "def" } else { key };
        fields[field] = value.clone();
    }
    Ok(())
}

fn apply_database(pkg: &Package, id: &str, level: i32, fields: &mut Value) -> Result<bool> {
    let Some(list) = pkg.record_list("enemy_database", "Enemies", id) else {
        return Ok(false);
    };
    let mut layers = BTreeMap::new();
    for n in 0..list.len() {
        let row = list.table(n).context("敌人等级记录损坏")?;
        let rank = row.i64("Level").unwrap_or(0);
        if rank <= i64::from(level) {
            ensure!(layers.insert(rank, row).is_none(), "重复敌人等级 {rank}");
        }
    }
    ensure!(
        layers.contains_key(&0) && layers.contains_key(&i64::from(level)),
        "缺少敌人 {id} 的等级 {level}"
    );
    // 例如行星碎屑的 2 级只改重量，生命、双防仍取 1 级覆盖值。
    for row in layers.into_values() {
        let data = row
            .table("EnemyData")
            .and_then(|r| r.json())
            .context("敌人等级没有有效 EnemyData")?;
        apply_enemy_fields(fields, &data)?;
    }
    Ok(true)
}

fn enemy_fields(pkg: &Package, id: &str, level: &Value, usage: LevelUse) -> Result<Value> {
    let mut fields = Value::Object(Default::default());
    let reference = array(&level["enemyDbRefs"])?.iter().find(|r| r["id"] == id);
    if let Some(r) = reference {
        if r["useDb"].as_bool().context("enemyDbRefs 缺少 useDb")? {
            let found = apply_database(pkg, id, integer(r, "level", 0)?, &mut fields)?;
            model_supports!(
                found || usage == LevelUse::NativeGeometry,
                "关卡声明的敌人 {id} 需要原生数据"
            );
        } else {
            ensure!(
                r["overwrittenData"].is_object(),
                "useDb=false 的敌人缺少本地属性"
            );
        }
        apply_enemy_fields(&mut fields, &r["overwrittenData"])?;
    } else {
        let inline = array(&level["enemies"])?
            .iter()
            .find(|data| {
                data["alias"]
                    .as_str()
                    .filter(|alias| !alias.is_empty())
                    .or_else(|| data["key"].as_str())
                    == Some(id)
            })
            .context("出兵目标未在 enemyDbRefs 或 enemies 声明")?;
        apply_enemy_fields(&mut fields, inline)?;
    }

    Ok(fields)
}

struct EnemyPanel {
    atk: f32,
    hp: f32,
    def: f32,
    res: f32,
    attack_radius: f32,
    speed: f32,
}

fn enemy_panel(fields: &Value, speed_scale: f32) -> Result<EnemyPanel> {
    model_supports!(!fields["maxHp"].is_null(), "敌人的生命由原生战斗决定");
    let hp = number(fields, "maxHp", 0.0)?;
    let speed = number(fields, "moveSpeed", 1.0)? * speed_scale;
    ensure!(
        hp > 0.0 && speed.is_finite() && speed >= 0.0,
        "敌人的生命或移速无效"
    );
    Ok(EnemyPanel {
        atk: number(fields, "atk", 0.0)?,
        hp,
        def: number(fields, "def", 0.0)?,
        res: number(fields, "magicResistance", 0.0)?,
        attack_radius: number(fields, "rangeRadius", -1.0)?.max(0.0),
        speed,
    })
}

fn load_enemy(
    pkg: &Package,
    id: &str,
    level: &Value,
    speed_scale: f32,
    warnings: &mut BTreeSet<String>,
    rules: &runes::Restrictions<'_>,
) -> Result<Enemy> {
    let fields = enemy_fields(pkg, id, level, LevelUse::StaticBattle)?;
    let mut panel = enemy_panel(&fields, speed_scale)?;
    rules.adjust_enemy(id, &fields, &mut panel, speed_scale)?;
    let prefab = fields["prefabKey"]
        .as_str()
        .or_else(|| fields["key"].as_str())
        .unwrap_or(id);
    let handbook = pkg
        .record("enemy_handbook_table", "EnemyData", id)
        .or_else(|| pkg.record("enemy_handbook_table", "EnemyData", prefab));
    let dmg = handbook.and_then(|h| h.list("DamageType"));
    let damage: Vec<_> = dmg
        .into_iter()
        .flat_map(|list| (0..list.len()).filter_map(move |i| list.i64(i)))
        .collect();
    model_supports!(damage != [2], "敌人的治疗行为需要原生推演");
    let arts = damage.iter().find(|&&kind| kind == 0 || kind == 1) == Some(&1);
    let method = if fields["applyWay"].is_null() {
        "MELEE"
    } else {
        schedule_tag(&fields["applyWay"], &["NONE", "MELEE", "RANGED", "ALL"])?
    };
    model_supports!(
        matches!(method, "NONE" | "MELEE" | "RANGED" | "ALL"),
        "未知攻击方式 {method}"
    );
    let atk = panel.atk;
    let base_time = number(&fields, "baseAttackTime", 1.0)?;
    let attack_speed = number(&fields, "attackSpeed", 100.0)?;
    let attacking =
        method != "NONE" && damage != [3] && atk > 0.0 && attack_speed > 0.0 && base_time > 0.0;
    if attacking && damage.is_empty() {
        warnings.insert(format!("{id} 缺少图鉴伤害类型，普攻按物理计算"));
    } else if attacking && damage.len() > 1 {
        let label = if arts { "法术" } else { "物理" };
        warnings.insert(format!("{id} 有多种伤害类型，普攻按图鉴首项{label}计算"));
    }
    let block = integer(&fields, "blockCnt", 1)?;
    let mut block_cost = integer(&fields, "blockVolume", block)?;
    let mut special_ability = nonempty(&fields["skills"])
        || nonempty(&fields["talentBlackboard"])
        || number(&fields, "hpRecoveryPerSec", 0.0)? != 0.0;
    if let Some(abilities) = handbook.and_then(|h| h.list("AbilityList")) {
        for i in 0..abilities.len() {
            let info = abilities
                .table(i)
                .and_then(|row| row.str("Text"))
                .unwrap_or("");
            // 有些早期敌人的占用阻挡数定义在 prefab 中，国服图鉴同时提供了数值。
            if let Some((digits, rest)) = info
                .strip_prefix("只能被阻挡数大于等于")
                .and_then(|s| s.split_once("的单位阻挡"))
            {
                if let Ok(needed) = digits.parse::<i32>() {
                    block_cost = block_cost.max(needed);
                    special_ability |= !rest.trim_matches(['。', ' ']).is_empty();
                    continue;
                }
            }
            special_ability |= !info.is_empty();
        }
    }
    if special_ability {
        warnings.insert(format!(
            "{id} 含特殊能力或生命回复，模拟采用静态面板与普通攻击"
        ));
    }
    let flying = if fields["motion"].is_null() {
        false
    } else {
        match schedule_tag(&fields["motion"], &["WALK", "FLY", "E_NUM"])? {
            "FLY" => true,
            "WALK" => false,
            other => bail!(NativeOnly(format!("敌人移动方式 {other} 需要原生推演"))),
        }
    };
    model_supports!(
        fields["notCountInTotal"] != true,
        "暂不支持不计入作战目标的敌人"
    );
    let range = panel.attack_radius;
    let life_loss = integer(&fields, "lifePointReduce", 1)?;
    ensure!(
        life_loss >= 0 && block_cost >= 0,
        "敌人的目标价值或占用阻挡数无效"
    );
    if matches!(method, "RANGED" | "ALL") && attacking && range <= 0.0 {
        warnings.insert(format!("{id} 没有可用攻击半径，只模拟受阻时普攻"));
    }
    Ok(Enemy {
        hp: panel.hp,
        atk: if attacking { atk } else { 0.0 },
        def: panel.def,
        res: panel.res,
        speed: panel.speed,
        interval: if attacking {
            base_time * 100.0 / attack_speed
        } else {
            1.0
        },
        range: range.max(0.0),
        ranged: attacking && range > 0.0,
        arts,
        life_loss,
        block_cost,
        flying,
    })
}

fn excluded_ids(level: &Value) -> Result<BTreeSet<String>> {
    let mut excluded = BTreeSet::new();
    for id in array(&level["excludeCharIdList"])? {
        excluded.insert(
            id.as_str()
                .context("excludeCharIdList 有非字符串")?
                .to_owned(),
        );
    }
    Ok(excluded)
}

fn unavailable_tiles(
    level: &Value,
    usage: LevelUse,
    warnings: &mut BTreeSet<String>,
    mut trial_devices: Option<&mut BTreeSet<String>>,
) -> Result<BTreeSet<Cell>> {
    let mut occupied = array(&level["tilesDisallowToLocate"])?
        .iter()
        .map(cell)
        .collect::<Result<BTreeSet<_>>>()?;
    let pre = &level["predefines"];
    if usage == LevelUse::StaticBattle {
        model_supports!(!nonempty(&pre["characterCards"]), "暂不支持预设干员卡");
        for card in array(&pre["tokenCards"])? {
            let id = card["inst"]["characterKey"].as_str().context("预设装置卡缺少 characterKey")?;
            if id == "trap_001_crate" {
                warnings.insert("本次搜索不放置路障，按初始路径计算".into());
            } else if let Some(devices) = trial_devices.as_deref_mut().filter(|_| id.starts_with("trap_")) {
                devices.insert(id.to_owned());
                warnings.insert(format!("试跑方案不使用预设装置卡 {id}"));
            } else {
                bail!(NativeOnly("预设装置卡需要原生推演".into()));
            }
        }
    }
    for field in ["characterInsts", "tokenInsts"] {
        for instance in array(&pre[field])? {
            if instance["hidden"] == true {
                if usage == LevelUse::StaticBattle && field == "characterInsts" {
                    occupied.insert(cell(&instance["position"])?);
                    warnings.insert("为隐藏预设干员保留位置，不计入我方输出".into());
                }
                continue;
            }
            if usage == LevelUse::StaticBattle {
                let id = instance["inst"]["characterKey"]
                    .as_str()
                    .context("预设单位缺少 characterKey")?;
                if !matches!(id, "trap_002_emp" | "trap_346_msos") {
                    let Some(devices) = trial_devices.as_deref_mut()
                        .filter(|_| field == "tokenInsts" && id.starts_with("trap_")) else {
                        bail!(NativeOnly(format!("预设单位 {id} 需要原生推演")));
                    };
                    devices.insert(id.to_owned());
                }
                warnings.insert(format!("预设装置 {id} 保留占格，不估算装置效果"));
            }
            occupied.insert(cell(&instance["position"])?);
        }
    }
    Ok(occupied)
}

struct DeploymentOptions {
    initial_dp: f32,
    max_dp: f32,
    dp_interval: f32,
    deploy_limit: usize,
    life_points: i32,
}

fn deployment_options(options: &Value) -> Result<DeploymentOptions> {
    ensure!(options.is_object(), "缺少 LevelData.options");
    let initial_dp = number(options, "initialCost", 3.0)?;
    let max_dp = number(options, "maxCost", 99.0)?;
    let life_points = integer(options, "maxLifePoint", 15)?;
    ensure!(
        initial_dp >= 0.0 && initial_dp <= max_dp && life_points > 0,
        "初始费用、费用上限或防守点耐久无效"
    );
    Ok(DeploymentOptions {
        initial_dp,
        max_dp,
        dp_interval: number(options, "costIncreaseTime", 1.0)?,
        deploy_limit: integer(options, "characterLimit", 99)?
            .try_into()
            .context("部署上限为负")?,
        life_points,
    })
}

fn native_spawn_count_is_exact(level: &Value) -> Result<bool> {
    let mut exact = !nonempty(&level["extraRoutes"]);
    if nonempty(&level["branches"]) {
        let branches = level["branches"].as_object().context("branches 应为对象")?;
        for branch in branches.values() {
            for phase in array(&branch["phases"])? {
                for action in array(&phase["actions"])? {
                    let kind = schedule_tag(&action["actionType"], ACTIONS)?;
                    exact &= non_spawning_action(kind);
                }
            }
        }
    }
    Ok(exact)
}

#[derive(Default)]
struct RouteSpawns {
    civilians: usize,
    harmless: usize,
    enemies: BTreeMap<String, EnemyRouteSpawns>,
}

struct EnemyRouteSpawns {
    count: usize,
    first: f64,
    wave_start: f64,
    fragment_start: f64,
}

struct TimedStop {
    cell: Cell,
    transit: Option<usize>,
    distance: f64,
    prior_wait: f64,
    clock: RouteClock,
    seconds: f32,
}

#[derive(Default)]
struct RouteTiming {
    cells: Vec<Cell>,
    distance: f64,
    wait_seconds: f64,
    wait_cells: BTreeMap<Cell, f64>,
    transit: BTreeMap<usize, f64>,
    timed_stops: Vec<TimedStop>,
}

impl RouteTiming {
    fn new(route: &Route) -> Self {
        let mut timing = Self::default();
        let mut hidden = false;
        for &point in &route.points {
            match point {
                Waypoint::Move(cell) => {
                    if let Some(&previous) = timing.cells.last() {
                        timing.distance += f64::from(cell.row - previous.row)
                            .hypot(f64::from(cell.col - previous.col));
                    }
                    timing.cells.push(cell);
                }
                Waypoint::Disappear => hidden = true,
                Waypoint::Appear(cell) => {
                    hidden = false;
                    timing.cells.push(cell);
                }
                Waypoint::Wait(seconds) => {
                    timing.wait_seconds += f64::from(seconds);
                    if hidden {
                        *timing.transit.entry(timing.cells.len()).or_default() += f64::from(seconds);
                    } else if let Some(&cell) = timing.cells.last() {
                        *timing.wait_cells.entry(cell).or_default() += f64::from(seconds);
                    }
                }
                Waypoint::WaitUntil { clock, seconds } => {
                    if let Some(&cell) = timing.cells.last() {
                        timing.timed_stops.push(TimedStop {
                            cell,
                            transit: hidden.then_some(timing.cells.len()),
                            distance: timing.distance,
                            prior_wait: timing.wait_seconds,
                            clock,
                            seconds,
                        });
                    }
                }
            }
        }
        timing
    }
}

fn travel_seconds(distance: f64, speed: f64) -> f64 {
    if distance == 0.0 {
        0.0
    } else {
        distance / speed
    }
}

struct FireBallPath {
    reported_id: String,
    cast_delay: f64,
    move_speed: f64,
}

fn life_loss_fire_ball(
    fields: &Value,
    pkg: &Package,
    level: &Value,
    rules: &runes::Restrictions<'_>,
    speed_scale: f32,
) -> Result<Option<FireBallPath>> {
    if rules.exit_life_penalties.is_empty() {
        return Ok(None);
    }
    // 未被阻挡的深池塑能术师会沿自己的路线施放净浊之焰。阻挡触发的技能由原生处理。
    // PRTS 深池塑能术师队长「塑能」；初始冷却和被召唤敌种来自同版内容包。
    let Some(skill) = array(&fields["skills"])?
        .iter()
        .find(|skill| skill["prefabKey"] == "SummonFireBall2")
    else {
        return Ok(None);
    };
    let Some(enemy) = array(&skill["blackboard"])?
        .iter()
        .find(|arg| arg["key"] == "enemy_key")
        .and_then(|arg| arg["valueStr"].as_str())
        .filter(|enemy| rules.exit_life_penalties.contains(*enemy))
    else {
        return Ok(None);
    };
    let fire_ball = enemy_fields(pkg, enemy, level, LevelUse::NativeGeometry)?;
    let mut panel = enemy_panel(&fire_ball, speed_scale)?;
    rules.adjust_enemy(enemy, &fire_ball, &mut panel, speed_scale)?;
    Ok((panel.speed > 0.0).then_some(FireBallPath {
        reported_id: fire_ball["prefabKey"].as_str().unwrap_or(enemy).to_owned(),
        cast_delay: f64::from(number(skill, "initCooldown", 0.0)?),
        move_speed: f64::from(panel.speed),
    }))
}

fn summarize_lane(
    timing: RouteTiming,
    flying: bool,
    usage: &RouteSpawns,
    panels: &BTreeMap<String, Option<EnemyPanel>>,
    fire_balls: &BTreeMap<String, FireBallPath>,
) -> Lane {
    let RouteTiming {
        cells,
        distance,
        wait_seconds,
        wait_cells,
        mut transit,
        timed_stops,
    } = timing;
    let groups = &usage.enemies;
    let count: usize = groups.values().map(|group| group.count).sum();
    let mut lane = Lane {
        cells,
        flying,
        harmless: usage.harmless == count,
        count,
        enemies: groups.keys().cloned().collect(),
        hp: 0.0,
        def: 0.0,
        res: 0.0,
        attack_radius: 0.0,
        speed: 0.0,
        wait_seconds: wait_cells.values().sum(),
        wait_cells: wait_cells
            .iter()
            .map(|(&cell, &wait)| (cell, wait))
            .collect(),
        first_spawn: f64::INFINITY,
        first_arrival: f64::INFINITY,
        screen_arrival: f64::INFINITY,
        screen_windows: Vec::new(),
    };
    let known_count: usize = groups
        .iter()
        .filter(|(id, _)| panels[*id].is_some())
        .map(|(_, group)| group.count)
        .sum();
    let mut earliest = f64::INFINITY;
    let mut earliest_holds = Vec::new();
    for (id, group) in groups {
        let first = group.first;
        lane.first_spawn = lane.first_spawn.min(first);
        let Some(panel) = &panels[id] else {
            // With no native movement/HP sample, the earliest bound is the spawn itself.
            if first < earliest {
                earliest = first;
                earliest_holds.clear();
            }
            lane.first_arrival = lane.first_arrival.min(first);
            lane.screen_arrival = lane.screen_arrival.min(first);
            continue;
        };
        let weight = group.count as f64 / known_count as f64;
        let speed = f64::from(panel.speed);
        lane.hp += f64::from(panel.hp) * weight;
        lane.def += f64::from(panel.def) * weight;
        lane.res += f64::from(panel.res) * weight;
        lane.attack_radius = lane.attack_radius.max(f64::from(panel.attack_radius));
        lane.speed += speed * weight;
        let mut holds = Vec::new();
        let mut timed_wait = 0.0;
        for stop in &timed_stops {
            let reached =
                first + travel_seconds(stop.distance, speed) + stop.prior_wait + timed_wait;
            let release =
                stop.clock.origin(group.wave_start, group.fragment_start) + f64::from(stop.seconds);
            if release > reached {
                let duration = release - reached;
                timed_wait += duration;
                holds.push((stop, duration));
            }
        }
        let arrival_before_timed_stops = first + wait_seconds + travel_seconds(distance, speed);
        let arrival = arrival_before_timed_stops + timed_wait;
        if arrival < earliest {
            earliest = arrival;
            earliest_holds = holds;
        }
        lane.first_arrival = lane.first_arrival.min(arrival_before_timed_stops);
        lane.screen_arrival = lane.screen_arrival.min(arrival);
        if let Some(fire_ball) = fire_balls.get(id) {
            // 火球沿术师的路线前进，其到达不受术师自身的停留时间限制。
            let arrival = first + fire_ball.cast_delay + distance / fire_ball.move_speed;
            lane.first_arrival = lane.first_arrival.min(arrival);
            lane.screen_arrival = lane.screen_arrival.min(arrival);
            if !lane.enemies.contains(&fire_ball.reported_id) {
                lane.enemies.push(fire_ball.reported_id.clone());
            }
        }
    }
    let mut screen_wait = wait_seconds;
    let mut screen_stops = wait_cells;
    for (stop, seconds) in earliest_holds {
        screen_wait += seconds;
        if let Some(exit) = stop.transit {
            *transit.entry(exit).or_default() += seconds;
        } else {
            *screen_stops.entry(stop.cell).or_default() += seconds;
        }
    }
    let step = (lane.screen_arrival - lane.first_spawn - screen_wait).max(0.0)
        / lane.cells.len().max(1) as f64;
    let mut now = lane.first_spawn;
    lane.screen_windows = lane
        .cells
        .iter()
        .enumerate()
        .map(|(index, &cell)| {
            // 传送耗时推迟出口及后续的到达时刻，入口没有这段可攻击时间。
            now += transit.get(&index).copied().unwrap_or_default();
            let begin = now;
            now += step + screen_stops.remove(&cell).unwrap_or_default();
            (cell, begin, now)
        })
        .collect();
    lane
}

pub fn native_geometry(
    pkg: &Package,
    level: &Value,
    stage: &crate::input::StageInfo,
    roster: &[Operator],
    packed_runes: &[Value],
) -> Result<Geometry> {
    let mut exact_count = native_spawn_count_is_exact(level)?;
    let mut uncounted = BTreeSet::new();
    let mut protected_types = BTreeSet::new();
    let mut omit_from_total = 0;
    let options = &level["options"];
    let mut deployment = deployment_options(options)?;
    if !packed_runes.is_empty() && deployment.dp_interval >= 9999.0 {
        // 全息 LS-4 将自然回费间隔设到常规战斗无法抵达的时间，击杀回费由原生引擎发放。
        deployment.dp_interval = 0.0;
    }
    let mut warnings = BTreeSet::new();
    let mut occupied = unavailable_tiles(level, LevelUse::NativeGeometry, &mut warnings, None)?;
    let rules = runes::restrictions(
        pkg,
        level,
        stage,
        roster,
        &mut deployment,
        &mut occupied,
        packed_runes,
    )?;
    if !rules.native_rules.is_empty() {
        exact_count = false;
        warnings.insert(format!(
            "由原生引擎执行关卡符文 {}，出兵总数以结算为准",
            rules
                .native_rules
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join("、")
        ));
    }
    let grid = Grid::load(&level["mapData"], &occupied, &mut warnings)?;
    let mut used = BTreeMap::<usize, RouteSpawns>::new();
    let speed_scale = number(options, "moveMultiplier", 0.5)?;
    ensure!(speed_scale > 0.0, "无效的关卡移速倍率");
    let mut panels = BTreeMap::new();
    let mut fire_balls = BTreeMap::new();
    let mut has_screen_attack = false;
    let mut remaining = MAX_SPAWNS;
    let mut wave_start = 0.0;
    let groups = (!packed_runes.is_empty()).then_some(&rules.hidden_groups);
    let mut has_harmless_enemies = false;
    for (i, raw) in array(&level["waves"])?.iter().enumerate() {
        let wave = load_wave(raw, &mut remaining, LevelUse::NativeGeometry, groups, None, None)
            .with_context(|| format!("第 {} 波", i + 1))?;
        exact_count &= wave.exact_count;
        for mut spawn in wave.spawns {
            if let Some(replacement) = rules.replacements.get(&spawn.enemy) {
                spawn.enemy.clone_from(replacement);
            }
            let usage = used.entry(spawn.route).or_default();
            if spawn.enemy == URSUS_CIVILIAN || (groups.is_none() && spawn.always_killed) {
                protected_types.insert(spawn.enemy);
                usage.civilians += spawn.count;
            } else {
                if spawn.always_killed {
                    has_harmless_enemies = true;
                    usage.harmless += spawn.count;
                }
                if !panels.contains_key(&spawn.enemy) {
                    let fields = enemy_fields(pkg, &spawn.enemy, level, LevelUse::NativeGeometry)
                        .with_context(|| format!("解析敌人 {}", spawn.enemy))?;
                    if let Some(fire_ball) =
                        life_loss_fire_ball(&fields, pkg, level, &rules, speed_scale)?
                    {
                        fire_balls.insert(spawn.enemy.clone(), fire_ball);
                    }
                    // 同一首领的 SummonFlame 分支只部署能量聚合体，其预设坐标与全场火球无关。
                    has_screen_attack |= fields["prefabKey"] == "enemy_1515_bsnake"
                        && array(&fields["skills"])?
                            .iter()
                            .any(|s| s["prefabKey"] == "ScreenAttack");
                    if fields["notCountInTotal"] == true {
                        uncounted.insert(spawn.enemy.clone());
                    }
                    let panel = match enemy_panel(&fields, speed_scale) {
                        Ok(mut panel) => {
                            rules.adjust_enemy(&spawn.enemy, &fields, &mut panel, speed_scale)?;
                            Some(panel)
                        }
                        Err(error) if error.is::<NativeOnly>() => {
                            exact_count = false;
                            warnings.insert(format!(
                                "{} 缺少静态面板，按出兵位置和时刻布防",
                                spawn.enemy
                            ));
                            None
                        }
                        Err(error) => return Err(error),
                    };
                    panels.insert(spawn.enemy.clone(), panel);
                }
                let first = wave_start + f64::from(spawn.time);
                if uncounted.contains(&spawn.enemy) {
                    omit_from_total += spawn.count;
                }
                // 波次与片段均按排程顺序展开，保留本路线本敌种的首个出兵及其时钟。
                let group = usage
                    .enemies
                    .entry(spawn.enemy)
                    .or_insert(EnemyRouteSpawns {
                        count: 0,
                        first,
                        wave_start,
                        fragment_start: wave_start + f64::from(spawn.fragment_start),
                    });
                group.count += spawn.count;
            }
        }
        wave_start += f64::from(wave.duration) + f64::from(wave.post_delay);
    }
    ensure!(!used.is_empty(), "关卡没有可计数的出兵");
    if has_harmless_enemies {
        warnings.insert("无害敌人抵达目标点时计为击杀，不扣除生命".into());
    }
    if !exact_count {
        warnings.insert("静态出兵排程用于布防，实际目标总数取原生结算".into());
    }
    let raw_routes = array(&level["routes"])?;
    let mut routes = Vec::new();
    let mut civilian_stops = BTreeMap::<Cell, f64>::new();
    let mut civilian_count = 0;
    for (index, usage) in used {
        let raw = raw_routes
            .get(index)
            .with_context(|| format!("SPAWN 引用了不存在的路线 {index}"))?;
        let route = load_route(
            raw,
            &grid,
            options["reachableCheckIgnoreStartTile"] == true,
            LevelUse::NativeGeometry,
            &mut warnings,
        )
        .with_context(|| format!("路线 {index}"))?;
        let timing = RouteTiming::new(&route);
        if usage.civilians > 0 {
            for (&cell, &seconds) in &timing.wait_cells {
                if seconds > 0.0 {
                    *civilian_stops.entry(cell).or_default() += seconds * usage.civilians as f64;
                }
            }
        }
        civilian_count += usage.civilians;
        if !usage.enemies.is_empty() {
            routes.push(summarize_lane(
                timing,
                route.flying,
                &usage,
                &panels,
                &fire_balls,
            ));
        }
    }
    let civilians: Vec<_> = civilian_stops.into_iter().collect();
    // PRTS “不死的黑蛇” r447006 的不息恶火规则确定入射边和首碰；
    // 关卡未给出投射物的精确出生坐标。待保护格来自该关平民路线。
    let fire_corridors = if has_screen_attack {
        civilians
            .iter()
            .map(|&(civilian, weight)| {
                let blockers = grid
                    .tiles
                    .iter()
                    .filter_map(|&(cell, _)| {
                        (cell.row == civilian.row && cell.col < civilian.col).then_some(cell)
                    })
                    .collect();
                FireCorridor {
                    civilian,
                    weight,
                    blockers,
                }
            })
            .collect()
    } else {
        Vec::new()
    };
    let night = is_night_map(level);
    let night_lighting = night && level["predefines"]["tokenCards"].as_array().is_some_and(|cards| {
        cards.iter().any(|card| {
            card["inst"]["characterKey"] == "trap_049_candle"
                && card["initialCnt"].as_u64().is_some_and(|count| count > 0)
                && card["hidden"] != true
                && card["hidden"] != 1
        })
    });
    Ok(Geometry {
        warnings: warnings.into_iter().collect(),
        map_height: grid.height,
        tiles: grid.tiles,
        night,
        night_lighting,
        routes,
        civilians,
        fire_corridors,
        expected: MAX_SPAWNS - remaining - omit_from_total,
        exact_count,
        civilian_count,
        protected_types,
        deploy_limit: deployment.deploy_limit,
        initial_dp: f64::from(deployment.initial_dp),
        max_dp: f64::from(deployment.max_dp),
        dp_interval: f64::from(deployment.dp_interval),
        life_points: deployment.life_points,
        excluded: rules.excluded,
        squad_limit: rules.squad_limit,
        operator_adjustments: rules.operators,
    })
}

fn dp_per_kill(level: &Value) -> Result<f32> {
    let buffs = array(&level["globalBuffs"])?;
    if buffs.is_empty() {
        return Ok(0.0);
    }
    let [buff] = buffs else {
        return Err(NativeOnly("多项关卡全局效果需要原生推演".into()).into());
    };
    model_supports!(
        buff["prefabKey"] == "kill_to_add_cost",
        "该关卡全局效果需要原生推演"
    );
    let pass = &buff["passProfessionMaskFlag"];
    let profession = &buff["professionMask"];
    let side = &buff["playerSideMask"];
    model_supports!(
        (pass.is_null() || pass == false || pass == 0)
            && (profession.is_null() || profession == "NONE" || profession == 0)
            && (side.is_null() || side == "ALL" || side == 0),
        "带职业或阵营限制的击杀回费需要原生推演"
    );
    let [cost] = array(&buff["blackboard"])? else {
        return Err(NativeOnly("击杀回费含其他参数，需要原生推演".into()).into());
    };
    model_supports!(cost["key"] == "cost", "未知击杀回费参数需要原生推演");
    let amount = number(cost, "value", -1.0)?;
    ensure!(
        amount >= 0.0 && amount.fract() == 0.0,
        "击杀回费必须是非负整数"
    );
    Ok(amount)
}

pub fn load_stage(
    pkg: &Package,
    level: &Value,
    estimate_fragments: bool,
    native_trial: bool,
    info: &crate::input::StageInfo,
    roster: &[Operator],
) -> Result<Stage> {
    model_supports!(!is_night_map(level), "黑夜视野会改变可部署地格");
    let support = &level["branches"]["predefined_character"];
    let scripted_allies = estimate_fragments && !support.is_null()
        && level["branches"].as_object().is_some_and(|o| o.len() == 1)
        && array(&support["phases"])?.iter().all(|phase| {
            phase["actions"].as_array().is_some_and(|actions| actions.iter().all(|a| {
                schedule_tag(&a["actionType"], ACTIONS).ok() == Some("ACTIVATE_PREDEFINED")
                    && a["key"].as_str().is_some_and(|k| k.starts_with("char_"))
            }))
        });
    let mut trial = trial::Trial::new(level);
    if !scripted_allies {
        if nonempty(&level["branches"]) {
            model_supports!(native_trial, "暂不支持动态出兵分支 branches");
            trial.branches(pkg)?;
        } else {
            model_supports!(!nonempty(&level["extraRoutes"]), "暂不支持额外生成单位使用的 extraRoutes");
        }
    }
    let dp_per_kill = dp_per_kill(level)?;
    let options = &level["options"];
    let mut deployment = deployment_options(options)?;
    model_supports!(
        options["functionDisableMask"].is_null()
            || options["functionDisableMask"] == "NONE"
            || options["functionDisableMask"] == 0,
        "暂不支持带操作禁用掩码的关卡"
    );
    model_supports!(
        number(options, "maxPlayTime", -1.0)? <= 0.0,
        "暂不支持限时胜负条件"
    );
    model_supports!(
        !nonempty(&options["configBlackBoard"]),
        "暂不支持关卡选项中的特殊机制 configBlackBoard"
    );
    let mut warnings = BTreeSet::new();
    let mut trial_devices = BTreeSet::new();
    let mut occupied = unavailable_tiles(level, LevelUse::StaticBattle, &mut warnings,
        native_trial.then_some(&mut trial_devices))?;
    let rules = runes::restrictions(pkg, level, info, roster, &mut deployment, &mut occupied, &[])?;
    for key in &rules.native_rules {
        match key.as_str() {
            "env_system_new" if native_trial => trial.environment(info.difficulty)?,
            "cbuff_token_initial_cnt" if estimate_fragments => {
                warnings.insert("关卡调整装置初始数量，当前方案不部署装置".into());
            }
            "ebuff_skill_cd" if estimate_fragments => {
                warnings.insert("关卡改变敌方技能冷却，轻量模型不模拟敌方技能，需实机复验".into());
            }
            "ebuff_weight" if estimate_fragments => {
                warnings.insert("关卡改变敌方重量，轻量模型不模拟推拉位移，需实机复验".into());
            }
            _ => bail!(NativeOnly(format!("关卡符文 {key} 需要原生推演"))),
        }
    }
    let mut grid = Grid::load(&level["mapData"], &occupied, &mut warnings)?;
    trial.reserve_stove_paths(&grid)?;
    if nonempty(&level["mapData"]["effects"]) || nonempty(&level["mapData"]["layerRects"]) {
        warnings.insert("地图附加区域效果未模拟".into());
    }
    let mut remaining = MAX_SPAWNS;
    let waves = array(&level["waves"])?
        .iter()
        .enumerate()
        .map(|(i, wave)| {
            load_wave(wave, &mut remaining, LevelUse::StaticBattle, None,
                estimate_fragments.then_some(&mut warnings), native_trial.then_some(&mut trial))
                .with_context(|| format!("第 {} 波", i + 1))
        })
        .collect::<Result<Vec<_>>>()?;
    let spawns = waves.iter().flat_map(|wave| &wave.spawns);
    let used_routes: BTreeSet<_> = spawns.clone().map(|spawn| spawn.route).collect();
    ensure!(!used_routes.is_empty(), "关卡没有可模拟的敌人出兵");
    let raw_routes = array(&level["routes"])?;
    ensure!(
        used_routes.iter().all(|&i| i < raw_routes.len()),
        "SPAWN 引用了不存在的路线"
    );
    // 表现动作会带有 E_NUM 占位路线，维持原始索引，只展开真实出兵引用的路线。
    let mut routes = vec![Route::default(); raw_routes.len()];
    for i in used_routes {
        routes[i] = load_route(
            &raw_routes[i],
            &grid,
            options["reachableCheckIgnoreStartTile"] == true,
            LevelUse::StaticBattle,
            &mut warnings,
        )
        .with_context(|| format!("路线 {i}"))?;
    }
    let speed_scale = number(options, "moveMultiplier", 0.5)?;
    ensure!(speed_scale > 0.0, "无效的关卡移速倍率");
    let mut enemies = BTreeMap::new();
    for spawn in spawns {
        if !enemies.contains_key(&spawn.enemy) {
            let enemy = load_enemy(pkg, &spawn.enemy, level, speed_scale, &mut warnings, &rules)
                .with_context(|| format!("解析敌人 {}", spawn.enemy))?;
            enemies.insert(spawn.enemy.clone(), enemy);
        }
        model_supports!(
            enemies[&spawn.enemy].flying == routes[spawn.route].flying,
            "{} 行动方式与路线 {} 不同，暂不支持该组合",
            spawn.enemy,
            spawn.route
        );
    }
    grid.tiles.retain(|(cell, _)| !trial.reserved.contains(cell));
    warnings.extend(trial.warnings);
    Ok(Stage {
        map_height: grid.height,
        tiles: grid.tiles,
        routes,
        waves,
        enemies,
        initial_dp: deployment.initial_dp,
        max_dp: deployment.max_dp,
        dp_interval: deployment.dp_interval,
        dp_per_kill,
        trial_devices,
        trial_mechanics: trial.mechanics,
        deploy_limit: deployment.deploy_limit,
        life_points: deployment.life_points,
        excluded: rules.excluded,
        squad_limit: rules.squad_limit,
        operator_adjustments: rules.operators,
        warnings: warnings.into_iter().collect(),
    })
}
