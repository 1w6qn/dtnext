//! 集成战略 V2（/rlv2/*）地图生成（切片 175 第 1 层 / 切片 180 第 2..7 层）。
//!
//! 证据优先级：
//! 1. 官服抓包 tmp/rlv2/zone1-captures.md（2023-07..2024-05，12 份 finishEvent）：zone_1 的
//!    map.zones 键为字符串 "1"、zone.index=1；节点 index 为字符串 x*100+y；生成时节点字段只有
//!    index/pos/next/type + 可选 stage/visibility/zone_end；zone 体只有 {id,index,nodes,variation}。
//!    rogue_6 构造、节点抽取及其起点/AP 由 rogue6.rs 处理。
//! 2. 参考实现语义 tmp/rlv2/zone1-algorithm.md：六主题列数/类型权重/边规则/rogue_6 构造模板。
//! 3. 内容包 roguelike_topic_table：Stages 的 Key 向量顺序是关卡池的唯一权威来源（禁止排序）。
//!
//! 随机性只来自 (seed, 固定 key) 的 splitmix64 序列：同一 (theme,zone,seed) 逐字节相同，
//! WAL 重放用同一 now 派生的 seed 可复算；生成器不读系统熵、不读时钟。
//!
//! 已知偏差（抓包无法确定，详见 tmp/s177/NOTES.md）：
//! - rogue_4/5/6 缺少足量官服地图快照；rogue_6 使用已溯源的构造表。
//! - rogue_3 迷雾统一按「起点列之外全部未探明」处理（抓包 res_1061 的 x1 已揭示取决于 module.vision，
//!   本切片不实现 vision 推进）。
//! - rogue_2 variation 局按抓包补
//!   1 条跨列 key 边（0→(1,y)），variation 取抓包出现的两个 id。
//! - 跨列 dy 允许大于 1（抓包规则），不是参考实现的「y-1/y/y+1」。

use dtnext_data::{Package, Record};
use serde_json::{Map, Value, json};

use crate::RuleError;
use crate::rlv2_pools::{PoolKind, RunPoolConfig};

mod castle;
mod config;
mod rogue5;
pub mod rogue6;
pub(crate) use castle::{generate_castle_zone, mask_castle_zone, refresh_castle_fog};
use config::FloorConfig;
pub use config::{MapConfig, RunMapConfig};
pub(crate) use rogue5::Rogue5FloorOptions;
use rogue6::{ROGUE6_F1_FAR, ROGUE6_F1_NEAR, rogue6_types};
pub use rogue6::{
    Rogue6Floor, Rogue6FloorOptions, Rogue6Route, generate_rogue6_floor, rogue6_portal_templates,
};

const RLV2_TABLE: &str = "roguelike_topic_table";
const RLV2_DETAILS: &str = "Details";

// 客户端 RoguelikeEventType 位标志（RoguelikeEventType.cs:9-79）。
const BATTLE_NORMAL: i64 = 1;
const BATTLE_ELITE: i64 = 2;
const BATTLE_BOSS: i64 = 4;
const SHOP: i64 = 8;
const INCIDENT: i64 = 32;
const TREASURE: i64 = 64;
const ENTERTAINMENT: i64 = 128;
const UNKNOWN: i64 = 256;
const REST: i64 = 16;
const WISH: i64 = 512;
const SACRIFICE: i64 = 1024;
const EXPEDITION: i64 = 2048;
const BATTLE_SHOP: i64 = 4096;
const PORTAL: i64 = 8192;
const STORY: i64 = 32_768;
const STORY_HIDDEN: i64 = 65_536;
const ALCHEMY: i64 = 131_072;
const DUEL: i64 = 262_144;
const SECRET_SHOP: i64 = 2_097_152;
const TUNNEL: i64 = 4_194_304;
const VISIBLE_END: i64 = 8_388_608;
const VISIBLE_PATH: i64 = 16_777_216;
const EMERGENCY_AID: i64 = 33_554_432;
const RAIN_VIEW: i64 = 67_108_864;
const RESIDENT: i64 = 134_217_728;
const EMPTY_GLADE: i64 = 268_435_456;

