//! 黑流树海的构造选取、节点分配和初始视野。地区行动力不含玩家侧增减益。

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use super::{
    fnv1a, pick_stage, pick_weighted, stage_pool, weighted_stage, FloorConfig, Rng, RunMapConfig,
    BATTLE_BOSS, BATTLE_ELITE, BATTLE_NORMAL, BATTLE_SHOP, DUEL, EMERGENCY_AID, EMPTY_GLADE,
    EXPEDITION, INCIDENT, PORTAL, RAIN_VIEW, RESIDENT, REST, RLV2_DETAILS, RLV2_TABLE, SACRIFICE,
    SECRET_SHOP, SHOP, STORY, TUNNEL, VISIBLE_END, VISIBLE_PATH, WISH,
};
use crate::rlv2::pools::{PoolKind, RunPoolConfig};
use crate::RuleError;
use dtnext_data::{Package, Record};
use serde_json::{json, Map, Value};

mod data;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Rogue6Route {
    #[default]
    Reboot,
    /// 维度重构；首领替换由剧情处理。
    Reshape,
    /// 取得怦然信标（final_3），VI 层进入源流交汇处。
    Reconcile,
    /// 取得祭日之契（final_8），VI 层进入盲目者所见。
    Replicate,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Rogue6FloorOptions {
    pub mode_grade: i64,
    pub portal_unlocked: bool,
    pub scout_unlocked: bool,
    pub route: Rogue6Route,
    /// 谒日之祈升级第 III 层首领为 DLC1 版本。
    pub pilgrimage: bool,
    /// 持有谒日之祈、尚未取得祭日之契时，由调用方开启。
    pub sunset_island: bool,
    /// 持有任一沙盘；与终层路线独立。
    pub sandbox: bool,
    /// 持有生命蓝图；仅在 Replicate 的第 VI 层换用强化首领。
    pub blueprint: bool,
}

pub struct Rogue6Floor {
    pub map: Value,
    pub start: (usize, usize),
    /// 模板覆盖优先；额外行动力由进层规则结算。
    pub initial_ap: i64,
    /// V 层「窥视箱中」的真实坐标；只可存服务端状态，不能下发。
    pub fate_box: Option<(usize, usize)>,
    /// 熄日余径「大红按钮」节点 ID，用于在服务端绑定剧情。
    pub island_story: Option<String>,
    /// 熄日余径全部节点 ID，含大红按钮；不属于主图的随机节点池。
    pub island_nodes: Vec<String>,
}

impl Rogue6Floor {
    /// 覆盖主图普通／紧急作战权重，不动余径与剧情首领。
    pub(crate) fn apply_stage_pool_config(
        &mut self,
        detail: &Record<'_>,
        seed: u64,
        config: &RunPoolConfig,
    ) {
        let Some(zone) = self.map["zones"]
            .as_object_mut()
            .and_then(|zones| zones.values_mut().next())
        else {
            return;
        };
        let Some(zone_id) = zone["id"]
            .as_str()
            .and_then(|id| id.strip_prefix("zone_"))
            .and_then(|id| id.parse().ok())
        else {
            return;
        };
        let Some(nodes) = zone["nodes"].as_object_mut() else {
            return;
        };
        let stages = CombatPools::new(detail, zone_id, false);
        for (id, node) in nodes {
            let (kind, pool) = match node["type"].as_i64() {
                Some(BATTLE_NORMAL) => (PoolKind::StageNormal, &stages.normal),
                Some(BATTLE_ELITE) => (PoolKind::StageElite, &stages.elite),
                _ => continue,
            };
            if self.island_nodes.contains(id) || !config.has_pool(kind) {
                continue;
            }
            if let Some(stage) = weighted_stage(pool, config, kind, seed, id) {
                node["stage"] = json!(stage);
            } else if let Some(node) = node.as_object_mut() {
                node.remove("stage");
            }
        }
    }
}

/// 坐标使用客户端节点 ID 编码（x * 100 + y）。
pub struct Rogue6Construction {
    pub id: &'static str,
    pub source_id: &'static str,
    pub grid_shape: (usize, usize),
    pub start: u16,
    pub terminals: &'static [u16],
    pub terminal_type: i64,
    pub fixed: &'static [(u16, i64)],
    pub slots: &'static [u16],
    pub edges: &'static [(u16, u16)],
    pub action: Option<i64>,
    pub portal_families: &'static [u8],
}

struct SunsetConstruction {
    story: u16,
    slots: &'static [u16],
    edges: &'static [(u16, u16)],
}

/// 黑潭的来源构造；这里只暴露数据，不触发进出黑潭或覆盖主地图。
pub fn rogue6_portal_templates(family: u8) -> impl Iterator<Item = &'static Rogue6Construction> {
    data::PORTALS
        .iter()
        .filter(move |template| template.portal_families.contains(&family))
}

