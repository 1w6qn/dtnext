//! 黑流树海的构造选取、节点分配和初始视野。地区行动力不含玩家侧增减益。

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use super::{
    fnv1a, pick_stage, pick_weighted, stage_pool, FloorConfig, Rng, RunMapConfig, BATTLE_BOSS,
    BATTLE_ELITE, BATTLE_NORMAL, BATTLE_SHOP, DUEL, EMERGENCY_AID, EMPTY_GLADE, EXPEDITION,
    INCIDENT, PORTAL, RAIN_VIEW, RESIDENT, REST, RLV2_DETAILS, RLV2_TABLE, SACRIFICE, SECRET_SHOP,
    SHOP, STORY, TUNNEL, VISIBLE_END, VISIBLE_PATH, WISH,
};
use crate::RuleError;
use dtnext_data::{Package, Record};
use serde_json::{json, Map, Value};

mod data;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Rogue6Route {
    #[default]
    Reboot,
    /// 持有沙盘，V 层生成三个命运所指；首领替换由剧情处理。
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
}

pub struct Rogue6Floor {
    pub map: Value,
    pub start: (usize, usize),
    /// 模板覆盖优先；额外行动力由进层规则结算。
    pub initial_ap: i64,
    /// V 层「窥视箱中」的真实坐标；只可存服务端状态，不能下发。
    pub fate_box: Option<(usize, usize)>,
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
    let pool = data::FLOORS[ix];
    let template = &pool[Rng::new(seed, "construction").below(pool.len())];
    build_floor(&detail, ix, seed, rules, options, template)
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

impl Layout {
    fn new(template: &Rogue6Construction) -> Self {
        let mut adjacent: BTreeMap<u16, Vec<u16>> = template
            .slots
            .iter()
            .map(|&node| (node, Vec::new()))
            .collect();
        for &(a, b) in template.edges {
            adjacent.get_mut(&a).unwrap().push(b);
            adjacent.get_mut(&b).unwrap().push(a);
        }
        for neighbors in adjacent.values_mut() {
            neighbors.sort_unstable();
        }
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
        distances: data::DISTANCES[ix],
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
    let fate_box = if floor == 5 && options.route == Rogue6Route::Reshape {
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

    let normal = stage_pool(detail, &format!("ro6_n_{floor}_"));
    let elite = stage_pool(detail, &format!("ro6_e_{floor}_"));
    let duels = stage_pool(detail, "ro6_duel_");
    let boss = if template.terminal_type == BATTLE_BOSS {
        Some(boss_stage(detail, floor, seed, options)?)
    } else {
        None
    };
    let mut projected = Map::new();
    for (node, kind) in nodes {
        let (x, y) = position(node);
        let mut stage_rng = Rng::new(seed, &format!("stage|{node}"));
        let stage = match kind {
            BATTLE_BOSS => boss.clone(),
            BATTLE_NORMAL | RESIDENT => pick_stage(&mut stage_rng, &normal),
            BATTLE_ELITE => pick_stage(&mut stage_rng, &elite),
            DUEL => pick_stage(&mut stage_rng, &duels),
            BATTLE_SHOP | SHOP => Some(if floor <= 2 { "ro6_t_6" } else { "ro6_t_7" }.to_owned()),
            _ => None,
        };
        let visibility = if visible.contains(&node) {
            0
        } else if is_battle(kind) {
            2
        } else {
            1
        };
        let next = layout.adjacent[&node]
            .iter()
            .map(|&id| {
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
        if template.terminals.contains(&node) || kind == VISIBLE_PATH {
            value["zone_end"] = json!(true);
        }
        projected.insert(index, value);
    }
    let id = if floor == 6 && options.route == Rogue6Route::Replicate {
        7
    } else {
        floor
    };
    let key = 999 + floor;
    let map = json!({"zones": {
        key.to_string(): {"id": format!("zone_{id}"), "index":key, "nodes":projected, "variation":[], "type":0}
    }});
    Ok(Rogue6Floor {
        map,
        start: position(template.start),
        initial_ap,
        fate_box,
    })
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
    // ro6_b_* 的编号不是层号；_b 是追猎变体，不进入常规首领池。
    let stages = stage_pool(detail, "ro6_b_");
    let base = match floor {
        3 => {
            let pool = ["ro6_b_1", "ro6_b_2", "ro6_b_3"];
            pool[Rng::new(seed, "boss").below(pool.len())]
        }
        5 => "ro6_b_4",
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
