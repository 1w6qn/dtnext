//! 集成战略 V2（/rlv2/*）第 1 层地图生成（切片 175）。
//!
//! 证据优先级：
//! 1. 官服抓包 tmp/rlv2/zone1-captures.md（2023-07..2024-05，12 份 finishEvent）：zone_1 的
//!    map.zones 键为字符串 "1"、zone.index=1；节点 index 为字符串 x*100+y；生成时节点字段只有
//!    index/pos/next/type + 可选 stage/visibility/zone_end；zone 体只有 {id,index,nodes,variation}。
//!    rogue_6 无抓包，按参考实现投影成 "1000"/index=1000/type=0。
//! 2. 参考实现语义 tmp/rlv2/zone1-algorithm.md：六主题列数/类型权重/边规则/rogue_6 构造模板。
//! 3. 内容包 roguelike_topic_table：Stages 的 Key 向量顺序是关卡池的唯一权威来源（禁止排序）。
//!
//! 随机性只来自 (seed, 固定 key) 的 splitmix64 序列：同一 (theme,zone,seed) 逐字节相同，
//! WAL 重放用同一 now 派生的 seed 可复算；生成器不读系统熵、不读时钟。
//!
//! 已知偏差（抓包无法确定，详见 tmp/s177/NOTES.md）：
//! - rogue_4/5/6 无官方抓包，形状按参考实现；rogue_6 只实现 floor-1-single-exit 模板。
//! - rogue_3 迷雾统一按「起点列之外全部未探明」处理（抓包 res_1061 的 x1 已揭示取决于 module.vision，
//!   本切片不实现 vision 推进）。
//! - rogue_1 的幻觉 variation、rogue_6 的实托邦 variation 不生成；rogue_2 variation 局按抓包补
//!   1 条跨列 key 边（0→(1,y)），variation 取抓包出现的两个 id。
//! - 跨列 dy 允许大于 1（抓包规则），不是参考实现的「y-1/y/y+1」。

use dtnext_data::{Package, Record};
use serde_json::{json, Map, Value};

use crate::RuleError;

const RLV2_TABLE: &str = "roguelike_topic_table";
const RLV2_DETAILS: &str = "Details";

// 客户端 RoguelikeEventType 位标志（RoguelikeEventType.cs:9-79）。
const BATTLE_NORMAL: i64 = 1;
const BATTLE_ELITE: i64 = 2;
const SHOP: i64 = 8;
const INCIDENT: i64 = 32;
const TREASURE: i64 = 64;
const ENTERTAINMENT: i64 = 128;
const UNKNOWN: i64 = 256;
const WISH: i64 = 512;
const BATTLE_SHOP: i64 = 4096;
const PORTAL: i64 = 8192;
const VISIBLE_END: i64 = 8_388_608;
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

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn next_f64(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64) / 9_007_199_254_740_992.0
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

/// 生成第 1 层地图节：{"zones":{<key>:{id,index,nodes,variation[,type]}}}。
pub fn generate_zone(
    pkg: &Package,
    theme: &str,
    zone: i64,
    seed: u64,
) -> Result<Value, RuleError> {
    if zone != 1 {
        return Err(RuleError::bad_request("仅实现第 1 层"));
    }
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    match theme {
        "rogue_1" => Ok(grid_rogue1(&detail, seed).into_zone()),
        "rogue_2" => Ok(grid_rogue2(&detail, seed).into_zone()),
        "rogue_3" => Ok(grid_rogue3(&detail, seed).into_zone()),
        "rogue_4" => Ok(grid_rogue4(&detail, seed).into_zone()),
        "rogue_5" => Ok(grid_rogue5(&detail, seed).into_zone()),
        "rogue_6" => Ok(grid_rogue6(&detail, seed)),
        other => Err(RuleError::bad_request(format!("未知集成战略主题：{other}"))),
    }
}