pub fn generate_rogue6_floor(
    pkg: &Package,
    floor: i64,
    seed: u64,
    config: Option<&RunMapConfig>,
    options: Rogue6FloorOptions,
) -> Result<Rogue6Floor, RuleError> {
    if !(1..=6).contains(&floor) {
        return Err(RuleError::bad_request(format!("黑流树海非法层号：{floor}")));
    }
    let ix = (floor - 1) as usize;
    if floor == 6
        && !matches!(
            options.route,
            Rogue6Route::Reconcile | Rogue6Route::Replicate
        )
    {
        return Err(RuleError::bad_request("黑流树海当前线路没有第 VI 层"));
    }
    let detail = pkg
        .record(RLV2_TABLE, RLV2_DETAILS, "rogue_6")
        .ok_or_else(|| RuleError::bad_request("黑流树海主题缺失"))?;
    let default = FloorConfig::default();
    let rules = config
        .and_then(|config| config.floor(floor))
        .unwrap_or(&default);
    let seed = fnv1a(seed, &format!("map|zone|rogue_6|{floor}"));
    let zone_id = if floor == 6 && options.route == Rogue6Route::Replicate {
        7
    } else {
        ix + 1
    };
    let template = if zone_id == 7 {
        &data::BLINDNESS
    } else {
        let pool = data::FLOORS[ix];
        &pool[Rng::new(seed, "construction").below(pool.len())]
    };
    build_floor(&detail, ix, zone_id, seed, rules, options, template)
}

// config.rs 仍以这些入口验证节点倍率；旧「shop」键只在 I 层曾被接受。
pub(super) const ROGUE6_F1_NEAR: &[i64] = &[
    BATTLE_NORMAL,
    BATTLE_ELITE,
    INCIDENT,
    WISH,
    BATTLE_SHOP,
    SHOP,
    SECRET_SHOP,
    EMPTY_GLADE,
];
pub(super) const ROGUE6_F1_FAR: &[i64] = &[INCIDENT, WISH];

pub(super) fn rogue6_types(floor: i64) -> &'static [(i64, usize, usize)] {
    data::DISTANCES[(floor - 1) as usize]
}

pub(crate) fn position(node: u16) -> (usize, usize) {
    let node = usize::from(node);
    (node / 100, node % 100)
}

struct Layout {
    adjacent: BTreeMap<u16, Vec<u16>>,
    distances: BTreeMap<u16, usize>,
}

fn adjacency(slots: &[u16], edges: &[(u16, u16)]) -> BTreeMap<u16, Vec<u16>> {
    let mut adjacent: BTreeMap<_, Vec<_>> = slots.iter().map(|&node| (node, Vec::new())).collect();
    for &(a, b) in edges {
        adjacent.get_mut(&a).unwrap().push(b);
        adjacent.get_mut(&b).unwrap().push(a);
    }
    for neighbors in adjacent.values_mut() {
        neighbors.sort_unstable();
    }
    adjacent
}