/// splitmix64 的 keyed 随机源：种子 = FNV-1a(seed_bytes + key)，保证同一 (seed,key) 同序列。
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
) -> Result<(Value, Option<Value>), RuleError> {
    if zone < 1 {
        return Err(RuleError::bad_request(format!("非法层号：{zone}")));
    }
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, theme) else {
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
    let override_rules = config.and_then(|config| config.floor(zone));
    let rules = override_rules.unwrap_or(&default);
    if theme == "rogue_5" {
        let seed = if zone == 1 { seed } else { fnv1a(seed, &format!("map|zone|{theme}|{zone}")) };
        return Ok((rogue5::generate(&detail, zone, seed, rules, rogue5_options)?, None));
    }
    let mist = theme == "rogue_3";
    if zone == 1 {
        let grid = match theme {
            "rogue_2" => grid_rogue2(&detail, seed, rules),
            "rogue_3" => grid_rogue3(&detail, seed, rules),
            "rogue_4" => grid_rogue4(&detail, seed, rules),
            other => return Err(RuleError::bad_request(format!("未知集成战略主题：{other}"))),
        };
        let truth = mist.then(|| grid.truth());
        return Ok((grid.into_zone(), truth));
    }
    // 第 >=2 层：先按 (theme, zone) 派生层内种子，生成器内部所有键控 RNG 都以此 seed 为根。
    let seed = fnv1a(seed, &format!("map|zone|{theme}|{zone}"));
    let grid = match theme {
        "rogue_2" => grid_rogue2_zone(&detail, zone, seed, rules, 0),
        "rogue_3" => grid_rogue3_zone(&detail, zone, seed, rules),
        "rogue_4" => grid_rogue4_zone(&detail, zone, seed, rules),
        other => return Err(RuleError::bad_request(format!("未知集成战略主题：{other}"))),
    };
    let truth = mist.then(|| grid.truth());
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
    let mut grid = Grid::new(seed, "7", 7, 7, vec![2, 2, 2, 1], None);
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

/// 生成抓包确认的 rogue_3 深埋迷境布局。
pub(crate) fn generate_rogue3_portal_zone(
    detail: &Record<'_>,
    zone_id: &str,
    zone_index: i64,
    seed: u64,
    pool_config: Option<&RunPoolConfig>,
) -> Option<(Value, Value)> {
    let (floor, heights) = match zone_id {
        "zone_s_3_1a_1" => (3, vec![2, 3]),
        "zone_s_2_2a_2" => (2, vec![2, 2, 2]),
        _ => {
            let mut parts = zone_id.split('_');
            if parts.next() != Some("zone") || parts.next() != Some("s") {
                return None;
            }
            let floor = parts.next()?.parse::<i64>().ok()?;
            if !(2..=6).contains(&floor) {
                return None;
            }
            let layout = parts.next()?;
            let heights = match layout {
                "1a" => vec![2, 3],
                "1b" => vec![2, 3, 2],
                "1c" => vec![2, 2, 2],
                "1d" => vec![2, 3, 1],
                "1e" => vec![2, 2, 1],
                "2a" | "2c" => vec![2, 2, 2],
                "2b" => vec![3, 3],
                "3a" => vec![3, 1],
                "3b" => vec![3, 2],
                "3c" => vec![2, 3],
                _ => return None,
            };
            let key = zone_index.to_string();
            let mut grid = Grid::new(seed, &key, zone_index, zone_index, heights, None);
            let last = grid.heights.len() - 1;
            for x in 0..=last {
                for y in 0..grid.heights[x] {
                    let mut rng = Rng::new(seed, &format!("sami|portal|{zone_id}|{x}|{y}"));
                    let ty = match (layout, x) {
                        ("2b", _) => BATTLE_SHOP,
                        ("2a" | "2c", _) => [INCIDENT, REST, SACRIFICE][rng.below(3)],
                        ("3a", x) if x == last => WISH,
                        (id, x) if id.starts_with('3') || x == 0 => [BATTLE_NORMAL, BATTLE_ELITE][rng.below(2)],
                        (_, x) if x == last => [INCIDENT, ENTERTAINMENT][rng.below(2)],
                        _ => [BATTLE_NORMAL, INCIDENT, REST, EXPEDITION][rng.below(4)],
                    };
                    grid.set_type(x, y, ty);
                    if let Some(stage) = portal_stage(detail, floor, ty, seed, zone_index, &format!("{x}:{y}"), pool_config) {
                        grid.set_stage(x, y, stage);
                    }
                    if x > 0 {
                        grid.mask_node(x, y, hidden_kind_of(ty));
                    } else {
                        grid.set_visibility(x, y, 0);
                    }
                    if x == last {
                        grid.set_zone_end(x, y);
                    }
                }
            }
            grid.build_edges(false, Vertical::None, &FloorConfig::default());
            return Some(project_sami_portal(grid, zone_id));
        }
    };
    let key = zone_index.to_string();
    let mut grid = Grid::new(seed, &key, zone_index, zone_index, heights, None);
    match zone_id {
        "zone_s_3_1a_1" => {
            for (x, y, ty) in [(0, 0, BATTLE_ELITE), (0, 1, BATTLE_NORMAL)] {
                grid.set_type(x, y, ty);
                if let Some(stage) = portal_stage(
                    detail,
                    floor,
                    ty,
                    seed,
                    zone_index,
                    &format!("{x}:{y}"),
                    pool_config,
                ) {
                    grid.set_stage(x, y, stage);
                }
            }

            let mut type_rng = Rng::new(seed, &format!("portal|types|{zone_index}"));
            let node_100 = if type_rng.below(2) == 0 {
                EXPEDITION
            } else {
                BATTLE_ELITE
            };
            let node_101 = if type_rng.below(2) == 0 {
                EXPEDITION
            } else {
                BATTLE_NORMAL
            };
            for (y, ty) in [(0, node_100), (1, node_101), (2, BATTLE_ELITE)] {
                grid.set_type(1, y, ty);
                if let Some(stage) = portal_stage(
                    detail,
                    floor,
                    ty,
                    seed,
                    zone_index,
                    &format!("1:{y}"),
                    pool_config,
                ) {
                    grid.set_stage(1, y, stage);
                }
                grid.mask_node(1, y, 2);
                grid.set_zone_end(1, y);
            }
            grid.add_edge(0, 0, 1, 0, false);
            grid.add_edge(0, 0, 1, 1, false);
            grid.add_edge(0, 1, 1, 2, false);
        }
        "zone_s_2_2a_2" => {
            grid.set_type(0, 0, INCIDENT);
            grid.set_type(0, 1, REST);
            for y in 0..2 {
                grid.set_type(1, y, INCIDENT);
                grid.mask_node(1, y, 1);
                grid.set_type(2, y, REST);
                grid.mask_node(2, y, 1);
                grid.set_zone_end(2, y);
                grid.add_edge(0, y, 1, y, false);
                grid.add_edge(1, y, 2, y, false);
            }
        }
        _ => return None,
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
        grid.key = zone_index.to_string();
        grid.index = zone_index;
        return Some(grid.into_zone_with_id(zone_id));
    }
    const NORMAL: i64 = 16;
    const SHOP: i64 = 8;
    const BATTLE: i64 = 1;
    const ELITE: i64 = 2;
    const DUEL: i64 = 262_144;
    const INCIDENT: i64 = 32;
    const WISH: i64 = 512;
    const STORY: i64 = 32_768;
    const BOSS: i64 = 4;
    let layouts: &[&[&[i64]]] = &[
        &[&[NORMAL], &[SHOP], &[BATTLE, BATTLE], &[INCIDENT]],
        &[&[DUEL], &[WISH, WISH], &[ELITE]],
        &[&[BATTLE, BATTLE], &[WISH], &[ELITE]],
        &[&[BATTLE], &[WISH], &[ELITE]],
        &[&[ELITE, ELITE], &[STORY, STORY], &[BOSS]],
        &[&[INCIDENT], &[INCIDENT], &[INCIDENT], &[STORY]],
    ];
    let layout = *layouts.get(layout_index)?;
    let heights = layout.iter().map(|column| column.len()).collect::<Vec<_>>();
    let mut grid = Grid::new(
        seed,
        &zone_index.to_string(),
        zone_index,
        zone_index,
        heights,
        None,
    );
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
                &BATTLE => &normal,
                &ELITE => &elite,
                &DUEL => &duel,
                &BOSS => &boss,
                _ => continue,
            };
            if *ty == BOSS {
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
    for x in 0..layout.len().saturating_sub(1) {
        for y in 0..layout[x].len() {
            for next_y in 0..layout[x + 1].len() {
                grid.add_edge(x, y, x + 1, next_y, false);
            }
        }
    }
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

/// 对已生成地图中的战斗关卡池应用每局配置。
///
/// 地图生成器的主题布局与关卡槽位规则保持内置实现；只有配置了对应 stage 池时，
/// 才替换内容包候选中的抽样结果。这样不会改变未配置主题的旧字节结果。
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
        let public_type = node.get("type").and_then(Value::as_i64).unwrap_or(0);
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

/// 同列纵向边策略。
enum Vertical {
    /// 无纵向边（rogue_1/4/5）。
    None,
    /// 从指定列起每对相邻 y 加双向 key 边（rogue_3 从 x=1 起）。
    From(usize),
    /// 概率加双向 key 边（rogue_2）。
    Chance(f64),
    /// 从指定列起按概率加双向 key 边（第 2..7 层：参考实现只在 x!=0 铺竖直边）。
    ChanceFrom(usize, f64),
}

/// 规则网格：列高 + 每列节点类型/关卡/可见性/终点标记 + 出边。
struct Grid {
    seed: u64,
    /// map.zones 的键（第 1 层恒为 "1"；第 >=2 层为层号字符串；rogue_6 为 1000+zone-1）。
    key: String,
    /// 区域索引，用于 zone.id 与 RNG 键（第 1 层恒为 1，输出因此与切片 175 逐字节一致）。
    zone: i64,
    index: i64,
    zone_type: Option<i64>,
    variation: Vec<String>,
    heights: Vec<usize>,
    types: Vec<Vec<i64>>,
    stages: Vec<Vec<Option<String>>>,
    /// 迷雾主题的服务端真相：公开节点被覆盖成 UNKNOWN 前的真实类型（不进 wire）。
    real_types: Vec<Vec<i64>>,
    /// 迷雾主题的服务端真相：隐藏战斗节点在生成时预分配的关卡，供 finishBattleReward 拷贝。
    real_stages: Vec<Vec<Option<String>>>,
    visibility: Vec<Vec<Option<i64>>>,
    zone_end: Vec<Vec<bool>>,
    next: Vec<Vec<Vec<(usize, usize, bool)>>>,
}

impl Grid {
    fn new(
        seed: u64,
        key: &str,
        zone: i64,
        index: i64,
        heights: Vec<usize>,
        zone_type: Option<i64>,
    ) -> Self {
        let types = heights.iter().map(|h| vec![INCIDENT; *h]).collect();
        let stages = heights.iter().map(|h| vec![None; *h]).collect();
        let real_types = heights.iter().map(|h| vec![INCIDENT; *h]).collect();
        let real_stages = heights.iter().map(|h| vec![None; *h]).collect();
        let visibility = heights.iter().map(|h| vec![None; *h]).collect();
        let zone_end = heights.iter().map(|h| vec![false; *h]).collect();
        let next = heights.iter().map(|h| vec![Vec::new(); *h]).collect();
        Self {
            seed,
            key: key.to_string(),
            zone,
            index,
            zone_type,
            variation: Vec::new(),
            heights,
            types,
            stages,
            real_types,
            real_stages,
            visibility,
            zone_end,
            next,
        }
    }

    fn set_type(&mut self, x: usize, y: usize, ty: i64) {
        self.types[x][y] = ty;
        self.real_types[x][y] = ty;
    }

    fn set_stage(&mut self, x: usize, y: usize, stage: String) {
        self.stages[x][y] = Some(stage.clone());
        self.real_stages[x][y] = Some(stage);
    }

    /// 把公开节点改写成迷雾态：type=256 + visibility，公开 stage 清空；
    /// 真实 type/stage 保留在 shadow（real_types/real_stages），由 dnExt 真相驱动揭示。
    fn mask_node(&mut self, x: usize, y: usize, hidden_kind: i64) {
        self.types[x][y] = UNKNOWN;
        self.stages[x][y] = None;
        self.visibility[x][y] = Some(hidden_kind);
    }

    /// 服务端真相（shadow）：{"nodes":{<index>:{"type":..[,"stage":..]}}}。
    fn truth(&self) -> Value {
        let mut nodes = Map::new();
        for x in 0..self.heights.len() {
            for y in 0..self.heights[x] {
                let mut node = Map::new();
                node.insert("type".into(), json!(self.real_types[x][y]));
                if let Some(stage) = &self.real_stages[x][y] {
                    node.insert("stage".into(), json!(stage));
                }
                nodes.insert(format!("{}", x * 100 + y), Value::Object(node));
            }
        }
        json!({ "nodes": Value::Object(nodes) })
    }

    fn set_visibility(&mut self, x: usize, y: usize, value: i64) {
        self.visibility[x][y] = Some(value);
    }

    fn set_zone_end(&mut self, x: usize, y: usize) {
        self.zone_end[x][y] = true;
    }

    fn add_edge(&mut self, x: usize, y: usize, tx: usize, ty: usize, key: bool) {
        for edge in self.next[x][y].iter_mut() {
            if edge.0 == tx && edge.1 == ty {
                if key {
                    edge.2 = true;
                }
                return;
            }
        }
        self.next[x][y].push((tx, ty, key));
    }

    /// 跨列边 + 同列纵向边。full=true 时逐列全连（rogue_4/5 的参考实现语义）。
    fn build_edges(&mut self, full: bool, vertical: Vertical, rules: &FloorConfig) {
        let full = full && rules.forward_edge_percent.is_none();
        let forward = rules.forward_edge_percent.map_or(0.5, percent);
        let vertical = match (vertical, rules.vertical_edge_percent) {
            (Vertical::Chance(_), Some(p)) => Vertical::Chance(percent(p)),
            (Vertical::ChanceFrom(start, _) | Vertical::From(start), Some(p)) => {
                Vertical::ChanceFrom(start, percent(p))
            }
            (vertical, _) => vertical,
        };
        for x in 0..self.heights.len().saturating_sub(1) {
            let cur = self.heights[x];
            let nxt = self.heights[x + 1];
            for y in 0..cur {
                if full {
                    for ty in 0..nxt {
                        self.add_edge(x, y, x + 1, ty, false);
                    }
                    continue;
                }
                let mut rng = Rng::new(
                    self.seed,
                    &format!("map|edge|{}|{}|{x}|{y}", self.key, self.zone),
                );
                let take = if nxt >= 2 && rng.chance(forward) {
                    2
                } else {
                    1
                };
                let mut cand: Vec<usize> = (0..nxt).collect();
                cand.sort_by_key(|&ty| (y.abs_diff(ty), ty));
                for &ty in cand.iter().take(take) {
                    self.add_edge(x, y, x + 1, ty, false);
                }
            }
            // 连通性兜底：下一列每个节点至少一条入边。
            for ty in 0..nxt {
                let covered = (0..cur).any(|y| {
                    self.next[x][y]
                        .iter()
                        .any(|&(tx, tty, _)| tx == x + 1 && tty == ty)
                });
                if covered {
                    continue;
                }
                let y = (0..cur).min_by_key(|&y| (y.abs_diff(ty), y)).unwrap_or(0);
                self.add_edge(x, y, x + 1, ty, false);
            }
        }
        match vertical {
            Vertical::None => {}
            Vertical::From(start) => {
                for x in start..self.heights.len() {
                    for y in 0..self.heights[x].saturating_sub(1) {
                        self.add_edge(x, y, x, y + 1, true);
                        self.add_edge(x, y + 1, x, y, true);
                    }
                }
            }
            Vertical::Chance(p) => {
                for x in 0..self.heights.len() {
                    for y in 0..self.heights[x].saturating_sub(1) {
                        let mut rng =
                            Rng::new(self.seed, &format!("map|vert|{}|{x}|{y}", self.key));
                        if rng.chance(p) {
                            self.add_edge(x, y, x, y + 1, true);
                            self.add_edge(x, y + 1, x, y, true);
                        }
                    }
                }
            }
            Vertical::ChanceFrom(start, p) => {
                for x in start..self.heights.len() {
                    for y in 0..self.heights[x].saturating_sub(1) {
                        let mut rng =
                            Rng::new(self.seed, &format!("map|vert|{}|{x}|{y}", self.key));
                        if rng.chance(p) {
                            self.add_edge(x, y, x, y + 1, true);
                            self.add_edge(x, y + 1, x, y, true);
                        }
                    }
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
        for x in 0..self.heights.len() {
            for y in 0..self.heights[x] {
                let index = format!("{}", x * 100 + y);
                // 终点节点不写任何出边（抓包 rogue_1 500 / rogue_2 400 / rogue_3 300,301 的 next 均为空，
                // 即使同列还有另一个终点也不保留纵向边）。
                let mut next = if self.zone_end[x][y] {
                    Vec::new()
                } else {
                    self.next[x][y].clone()
                };
                next.sort_by_key(|&(tx, ty, _)| (tx, ty));
                let next_json: Vec<Value> = next
                    .into_iter()
                    .map(|(tx, ty, key)| {
                        if key {
                            json!({ "x": tx, "y": ty, "key": true })
                        } else {
                            json!({ "x": tx, "y": ty })
                        }
                    })
                    .collect();
                let mut node = Map::new();
                node.insert("index".into(), json!(index));
                node.insert("pos".into(), json!({ "x": x, "y": y }));
                node.insert("next".into(), Value::Array(next_json));
                node.insert("type".into(), json!(self.types[x][y]));
                if let Some(stage) = &self.stages[x][y] {
                    node.insert("stage".into(), json!(stage));
                }
                if let Some(visibility) = self.visibility[x][y] {
                    node.insert("visibility".into(), json!(visibility));
                }
                if self.zone_end[x][y] {
                    node.insert("zone_end".into(), json!(true));
                }
                nodes.insert(index, Value::Object(node));
            }
        }
        let mut zone = Map::new();
        zone.insert("id".into(), json!(zone_id));
        zone.insert("index".into(), json!(self.index));
        zone.insert("nodes".into(), Value::Object(nodes));
        zone.insert("variation".into(), json!(self.variation));
        if let Some(ty) = self.zone_type {
            zone.insert("type".into(), json!(ty));
        }
        let mut zones = Map::new();
        zones.insert(self.key.clone(), Value::Object(zone));
        json!({ "zones": zones })
    }
}

/// 内容包 Stages 的 Key 向量按前缀过滤（保持内容包顺序，禁止排序）。
fn stage_pool(detail: &Record<'_>, prefix: &str) -> Vec<String> {
    let mut out = Vec::new();
    let Some(list) = detail.list("Stages") else {
        return out;
    };
    for i in 0..list.len() {
        let Some(entry) = list.table(i) else { continue };
        let Some(key) = entry.str("Key") else {
            continue;
        };
        if key.starts_with(prefix) {
            out.push(key.to_string());
        }
    }
    out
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

/// rogue_2：5 列 7/9 节点；x0 起点战斗，x4 BATTLE_SHOP 终点；variation 局多 1 条跨列 key 边。
fn grid_rogue2(detail: &Record<'_>, seed: u64, rules: &FloorConfig) -> Grid {
    let mut rng = Rng::new(seed, "map|y_size|rogue_2|1|2");
    let x2 = if rng.chance(0.5) { 3 } else { 1 };
    let mut grid = Grid::new(seed, "1", 1, 1, vec![1, 2, x2, 2, 1], None);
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
        for y in 0..grid.heights[x] {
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
    grid.build_edges(false, Vertical::Chance(0.3), rules);
    if !grid.variation.is_empty() {
        let mut rng = Rng::new(seed, "map|variation_edge|rogue_2|1");
        let ty = rng.below(grid.heights[1]);
        grid.add_edge(0, 0, 1, ty, true);
        // 覆盖边密度时，幻觉的锁路不能吃掉入口最后一条免费出边。
        if rules.forward_edge_percent.is_some() && grid.next[0][0].iter().all(|edge| edge.2) {
            grid.add_edge(0, 0, 1, 1 - ty, false);
        }
    }
    grid
}

/// rogue_3：4 列 9/10 节点；x0 两个起点战斗（关卡不同），x3 两个 BATTLE_SHOP 终点；
/// 非起点列按迷雾规则下发 type=256 + visibility。
fn grid_rogue3(detail: &Record<'_>, seed: u64, rules: &FloorConfig) -> Grid {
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
    let mut grid = Grid::new(seed, "1", 1, 1, vec![2, h1, h2, 2], None);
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
        for y in 0..grid.heights[x] {
            let mut rng = Rng::new(seed, &format!("map|node_type|rogue_3|1|{x}|{y}"));
            let ty = pick_weighted(&mut rng, column_weights("rogue_3", 1), rules);
            grid.set_type(x, y, ty);
        }
    }
    grid.set_type(3, 0, BATTLE_SHOP);
    grid.set_type(3, 1, BATTLE_SHOP);
    grid.build_edges(false, Vertical::From(1), rules);
    // 隐藏战斗节点的关卡在生成时预分配（shadow）：finishBattleReward 只做拷贝，
    // WAL 重放（无 now）不产生 RNG。
    for x in 1..=2 {
        for y in 0..grid.heights[x] {
            list_assign_battle_stage(&mut grid, detail, "rogue_3", 1, seed, x, y);
        }
    }
    for x in 0..grid.heights.len() {
        for y in 0..grid.heights[x] {
            if x == 0 {
                grid.set_visibility(x, y, 0);
                continue;
            }
            let hidden_kind = hidden_kind_of(grid.real_types[x][y]);
            grid.mask_node(x, y, hidden_kind);
        }
    }
    grid.set_zone_end(3, 0);
    grid.set_zone_end(3, 1);
    grid
}

/// 按节点自身真实类型补 stage（战斗节点由 assign_battle_stage 决定关卡池）。
fn list_assign_battle_stage(
    grid: &mut Grid,
    detail: &Record<'_>,
    theme: &str,
    zone: i64,
    seed: u64,
    x: usize,
    y: usize,
) {
    let ty = grid.real_types[x][y];
    assign_battle_stage(grid, detail, theme, zone, seed, x, y, ty);
}

/// 迷雾态 visibility 枚举：战斗位（NORMAL/ELITE/BOSS）=2，其余=1。
fn hidden_kind_of(ty: i64) -> i64 {
    if ty & 0b111 != 0 { 2 } else { 1 }
}

/// 第Ⅰ层两条战斗入口、两列可选路线、末列诡意行商。
fn grid_rogue4(detail: &Record<'_>, seed: u64, rules: &FloorConfig) -> Grid {
    let mut rng = Rng::new(seed, "map|rogue4|first-floor");
    let heights = vec![2, 2 + rng.below(2), 2 + rng.below(2), 1];
    let mut grid = Grid::new(seed, "1", 1, 1, heights.clone(), None);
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
    grid.set_zone_end(3, 0);
    grid.build_edges(false, Vertical::ChanceFrom(1, 0.5), rules);
    grid
}

// ===========================================================================
// 第 2..7 层（切片 180）
//
// 证据与置信度：
// - rogue_2/rogue_3 的列数、每列节点数、层尾类型与节点类型集合有官方抓包
//   （tmp/movescene/pairs.json，51 份全量 zones 快照：rogue_2 zone_2..5/7、rogue_3 zone_2..5）；
// - rogue_4 取参考实现 sarkaz-layout.ts:69-177（PRTS「区域」表），无官方抓包；
//
// 与参考实现的已知偏差（见 tmp/s180/NOTES.md）：
// - 节点 index 仍为 x*100+y；参考实现第 1 层之外的「同列不连续 y（分支间隔）」不模拟；
// - 层尾 BOSS 不参与层内类型权重（参考实现给 BOSS 权重 10，但抓包 rogue_2 zone_2..5 共 11 份
//   样本里没有层中 BOSS，故按抓包剔除）；
// - rogue_2/rogue_3/rogue_4 的 edition/relic 改写（结局首领、zoneRefresh、unlock_node）
//   不改写节点类型，留给 rlv2.rs 的后续切片；
// ===========================================================================

/// 主题序号字符串："rogue_2" -> "2"。
fn theme_number(theme: &str) -> &str {
    theme.strip_prefix("rogue_").unwrap_or(theme)
}

/// 按 (theme, zone, 列号) 键控生成每列节点数，可覆盖层尾前列高。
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

/// 内容包 Stages 中第一个匹配前缀的关卡（保持内容包顺序）。
fn first_stage(detail: &Record<'_>, prefix: &str) -> Option<String> {
    stage_pool(detail, prefix).into_iter().next()
}

/// 给一个已定类型的节点补 stage（仅 BATTLE_NORMAL/BATTLE_ELITE；BOSS 由层尾函数补）。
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

/// rogue_2 的商店打劫关卡：前四层前用 `ro2_ev_4`，第 4 层起用 `ro2_ev_5`。
///
/// 官方 `rlv2_shopBattleStart` 抓包确认 zone3 的商店节点 stage=`ro2_ev_4`；
/// PRTS 商店战斗条目确认第 4 层起切换为 `ro2_ev_5`（`ISW-NO 死箱/活木`）。
/// 内容包没有把两个关卡挂到地图节点上，因此生成期按层数补齐；其它主题的
/// 商店打劫关卡不在本切片猜测，保留节点已有 stage。
fn assign_shop_stage(
    grid: &mut Grid,
    detail: &Record<'_>,
    theme: &str,
    zone: i64,
    x: usize,
    y: usize,
) {
    if theme != "rogue_2" {
        return;
    }
    let stage = if zone < 4 { "ro2_ev_4" } else { "ro2_ev_5" };
    if first_stage(detail, stage).is_some() {
        grid.set_stage(x, y, stage.to_string());
    }
}

/// 填充中间列（0..len-1）的类型与战斗关卡。
fn fill_mid_columns(
    grid: &mut Grid,
    detail: &Record<'_>,
    theme: &str,
    zone: i64,
    seed: u64,
    rules: &FloorConfig,
) {
    let weights = column_weights(theme, zone);
    let columns = grid.heights.len().saturating_sub(1);
    for x in 0..columns {
        for y in 0..grid.heights[x] {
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

/// 布置层尾列（最后一列）：类型 + zone_end + BOSS 关卡。
fn fill_tail(grid: &mut Grid, detail: &Record<'_>, theme: &str, zone: i64, tail: &[i64]) {
    let last = grid.heights.len() - 1;
    let n = theme_number(theme);
    let boss = first_stage(detail, &format!("ro{n}_b_{zone}"));
    for (y, &ty) in tail.iter().enumerate() {
        grid.set_type(last, y, ty);
        grid.set_zone_end(last, y);
        if ty == BATTLE_BOSS {
            if let Some(stage) = &boss {
                grid.set_stage(last, y, stage.clone());
            }
        }
    }
}

/// rogue_2 第 2..7 层：node-scenes.ts:178-226 排布 + 抓包层尾
/// （z2/z4 两颗得偿所愿、z3/z5 险路恶敌、隐藏层 z7 险路恶敌单点；z6 无抓包，按 z7 投影）。
fn grid_rogue2_zone(detail: &Record<'_>, zone: i64, seed: u64, rules: &FloorConfig, bonus_columns: usize) -> Grid {
    if zone == 6 {
        let mut grid = Grid::new(seed, "6", 6, 6, vec![1, 1, 1, 1], None);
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
    let mut grid = Grid::new(seed, &zone.to_string(), zone, zone, heights, None);
    fill_mid_columns(&mut grid, detail, "rogue_2", zone, seed, rules);
    fill_tail(&mut grid, detail, "rogue_2", zone, &tail);
    grid.build_edges(false, Vertical::ChanceFrom(1, 0.3), rules);
    grid
}

/// rogue_3 第 2..7 层：sami.ts:1072-1086 尺寸 + 抓包层尾（z2 两颗得偿所愿、z3/z5 险路恶敌、
/// z4 得偿所愿×2 + 诡意行商×1）。非起点列同第 1 层一样按迷雾下发 type=256 + visibility。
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
    let mut grid = Grid::new(seed, &zone.to_string(), zone, zone, heights, None);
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
    // 迷雾：起点列（x=0）真实可读，其余列一律 type=256 + visibility（战斗 2 / 非战斗 1），
    // 被遮蔽节点的关卡保存在迷雾真值中。
    for x in 0..grid.heights.len() {
        for y in 0..grid.heights[x] {
            if x == 0 {
                grid.set_visibility(x, y, 0);
                continue;
            }
            let hidden_kind = hidden_kind_of(grid.real_types[x][y]);
            grid.mask_node(x, y, hidden_kind);
        }
    }
    grid
}

// ---------------------------------------------------------------------------
// rogue_4（萨卡兹的无终奇语）：官方「区域」节点排布（sarkaz-layout.ts:69-177）
// ---------------------------------------------------------------------------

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

struct R4Column {
    rows: usize,
    types: Vec<i64>,
}

fn r4_col(rows: usize, types: &[i64]) -> R4Column {
    R4Column {
        rows,
        types: types.to_vec(),
    }
}

struct R4Layout {
    columns: Vec<R4Column>,
    max_branches: usize,
    forbidden: Vec<i64>,
    required: Vec<i64>,
    boss_stage: Option<&'static str>,
    /// 「前 N 列中战斗节点恰有 M 列」约束（zone_4）。
    battle_columns: Option<(usize, usize)>,
}

fn rogue4_layout(zone: i64) -> R4Layout {
    let any = || r4_col(2, &ANY4);
    let layout = match zone {
        2 => R4Layout {
            columns: vec![
                r4_col(1, &[STORY]),
                any(),
                any(),
                any(),
                r4_col(1, &[ALCHEMY]),
            ],
            max_branches: 3,
            forbidden: vec![DUEL, PORTAL],
            required: vec![],
            boss_stage: None,
            battle_columns: None,
        },
        3 => R4Layout {
            columns: vec![
                r4_col(3, &[BATTLE_NORMAL, INCIDENT]),
                any(),
                any(),
                any(),
                r4_col(1, &[ALCHEMY]),
                r4_col(1, &[BATTLE_BOSS]),
            ],
            max_branches: 4,
            forbidden: vec![],
            required: vec![SACRIFICE],
            boss_stage: None,
            battle_columns: None,
        },
        4 => R4Layout {
            columns: vec![
                r4_col(3, &[BATTLE_NORMAL, INCIDENT]),
                any(),
                any(),
                any(),
                r4_col(1, &[WISH]),
                r4_col(1, &[ALCHEMY]),
            ],
            max_branches: 4,
            forbidden: vec![],
            required: vec![],
            boss_stage: None,
            battle_columns: Some((4, 2)),
        },
        5 => R4Layout {
            columns: vec![
                r4_col(3, &[BATTLE_NORMAL, INCIDENT]),
                any(),
                any(),
                any(),
                any(),
                r4_col(1, &[ALCHEMY]),
                r4_col(1, &[STORY]),
                r4_col(1, &[BATTLE_BOSS]),
            ],
            max_branches: 4,
            forbidden: vec![],
            required: vec![DUEL],
            boss_stage: Some("ro4_b_4"),
            battle_columns: None,
        },
        6 => R4Layout {
            columns: vec![
                r4_col(1, &[BATTLE_SHOP]),
                r4_col(2, &[INCIDENT, REST, WISH, ENTERTAINMENT]),
                r4_col(2, &[BATTLE_NORMAL, BATTLE_ELITE]),
                r4_col(2, &[ALCHEMY]),
                r4_col(1, &[BATTLE_BOSS]),
            ],
            max_branches: 2,
            forbidden: vec![PORTAL],
            required: vec![],
            boss_stage: Some("ro4_b_6"),
            battle_columns: None,
        },
        7 => R4Layout {
            columns: vec![
                r4_col(1, &[BATTLE_SHOP]),
                r4_col(2, &[INCIDENT, REST, WISH, ENTERTAINMENT]),
                r4_col(2, &[BATTLE_NORMAL, BATTLE_ELITE]),
                r4_col(2, &[ALCHEMY]),
                r4_col(1, &[BATTLE_BOSS]),
            ],
            max_branches: 2,
            forbidden: vec![PORTAL],
            required: vec![],
            boss_stage: Some("ro4_b_7"),
            battle_columns: None,
        },
        _ => R4Layout {
            columns: vec![r4_col(1, &[BATTLE_BOSS])],
            max_branches: 1,
            forbidden: vec![],
            required: vec![],
            boss_stage: Some("ro4_b_8"),
            battle_columns: None,
        },
    };
    layout
}

/// rogue_4 第 2..8 层：按官方排布逐列铺类型，ANY 列随机（排除 forbidden）、required 补位、
/// zone_4 前四列战斗列恰 2、末列 BOSS 指定关卡；逐列全连（各主题下一列节点数 ≤ maxBranches）。
fn grid_rogue4_zone(detail: &Record<'_>, zone: i64, seed: u64, rules: &FloorConfig) -> Grid {
    grid_rogue4_zone_inner(detail, zone, seed, rules, false)
}

fn grid_rogue4_zone_inner(
    detail: &Record<'_>, zone: i64, seed: u64, rules: &FloorConfig, travel: bool,
) -> Grid {
    let mut layout = rogue4_layout(zone);
    if travel {
        layout.battle_columns = None;
        layout.forbidden.push(PORTAL);
    }
    let heights: Vec<usize> = layout.columns.iter().map(|c| c.rows).collect();
    let mut grid = Grid::new(seed, &zone.to_string(), zone, zone, heights, None);
    let normal = stage_pool(detail, &format!("ro4_n_{zone}_"));
    let elite = stage_pool(detail, &format!("ro4_e_{zone}_"));
    let mut duel = stage_pool(detail, "ro4_duel_");
    duel.retain(|id| id != "ro4_duel_b");
    let boss = layout
        .boss_stage
        .map(str::to_string)
        .or_else(|| {
            let mut rng = Rng::new(seed, "map|rogue4|mid-boss");
            let bosses = ["ro4_b_1", "ro4_b_2", "ro4_b_3"].map(str::to_owned);
            pick_stage(&mut rng, &bosses)
        });
    let mut required_left: Vec<i64> = layout
        .required
        .iter()
        .copied()
        .filter(|ty| !layout.forbidden.contains(ty))
        .collect();
    let mut normal_idx = 0usize;
    let mut elite_idx = 0usize;
    let battle_column = layout.battle_columns.map(|(within, _)| {
        let mut rng = Rng::new(seed, "map|rogue4|fourth-floor-battle-column");
        rng.below(within - 1) + 1
    });
    for (x, column) in layout.columns.iter().enumerate() {
        for y in 0..column.rows {
            let mut rng = Rng::new(seed, &format!("map|node_type|rogue_4|{zone}|{x}|{y}"));
            let mut ty = column.types[y % column.types.len()];
            // ANY 列：从该层可用类型里随机（排除禁区）。
            if column.types.len() > 1 && column.types == ANY4 {
                let pool: Vec<i64> = ANY4
                    .iter()
                    .copied()
                    .filter(|ty| !layout.forbidden.contains(ty))
                    .filter(|ty| {
                        battle_column.is_none_or(|battle| {
                            matches!(*ty, BATTLE_NORMAL | BATTLE_ELITE) == (x == battle)
                        })
                    })
                    .collect();
                ty = if pool.is_empty() {
                    INCIDENT
                } else {
                    pick_uniform(&mut rng, &pool, rules)
                };
            }
            // 必现类型：首个非战斗、非必现的位置强制补一个。
            if let Some(index) = required_left.iter().position(|required| *required == ty) {
                required_left.remove(index);
            } else if let Some(want) = required_left.first().copied()
                .filter(|_| x > 0 && column.types == ANY4) {
                ty = want;
                required_left.remove(0);
            }
            grid.set_type(x, y, ty);
            match ty {
                BATTLE_NORMAL => {
                    if !normal.is_empty() {
                        let stage = normal[normal_idx % normal.len()].clone();
                        grid.set_stage(x, y, stage);
                        normal_idx += 1;
                    }
                }
                BATTLE_ELITE => {
                    if !elite.is_empty() {
                        let stage = elite[elite_idx % elite.len()].clone();
                        grid.set_stage(x, y, stage);
                        elite_idx += 1;
                    }
                }
                DUEL => {
                    let mut rng = Rng::new(seed, &format!("map|duel_stage|rogue_4|{zone}|{x}|{y}"));
                    if let Some(stage) = pick_stage(&mut rng, &duel) {
                        grid.set_stage(x, y, stage);
                    }
                }
                BATTLE_BOSS => {
                    if let Some(stage) = &boss {
                        grid.set_stage(x, y, stage.clone());
                    }
                }
                _ => {}
            }
            if x + 1 == layout.columns.len() {
                grid.set_zone_end(x, y);
            }
        }
    }
    let vertical = if travel { Vertical::None } else { Vertical::ChanceFrom(1, 0.5) };
    grid.build_edges(false, vertical, rules);
    // 参考实现按 maxBranches 截断出边（sarkaz-layout.ts:315-325）；本排布各列节点数均 ≤
    // maxBranches，截断不改变结果，但保留该语义以防后续排布变更。
    if layout.max_branches > 0 {
        for x in 0..grid.next.len() {
            for y in 0..grid.next[x].len() {
                grid.next[x][y].truncate(layout.max_branches);
            }
        }
    }
    grid
}