/// 同列纵向边策略。
enum Vertical {
    /// 无纵向边（rogue_1/4/5）。
    None,
    /// 从指定列起每对相邻 y 加双向 key 边（rogue_3 从 x=1 起）。
    From(usize),
    /// 概率加双向 key 边（rogue_2）。
    Chance(f64),
}

/// 规则网格：列高 + 每列节点类型/关卡/可见性/终点标记 + 出边。
struct Grid {
    seed: u64,
    key: &'static str,
    index: i64,
    zone_type: Option<i64>,
    variation: Vec<String>,
    heights: Vec<usize>,
    types: Vec<Vec<i64>>,
    stages: Vec<Vec<Option<String>>>,
    visibility: Vec<Vec<Option<i64>>>,
    zone_end: Vec<Vec<bool>>,
    next: Vec<Vec<Vec<(usize, usize, bool)>>>,
}

impl Grid {
    fn new(
        seed: u64,
        key: &'static str,
        index: i64,
        heights: Vec<usize>,
        zone_type: Option<i64>,
    ) -> Self {
        let types = heights.iter().map(|h| vec![INCIDENT; *h]).collect();
        let stages = heights.iter().map(|h| vec![None; *h]).collect();
        let visibility = heights.iter().map(|h| vec![None; *h]).collect();
        let zone_end = heights.iter().map(|h| vec![false; *h]).collect();
        let next = heights.iter().map(|h| vec![Vec::new(); *h]).collect();
        Self {
            seed,
            key,
            index,
            zone_type,
            variation: Vec::new(),
            heights,
            types,
            stages,
            visibility,
            zone_end,
            next,
        }
    }

    fn set_type(&mut self, x: usize, y: usize, ty: i64) {
        self.types[x][y] = ty;
    }

    fn set_stage(&mut self, x: usize, y: usize, stage: String) {
        self.stages[x][y] = Some(stage);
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
    fn build_edges(&mut self, full: bool, vertical: Vertical) {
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
                let mut rng = Rng::new(self.seed, &format!("map|edge|{}|1|{x}|{y}", self.key));
                let take = if nxt >= 2 && rng.chance(0.5) { 2 } else { 1 };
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
                let y = (0..cur)
                    .min_by_key(|&y| (y.abs_diff(ty), y))
                    .unwrap_or(0);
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
        }
    }