impl Layout {
    fn new(template: &Rogue6Construction) -> Self {
        let adjacent = adjacency(template.slots, template.edges);
        let mut distances = BTreeMap::from([(template.start, 0)]);
        let mut queue = VecDeque::from([template.start]);
        while let Some(node) = queue.pop_front() {
            let distance = distances[&node] + 1;
            for &neighbor in &adjacent[&node] {
                if let std::collections::btree_map::Entry::Vacant(entry) = distances.entry(neighbor)
                {
                    entry.insert(distance);
                    queue.push_back(neighbor);
                }
            }
        }
        Self {
            adjacent,
            distances,
        }
    }
}

struct Allocation<'a> {
    nodes: BTreeMap<u16, i64>,
    counts: BTreeMap<i64, usize>,
    free: BTreeMap<u16, usize>,
    distances: &'a [(i64, usize, usize)],
    limits: &'a [(i64, usize, usize)],
    allow_resident: bool,
    portal_unlocked: bool,
    scout_unlocked: bool,
}

impl Allocation<'_> {
    fn place(&mut self, node: u16, kind: i64) {
        self.nodes.insert(node, kind);
        self.free.remove(&node);
        *self.counts.entry(kind).or_default() += 1;
    }

    fn count(&self, kind: i64) -> usize {
        self.counts.get(&kind).copied().unwrap_or_default()
    }

    fn limit(&self, kind: i64) -> usize {
        self.limits
            .iter()
            .find(|rule| rule.0 == kind)
            .map_or(if kind == TUNNEL { 2 } else { usize::MAX }, |rule| rule.2)
    }

    fn candidates(&self, distance: usize) -> impl Iterator<Item = i64> + '_ {
        self.distances.iter().filter_map(move |&(kind, min, max)| {
            ((min..=max).contains(&distance)
                && (self.allow_resident || kind != RESIDENT)
                && (self.portal_unlocked || kind != PORTAL)
                && (self.scout_unlocked || kind != EXPEDITION)
                && self.count(kind) < self.limit(kind))
            .then_some(kind)
        })
    }

    fn positions_for(&self, kind: i64, except: Option<u16>) -> Vec<u16> {
        self.free
            .iter()
            .filter_map(|(&id, &distance)| {
                (except != Some(id) && self.candidates(distance).any(|ty| ty == kind)).then_some(id)
            })
            .collect()
    }

    fn fill(&mut self, rng: &mut Rng, rules: &FloorConfig, floor_one: bool) {
        // 先为有下限的类型预留格子，优先安排可选位置最少的类型。
        let mut minima = self
            .limits
            .iter()
            .filter(|rule| rule.1 > 0)
            .collect::<Vec<_>>();
        minima.sort_by_key(|rule| self.positions_for(rule.0, None).len());
        for &(kind, min, _) in minima {
            while self.count(kind) < min {
                let candidates = self.positions_for(kind, None);
                let Some(&id) = candidates.get(rng.below(candidates.len())) else {
                    break;
                };
                self.place(id, kind);
            }
        }
        let mut slots = self
            .free
            .iter()
            .map(|(&id, &distance)| (self.candidates(distance).count(), id, distance))
            .collect::<Vec<_>>();
        slots.sort_unstable();
        for (_, node, distance) in slots {
            if !self.free.contains_key(&node) {
                continue; // 已被另一条密道配对。
            }
            let tunnel_partners = if self.count(TUNNEL) == 0
                && self.candidates(distance).any(|kind| kind == TUNNEL)
            {
                self.positions_for(TUNNEL, Some(node))
            } else {
                Vec::new()
            };
            let weights = self
                .candidates(distance)
                .filter(|&kind| kind != TUNNEL || !tunnel_partners.is_empty())
                .map(|kind| {
                    // I 层旧配置使用 Shop(8)，wire 始终用黑流树海的 BattleShop(4096)。
                    let kind_for_weight =
                        if floor_one && kind == BATTLE_SHOP && rules.weight(kind) == 1 {
                            SHOP
                        } else {
                            kind
                        };
                    // pick_weighted 会自动应用该类型的当前倍率。
                    (kind_for_weight, 1)
                })
                .collect::<Vec<_>>();
            if weights.is_empty() {
                // 无满足距离与数量上限的候选时，空地优于越界放置战斗或事件。
                self.place(node, EMPTY_GLADE);
                continue;
            }
            let kind = match pick_weighted(rng, &weights, rules) {
                SHOP => BATTLE_SHOP,
                kind => kind,
            };
            self.place(node, kind);
            if kind == TUNNEL {
                self.place(tunnel_partners[rng.below(tunnel_partners.len())], TUNNEL);
            }
        }
    }
}

fn build_floor(
    detail: &Record<'_>,
    ix: usize,
    zone_id: usize,
    seed: u64,
    rules: &FloorConfig,
    options: Rogue6FloorOptions,
    template: &Rogue6Construction,
) -> Result<Rogue6Floor, RuleError> {
    let floor = ix + 1;
    let layout = Layout::new(template);
    if !layout.adjacent.contains_key(&template.start)
        || template.slots.iter().any(|&id| {
            let (x, y) = position(id);
            x >= template.grid_shape.0 || y >= template.grid_shape.1
        })
    {
        return Err(RuleError::internal(format!(
            "黑流树海构造 {} ({}) 坐标无效",
            template.id, template.source_id
        )));
    }
    let initial_ap = template.action.unwrap_or([5, 6, 7, 8, 8, 5][ix]);
    let mut allocation = Allocation {
        nodes: BTreeMap::from([(template.start, EMPTY_GLADE)]),
        counts: BTreeMap::new(), // 「起点」与随机林间空地分别计数。
        free: layout.distances.clone(),
        distances: if zone_id == 7 {
            data::BLINDNESS_DISTANCES
        } else {
            data::DISTANCES[ix]
        },
        limits: data::COUNTS.get(ix).copied().unwrap_or_default(),
        allow_resident: options.mode_grade >= 4 && (2..=5).contains(&floor),
        portal_unlocked: options.portal_unlocked,
        scout_unlocked: options.scout_unlocked,
    };
    allocation.free.remove(&template.start);
    for &node in template.terminals {
        allocation.place(node, template.terminal_type);
    }
    for &(node, kind) in template.fixed {
        if (kind == PORTAL && !options.portal_unlocked)
            || (kind == EXPEDITION && !options.scout_unlocked)
        {
            allocation.place(node, EMPTY_GLADE);
        } else {
            allocation.place(node, kind);
        }
    }
    for &node in template.slots {
        if !layout.distances.contains_key(&node) && !allocation.nodes.contains_key(&node) {
            allocation.place(node, EMPTY_GLADE);
        } else if floor <= 2 && allocation.free.get(&node) == Some(&1) {
            allocation.place(node, BATTLE_NORMAL);
        }
    }
    let fate_box = if floor == 5 && options.sandbox {
        let mut rng = Rng::new(seed, "fate");
        let mut candidates = allocation.free.keys().copied().collect::<Vec<_>>();
        let mut selected = Vec::with_capacity(3);
        if candidates.len() < 3 {
            return Err(RuleError::internal("黑流树海第五层没有足够的命运所指位置"));
        }
        for _ in 0..3 {
            let node = candidates.swap_remove(rng.below(candidates.len()));
            allocation.place(node, STORY);
            selected.push(node);
        }
        Some(position(selected[rng.below(selected.len())]))
    } else {
        None
    };
    allocation.fill(&mut Rng::new(seed, "nodes"), rules, floor == 1);
    let nodes = allocation.nodes;

    // PRTS r450683：保密等级 3 起少揭示一个险路尽头；羽瞰点额外揭示曼哈顿半径 1。
    let hidden_end = (options.mode_grade >= 3 && template.terminal_type == VISIBLE_END)
        .then(|| template.terminals[Rng::new(seed, "hidden-exit").below(template.terminals.len())]);
    let mut visible = BTreeSet::from([template.start]);
    visible.extend(&layout.adjacent[&template.start]);
    for (&node, &kind) in &nodes {
        if floor == 6
            || matches!(kind, EMPTY_GLADE | BATTLE_BOSS | TUNNEL | RAIN_VIEW | STORY)
            || kind == VISIBLE_END && Some(node) != hidden_end
        {
            visible.insert(node);
        }
        if kind == RAIN_VIEW {
            let (x, y) = position(node);
            visible.extend(nodes.keys().copied().filter(|&id| {
                let (nx, ny) = position(id);
                x.abs_diff(nx) + y.abs_diff(ny) <= 1
            }));
        }
    }

    let stages = CombatPools::new(detail, zone_id, false);
    let duels = stage_pool(detail, "ro6_duel_");
    let boss = if template.terminal_type == BATTLE_BOSS {
        Some(boss_stage(detail, floor, seed, options)?)
    } else {
        None
    };
    let mut projected = Map::new();
    for (node, kind) in nodes {
        let mut stage_rng = Rng::new(seed, &format!("stage|{node}"));
        let stage = match kind {
            BATTLE_BOSS => boss.clone(),
            BATTLE_NORMAL | BATTLE_ELITE | RESIDENT => stages.pick(&mut stage_rng, kind),
            DUEL => pick_stage(&mut stage_rng, &duels),
            BATTLE_SHOP | SHOP => Some(if floor <= 2 { "ro6_t_6" } else { "ro6_t_7" }.to_owned()),
            _ => None,
        };
        project_node(
            &mut projected,
            node,
            kind,
            layout.adjacent[&node].iter().copied(),
            stage,
            visible.contains(&node),
            template.terminals.contains(&node) || kind == VISIBLE_PATH,
        );
    }
    let (island_story, island_nodes) = if options.sunset_island && (3..=5).contains(&floor) {
        let (story, nodes) = append_sunset_island(
            detail,
            floor,
            seed,
            template.grid_shape,
            &duels,
            &mut projected,
        )?;
        (Some(story), nodes)
    } else {
        (None, Vec::new())
    };
    let key = 999 + floor;
    let map = json!({"zones": {
        key.to_string(): {"id": format!("zone_{zone_id}"), "index":key, "nodes":projected, "variation":[], "type":0}
    }});
    Ok(Rogue6Floor {
        map,
        start: position(template.start),
        initial_ap,
        fate_box,
        island_story,
        island_nodes,
    })
}