    fn into_zone(self) -> Value {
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
        zone.insert("id".into(), json!("zone_1"));
        zone.insert("index".into(), json!(self.index));
        zone.insert("nodes".into(), Value::Object(nodes));
        zone.insert("variation".into(), json!(self.variation));
        if let Some(ty) = self.zone_type {
            zone.insert("type".into(), json!(ty));
        }
        let mut zones = Map::new();
        zones.insert(self.key.to_string(), Value::Object(zone));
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
        let Some(key) = entry.str("Key") else { continue };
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

fn pick_weighted(rng: &mut Rng, table: &[(i64, i64)]) -> i64 {
    let total: i64 = table.iter().map(|(_, weight)| *weight).sum();
    if total <= 0 {
        return table.first().map(|(ty, _)| *ty).unwrap_or(INCIDENT);
    }
    let mut roll = rng.next_f64() * total as f64;
    for (ty, weight) in table {
        roll -= *weight as f64;
        if roll < 0.0 {
            return *ty;
        }
    }
    table.last().map(|(ty, _)| *ty).unwrap_or(INCIDENT)
}

/// rogue_1：6 列 13 节点；x0 起点战斗，x5 SHOP 终点。
fn grid_rogue1(detail: &Record<'_>, seed: u64) -> Grid {
    let mut grid = Grid::new(seed, "1", 1, vec![1, 3, 1, 4, 3, 1], None);
    // 抓包 res_2087 唯一样本：variation 恒 ["variation_1"]（幻觉层）。
    grid.variation = vec![String::from("variation_1")];
    let normal = stage_pool(detail, "ro1_n_1_");
    let mut rng = Rng::new(seed, "map|normal_stage|rogue_1|1|0|0");
    grid.set_type(0, 0, BATTLE_NORMAL);
    if let Some(stage) = pick_stage(&mut rng, &normal) {
        grid.set_stage(0, 0, stage);
    }
    for x in 1..=4 {
        for y in 0..grid.heights[x] {
            let mut rng = Rng::new(
                seed,
                &format!("map|node_type|rogue_1|1|{x}|{y}"),
            );
            let ty = pick_weighted(
                &mut rng,
                &[
                    (BATTLE_NORMAL, 60),
                    (BATTLE_ELITE, 15),
                    (INCIDENT, 20),
                    (TREASURE, 20),
                ],
            );
            grid.set_type(x, y, ty);
        }
    }
    grid.set_type(5, 0, SHOP);
    grid.set_zone_end(5, 0);
    grid.build_edges(false, Vertical::None);
    grid
}

/// rogue_2：5 列 7/9 节点；x0 起点战斗，x4 BATTLE_SHOP 终点；variation 局多 1 条跨列 key 边。
fn grid_rogue2(detail: &Record<'_>, seed: u64) -> Grid {
    let mut rng = Rng::new(seed, "map|y_size|rogue_2|1|2");
    let x2 = if rng.chance(0.5) { 3 } else { 1 };
    let mut grid = Grid::new(seed, "1", 1, vec![1, 2, x2, 2, 1], None);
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
            let mut rng = Rng::new(
                seed,
                &format!("map|node_type|rogue_2|1|{x}|{y}"),
            );
            let mut table = vec![
                (BATTLE_NORMAL, 60),
                (BATTLE_ELITE, 15),
                (INCIDENT, 20),
                (WISH, 20),
            ];
            if !shop_used {
                table.push((BATTLE_SHOP, 10));
            }
            let ty = pick_weighted(&mut rng, &table);
            if ty == BATTLE_SHOP {
                shop_used = true;
            }
            grid.set_type(x, y, ty);
        }
    }
    grid.set_type(4, 0, BATTLE_SHOP);
    grid.set_zone_end(4, 0);
    grid.build_edges(false, Vertical::Chance(0.3));
    if !grid.variation.is_empty() {
        let mut rng = Rng::new(seed, "map|variation_edge|rogue_2|1");
        let ty = rng.below(grid.heights[1]);
        grid.add_edge(0, 0, 1, ty, true);
    }
    grid
}

/// rogue_3：4 列 9/10 节点；x0 两个起点战斗（关卡不同），x3 两个 BATTLE_SHOP 终点；
/// 非起点列按迷雾规则下发 type=256 + visibility。
fn grid_rogue3(detail: &Record<'_>, seed: u64) -> Grid {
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
    let mut grid = Grid::new(seed, "1", 1, vec![2, h1, h2, 2], None);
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
            let mut rng = Rng::new(
                seed,
                &format!("map|node_type|rogue_3|1|{x}|{y}"),
            );
            let ty = pick_weighted(
                &mut rng,
                &[
                    (BATTLE_NORMAL, 60),
                    (BATTLE_ELITE, 15),
                    (INCIDENT, 20),
                    (ENTERTAINMENT, 10),
                ],
            );
            grid.set_type(x, y, ty);
        }
    }
    grid.set_type(3, 0, BATTLE_SHOP);
    grid.set_type(3, 1, BATTLE_SHOP);
    grid.build_edges(false, Vertical::From(1));
    for x in 0..grid.heights.len() {
        for y in 0..grid.heights[x] {
            let raw = grid.types[x][y];
            if x == 0 {
                grid.set_visibility(x, y, 0);
                continue;
            }
            let hidden_kind = if raw == BATTLE_NORMAL || raw == BATTLE_ELITE {
                2
            } else {
                1
            };
            grid.set_type(x, y, UNKNOWN);
            grid.set_visibility(x, y, hidden_kind);
        }
    }
    grid.set_zone_end(3, 0);
    grid.set_zone_end(3, 1);
    grid
}

/// rogue_4：萨卡兹固定布局 2/2/2/1，无 zone_end（照参考实现）。
fn grid_rogue4(detail: &Record<'_>, seed: u64) -> Grid {
    let mut grid = Grid::new(seed, "1", 1, vec![2, 2, 2, 1], None);
    let normal = stage_pool(detail, "ro4_n_1_");
    let layout: [[i64; 2]; 3] = [
        [BATTLE_NORMAL, BATTLE_NORMAL],
        [BATTLE_NORMAL, INCIDENT],
        [BATTLE_NORMAL, INCIDENT],
    ];
    for x in 0..3 {
        for y in 0..2 {
            grid.set_type(x, y, layout[x][y]);
        }
    }
    grid.set_type(3, 0, SHOP);
    // 参考实现：本层 4 个 BATTLE_NORMAL 按列序依次取 ro4_n_1_1..4（第 5 个不用）。
    let mut stage_idx = 0usize;
    for x in 0..3 {
        for y in 0..2 {
            if grid.types[x][y] != BATTLE_NORMAL {
                continue;
            }
            if let Some(stage) = normal.get(stage_idx) {
                grid.set_stage(x, y, stage.clone());
            }
            stage_idx += 1;
        }
    }
    grid.build_edges(true, Vertical::None);
    grid
}

/// rogue_5：岁界园 F1 硬编码 2/3/3/1；x3 PORTAL 终点。
fn grid_rogue5(detail: &Record<'_>, seed: u64) -> Grid {
    let mut grid = Grid::new(seed, "1", 1, vec![2, 3, 3, 1], None);
    let normal = stage_pool(detail, "ro5_n_1_");
    grid.set_type(0, 0, BATTLE_NORMAL);
    grid.set_type(0, 1, BATTLE_NORMAL);
    grid.set_type(1, 0, BATTLE_NORMAL);
    grid.set_type(1, 1, INCIDENT);
    grid.set_type(1, 2, WISH);
    for y in 0..3 {
        grid.set_type(2, y, SHOP);
    }
    grid.set_type(3, 0, PORTAL);
    // 参考实现：3 个 BATTLE_NORMAL 按列序依次取 ro5_n_1_1..3。
    let mut stage_idx = 0usize;
    for x in 0..2 {
        for y in 0..grid.heights[x] {
            if grid.types[x][y] != BATTLE_NORMAL {
                continue;
            }
            if let Some(stage) = normal.get(stage_idx) {
                grid.set_stage(x, y, stage.clone());
            }
            stage_idx += 1;
        }
    }
    grid.build_edges(true, Vertical::None);
    grid.set_zone_end(3, 0);
    grid
}

// ---------------------------------------------------------------------------
// rogue_6（黑流树海）GRID_ZONE：层 1 single-exit 模板
// ---------------------------------------------------------------------------

/// 模板 floor-1-single-exit（blackstream-data.ts:82-267）：11 个占位格 / 11 条边。
const ROGUE6_F1_SINGLE: [(usize, usize); 11] = [
    (0, 1),
    (1, 0),
    (1, 1),
    (1, 2),
    (2, 0),
    (2, 1),
    (2, 2),
    (3, 0),
    (3, 1),
    (3, 2),
    (4, 1),
];
const ROGUE6_F1_START: (usize, usize) = (1, 1);
const ROGUE6_F1_TERMINAL: (usize, usize) = (4, 1);
const ROGUE6_F1_FIXED: (usize, usize) = (3, 1);
const ROGUE6_F1_EDGES: [((usize, usize), (usize, usize)); 11] = [
    ((0, 1), (1, 1)),
    ((1, 0), (1, 1)),
    ((1, 0), (2, 0)),
    ((1, 1), (1, 2)),
    ((1, 1), (2, 1)),
    ((1, 2), (2, 2)),
    ((2, 0), (3, 0)),
    ((2, 2), (3, 2)),
    ((3, 0), (3, 1)),
    ((3, 1), (3, 2)),
    ((3, 1), (4, 1)),
];