fn project_node(
    projected: &mut Map<String, Value>,
    node: u16,
    kind: i64,
    neighbors: impl Iterator<Item = u16>,
    stage: Option<String>,
    revealed: bool,
    zone_end: bool,
) {
    let (x, y) = position(node);
    let visibility = if revealed {
        0
    } else if is_battle(kind) {
        2
    } else {
        1
    };
    let next = neighbors
        .map(|id| {
            let (x, y) = position(id);
            json!({"x":x,"y":y})
        })
        .collect::<Vec<_>>();
    let index = node.to_string();
    let mut value = json!({
        "index":index, "pos":{"x":x,"y":y}, "next":next, "type":kind, "visibility":visibility
    });
    if let Some(stage) = stage {
        value["stage"] = json!(stage);
    }
    if zone_end {
        value["zone_end"] = json!(true);
    }
    projected.insert(index, value);
}

fn append_sunset_island(
    detail: &Record<'_>,
    floor: usize,
    seed: u64,
    (main_cols, main_rows): (usize, usize),
    duels: &[String],
    projected: &mut Map<String, Value>,
) -> Result<(String, Vec<String>), RuleError> {
    let ix = floor - 3;
    let mut rng = Rng::new(seed, "sunset-island");
    let templates = data::SUNSET[ix];
    let template = &templates[rng.below(templates.len())];
    // x 从主图宽度再右移一格；地图表中本地 y=0 对齐三行岛屿的第一行。
    let offset = ((main_cols + 1) * 100 + rng.below(main_rows - 2)) as u16;
    let neighbors = adjacency(template.slots, template.edges);
    let mut kinds = data::SUNSET_TYPES[ix].to_vec();
    kinds.resize(template.slots.len() - 1, EMPTY_GLADE);
    let stages = CombatPools::new(detail, data::SUNSET_STAGE_TIERS[ix], true);
    if stages.normal.is_empty() || stages.elite.is_empty() {
        return Err(RuleError::internal(format!(
            "黑流树海第 {floor} 层缺少熄日余径 DLC1 关卡"
        )));
    }
    let mut island_nodes = Vec::with_capacity(template.slots.len());
    for (local, next) in neighbors {
        let node = local + offset;
        let kind = if local == template.story {
            STORY
        } else {
            kinds.swap_remove(rng.below(kinds.len()))
        };
        let mut stage_rng = Rng::new(seed, &format!("stage|{node}"));
        let stage = match kind {
            BATTLE_NORMAL | BATTLE_ELITE => stages.pick(&mut stage_rng, kind),
            DUEL => pick_stage(&mut stage_rng, duels),
            BATTLE_SHOP => Some("ro6_t_7".to_owned()),
            _ => None,
        };
        project_node(
            projected,
            node,
            kind,
            next.into_iter().map(|id| id + offset),
            stage,
            matches!(kind, STORY | EMPTY_GLADE),
            false,
        );
        island_nodes.push(node.to_string());
    }
    Ok(((template.story + offset).to_string(), island_nodes))
}