struct Rogue6Node {
    ty: i64,
    stage: Option<String>,
    visibility: i64,
    zone_end: bool,
    next: Vec<(usize, usize)>,
}

fn node_id(x: usize, y: usize) -> String {
    format!("{}", x * 100 + y)
}

fn pick_rogue6_type(d: usize, counts: &mut std::collections::BTreeMap<i64, i64>, seed: u64, key: &str) -> i64 {
    let candidates: Vec<i64> = if d == 1 {
        vec![BATTLE_NORMAL]
    } else if (2..=4).contains(&d) {
        vec![
            BATTLE_NORMAL,
            BATTLE_ELITE,
            INCIDENT,
            WISH,
            SHOP,
            EMPTY_GLADE,
        ]
    } else {
        vec![INCIDENT, WISH]
    };
    let limits = [
        (EMPTY_GLADE, 3),
        (SHOP, 2),
        (BATTLE_NORMAL, 5),
        (BATTLE_ELITE, 1),
        (INCIDENT, 2),
        (WISH, 1),
    ];
    let under: Vec<i64> = candidates
        .iter()
        .copied()
        .filter(|ty| {
            limits
                .iter()
                .find(|(limit_ty, _)| limit_ty == ty)
                .map_or(true, |(_, max)| counts.get(ty).copied().unwrap_or(0) < *max)
        })
        .collect();
    let pool = if under.is_empty() { &candidates } else { &under };
    let mut rng = Rng::new(seed, key);
    let ty = pool[rng.below(pool.len())];
    *counts.entry(ty).or_insert(0) += 1;
    ty
}

fn grid_rogue6(detail: &Record<'_>, seed: u64) -> Value {
    let mut adj: std::collections::BTreeMap<(usize, usize), Vec<(usize, usize)>> =
        std::collections::BTreeMap::new();
    for ((ax, ay), (bx, by)) in ROGUE6_F1_EDGES {
        adj.entry((ax, ay)).or_default().push((bx, by));
        adj.entry((bx, by)).or_default().push((ax, ay));
    }
    // 距起点沿边 BFS。
    let mut dist: std::collections::BTreeMap<(usize, usize), usize> =
        std::collections::BTreeMap::new();
    dist.insert(ROGUE6_F1_START, 0);
    let mut queue = std::collections::VecDeque::from([ROGUE6_F1_START]);
    while let Some(cur) = queue.pop_front() {
        let d = dist[&cur];
        for next in adj.get(&cur).cloned().unwrap_or_default() {
            if !dist.contains_key(&next) {
                dist.insert(next, d + 1);
                queue.push_back(next);
            }
        }
    }
    // 模板未连通的占位格回退曼哈顿距离（参考实现同口径）。
    for (x, y) in ROGUE6_F1_SINGLE {
        dist.entry((x, y)).or_insert(
            x.abs_diff(ROGUE6_F1_START.0) + y.abs_diff(ROGUE6_F1_START.1),
        );
    }
    let normal = stage_pool(detail, "ro6_n_1_");
    let elite = stage_pool(detail, "ro6_e_1_");
    let mut nodes: std::collections::BTreeMap<(usize, usize), Rogue6Node> =
        std::collections::BTreeMap::new();
    let mut counts: std::collections::BTreeMap<i64, i64> = std::collections::BTreeMap::new();
    // 起点、终点、模板固定节点。
    nodes.insert(
        ROGUE6_F1_START,
        Rogue6Node {
            ty: EMPTY_GLADE,
            stage: None,
            visibility: 0,
            zone_end: false,
            next: adj.get(&ROGUE6_F1_START).cloned().unwrap_or_default(),
        },
    );
    *counts.entry(EMPTY_GLADE).or_insert(0) += 1;
    nodes.insert(
        ROGUE6_F1_TERMINAL,
        Rogue6Node {
            ty: VISIBLE_END,
            stage: None,
            visibility: 0,
            zone_end: true,
            next: adj.get(&ROGUE6_F1_TERMINAL).cloned().unwrap_or_default(),
        },
    );
    *counts.entry(VISIBLE_END).or_insert(0) += 1;
    nodes.insert(
        ROGUE6_F1_FIXED,
        Rogue6Node {
            ty: SHOP,
            stage: None,
            visibility: 1,
            zone_end: false,
            next: adj.get(&ROGUE6_F1_FIXED).cloned().unwrap_or_default(),
        },
    );
    *counts.entry(SHOP).or_insert(0) += 1;
    // 其余占位格：距起点 1 强制战斗，其余按层 1 距离/数量规则。
    for (x, y) in ROGUE6_F1_SINGLE {
        if nodes.contains_key(&(x, y)) {
            continue;
        }
        let d = dist.get(&(x, y)).copied().unwrap_or(usize::MAX);
        let ty = if d == 1 {
            *counts.entry(BATTLE_NORMAL).or_insert(0) += 1;
            BATTLE_NORMAL
        } else {
            pick_rogue6_type(d, &mut counts, seed, &format!("map|grid|type|rogue_6|1|{x}|{y}"))
        };
        let stage = if ty == BATTLE_NORMAL {
            let mut rng = Rng::new(seed, &format!("map|grid|stage|rogue_6|1|{x}|{y}"));
            pick_stage(&mut rng, &normal)
        } else if ty == BATTLE_ELITE {
            let mut rng = Rng::new(seed, &format!("map|grid|stage|rogue_6|1|{x}|{y}"));
            pick_stage(&mut rng, &elite)
        } else {
            None
        };
        let visibility = if ty == BATTLE_NORMAL || ty == BATTLE_ELITE {
            2
        } else {
            1
        };
        nodes.insert(
            (x, y),
            Rogue6Node {
                ty,
                stage,
                visibility,
                zone_end: false,
                next: adj.get(&(x, y)).cloned().unwrap_or_default(),
            },
        );
    }
    // 起点 1 跳可达节点初始揭示（参考实现 revealReachable）。
    for (nx, ny) in adj.get(&ROGUE6_F1_START).cloned().unwrap_or_default() {
        if let Some(node) = nodes.get_mut(&(nx, ny)) {
            node.visibility = 0;
        }
    }
    let mut out_nodes = Map::new();
    for (slot, node) in nodes {
        let (x, y) = slot;
        let mut next = node.next.clone();
        next.sort_by_key(|&(nx, ny)| (nx, ny));
        let next_json: Vec<Value> = next
            .into_iter()
            .map(|(nx, ny)| json!({ "x": nx, "y": ny }))
            .collect();
        let index = node_id(x, y);
        let mut json_node = Map::new();
        json_node.insert("index".into(), json!(index));
        json_node.insert("pos".into(), json!({ "x": x, "y": y }));
        json_node.insert("next".into(), Value::Array(next_json));
        json_node.insert("type".into(), json!(node.ty));
        if let Some(stage) = node.stage {
            json_node.insert("stage".into(), json!(stage));
        }
        json_node.insert("visibility".into(), json!(node.visibility));
        if node.zone_end {
            json_node.insert("zone_end".into(), json!(true));
        }
        out_nodes.insert(index, Value::Object(json_node));
    }
    let mut zone = Map::new();
    zone.insert("id".into(), json!("zone_1"));
    zone.insert("index".into(), json!(1000));
    zone.insert("nodes".into(), Value::Object(out_nodes));
    zone.insert("variation".into(), json!([]));
    zone.insert("type".into(), json!(0));
    let mut zones = Map::new();
    zones.insert(String::from("1000"), Value::Object(zone));
    json!({ "zones": zones })
}