struct CombatPools {
    normal: Vec<String>,
    elite: Vec<String>,
}

impl CombatPools {
    fn new(detail: &Record<'_>, tier: usize, dlc: bool) -> Self {
        let load = |kind| {
            let mut pool = stage_pool(detail, &format!("ro6_{kind}_{tier}_"));
            pool.retain(|id| id.ends_with("_dlc1") == dlc);
            pool
        };
        Self {
            normal: load("n"),
            elite: load("e"),
        }
    }

    fn pick(&self, rng: &mut Rng, kind: i64) -> Option<String> {
        pick_stage(
            rng,
            if kind == BATTLE_ELITE {
                &self.elite
            } else {
                &self.normal
            },
        )
    }
}

fn is_battle(kind: i64) -> bool {
    matches!(kind, BATTLE_NORMAL | BATTLE_ELITE | BATTLE_BOSS | RESIDENT)
}

fn boss_stage(
    detail: &Record<'_>,
    floor: usize,
    seed: u64,
    options: Rogue6FloorOptions,
) -> Result<String, RuleError> {
    // ro6_b_* 的编号不是层号；熄日的 _b 变体由生命蓝图指定。
    let stages = stage_pool(detail, "ro6_b_");
    let base = match floor {
        3 => {
            let pool = ["ro6_b_1", "ro6_b_2", "ro6_b_3"];
            pool[Rng::new(seed, "boss").below(pool.len())]
        }
        5 => "ro6_b_4",
        6 if options.route == Rogue6Route::Replicate && options.blueprint => "ro6_b_7_b",
        6 if options.route == Rogue6Route::Replicate => "ro6_b_7",
        6 => "ro6_b_6",
        _ => {
            return Err(RuleError::internal(format!(
                "黑流树海第 {floor} 层不应有固定首领"
            )));
        }
    };
    if floor == 3 && options.pilgrimage {
        let upgraded = format!("{base}_dlc1");
        if stages.contains(&upgraded) {
            return Ok(upgraded);
        }
    }
    stages
        .into_iter()
        .find(|stage| stage == base)
        .ok_or_else(|| RuleError::internal(format!("黑流树海缺少首领关卡：{base}")))
}
