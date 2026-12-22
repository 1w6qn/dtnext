use super::StageCandidates;
use crate::rlv2::content::RogueTables;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use super::{
    fnv1a, pick_stage, pick_weighted, stage_pool, FloorConfig, Rng, RunMapConfig,
    BATTLE_BOSS, BATTLE_ELITE, BATTLE_NORMAL, BATTLE_SHOP, DUEL, EMPTY_GLADE,
    EXPEDITION, PORTAL, RAIN_VIEW, RESIDENT,
    SHOP, STORY, TUNNEL, VISIBLE_END, VISIBLE_PATH,
};
use crate::rlv2::pools::{PoolKind, RunPoolConfig};
use dtnext_rules_core::prelude::*;

mod data {
    //! Explicit custom-layout geometry, never a substitute for the selected release.
    //! The JSON stores only the topology; node indices and edges are expanded once.
    use super::{Rogue6Construction, SunsetConstruction, VISIBLE_END};
    use serde::Deserialize;
    use std::collections::BTreeSet;
    use std::sync::LazyLock;

    type Rule = (i64, usize, usize);
    type RawRange = (i64, usize, Option<usize>);

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Source {
        scope: String,
        floors: [Vec<Template>; 6],
        blindness: Template,
        portals: Vec<Template>,
        sunset: [Vec<Island>; 3],
        distances: [Vec<RawRange>; 6],
        blindness_distances: Vec<RawRange>,
        counts: [Vec<Rule>; 5],
        sunset_types: [Vec<i64>; 3],
        initial_action_points: [i64; 6],
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Template {
        id: String,
        rows: Vec<String>,
        start: u16,
        #[serde(default)]
        ends: Vec<u16>,
        terminal_type: Option<i64>,
        #[serde(default)]
        fixed: Vec<(u16, i64)>,
        action: Option<i64>,
        #[serde(default)]
        families: Vec<u8>,
        row_major: Option<bool>,
        #[serde(default)]
        reverse_edges_at: Vec<u16>,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Island {
        story: u16,
        rows: Vec<String>,
    }

    pub(super) struct Rules {
        pub floors: Vec<Vec<Rogue6Construction>>,
        pub blindness: Rogue6Construction,
        pub portals: Vec<Rogue6Construction>,
        pub sunset: Vec<Vec<SunsetConstruction>>,
        pub distances: [Vec<Rule>; 6],
        pub blindness_distances: Vec<Rule>,
        pub counts: [Vec<Rule>; 5],
        pub sunset_types: [Vec<i64>; 3],
        pub initial_action_points: [i64; 6],
    }

    struct Grid {
        shape: (usize, usize),
        slots: Vec<u16>,
        edges: Vec<(u16, u16)>,
    }

    impl Grid {
        fn decode(rows: &[String], row_major: bool, reverse_edges_at: &[u16]) -> Option<Self> {
            let (w, h) = (rows.first()?.len(), rows.len());
            if w == 0 || w > 100 || h > 100 || rows.iter().any(|r| r.len() != w) {
                return None;
            }
            let mut grid = Self {
                shape: (w, h),
                slots: vec![],
                edges: vec![],
            };
            let cell = |x: usize, y: usize| rows.get(y)?.as_bytes().get(x).copied();
            for i in 0..(w * h) {
                let (x, y) = if row_major {
                    (i % w, i / w)
                } else {
                    (i / h, i % h)
                };
                let id = (x * 100 + y) as u16;
                let (right, down) = match cell(x, y)? {
                    b'.' => continue,
                    b'o' => (false, false),
                    b'>' => (true, false),
                    b'v' => (false, true),
                    b'+' => (true, true),
                    _ => return None,
                };
                grid.slots.push(id);
                let start = grid.edges.len();
                if right {
                    if cell(x + 1, y)? == b'.' {
                        return None;
                    }
                    grid.edges.push((id, id + 100));
                }
                if down {
                    if cell(x, y + 1)? == b'.' {
                        return None;
                    }
                    grid.edges.push((id, id + 1));
                }
                if !row_major ^ reverse_edges_at.contains(&id) {
                    grid.edges[start..].reverse();
                }
            }
            if grid.slots.is_empty() || reverse_edges_at.iter().any(|&id| !grid.slots.contains(&id)) {
                return None;
            }
            Some(grid)
        }
    }

    impl Template {
        fn decode(self, portal: bool) -> Option<Rogue6Construction> {
            let grid = Grid::decode(
                &self.rows,
                self.row_major.unwrap_or(portal),
                &self.reverse_edges_at,
            )?;
            if self.id.is_empty()
                || !grid.slots.contains(&self.start)
                || self.ends.iter().any(|id| !grid.slots.contains(id))
                || self.fixed.iter().any(|(id, _)| !grid.slots.contains(id))
            {
                return None;
            }
            let terminal_type = match self.terminal_type {
                Some(kind) if !portal && !self.ends.is_empty() => kind,
                None if portal && self.ends.is_empty() && !self.families.is_empty() => VISIBLE_END,
                _ => return None,
            };
            Some(Rogue6Construction {
                id: self.id,
                grid_shape: grid.shape,
                start: self.start,
                terminals: self.ends,
                terminal_type,
                fixed: self.fixed,
                slots: grid.slots,
                edges: grid.edges,
                action: self.action,
                portal_families: self.families,
            })
        }
    }

    impl Source {
        fn decode(self) -> Option<Rules> {
            if self.scope != "explicit-custom-layouts"
                || self.floors.iter().any(Vec::is_empty)
                || self.sunset.iter().any(Vec::is_empty)
                || self.portals.is_empty()
                || self.initial_action_points.iter().any(|&ap| ap < 0)
                || self
                    .distances
                    .iter()
                    .flatten()
                    .chain(&self.blindness_distances)
                    .any(|(_, lo, hi)| hi.is_some_and(|hi| *lo > hi))
                || self.counts.iter().flatten().any(|(_, lo, hi)| lo > hi)
            {
                return None;
            }
            let expand_ranges = |r: Vec<RawRange>| {
                r.into_iter()
                    .map(|(k, a, b)| (k, a, b.unwrap_or(usize::MAX)))
                    .collect::<Vec<_>>()
            };
            let floors = self
                .floors
                .into_iter()
                .map(|group| {
                    group
                        .into_iter()
                        .map(|t| t.decode(false))
                        .collect::<Option<Vec<_>>>()
                })
                .collect::<Option<Vec<_>>>()?;
            let portals = self
                .portals
                .into_iter()
                .map(|t| t.decode(true))
                .collect::<Option<Vec<_>>>()?;
            let blindness = self.blindness.decode(false)?;
            let mut ids = BTreeSet::new();
            if floors
                .iter()
                .flatten()
                .chain(&portals)
                .chain([&blindness])
                .any(|t| !ids.insert(t.id.as_str()))
            {
                return None;
            }
            let sunset = self
                .sunset
                .into_iter()
                .enumerate()
                .map(|(i, group)| {
                    group
                        .into_iter()
                        .map(|island| {
                            let grid = Grid::decode(&island.rows, false, &[])?;
                            (grid.slots.contains(&island.story)
                                && grid.slots.len() > self.sunset_types[i].len())
                            .then_some(SunsetConstruction {
                                story: island.story,
                                slots: grid.slots,
                                edges: grid.edges,
                            })
                        })
                        .collect::<Option<Vec<_>>>()
                })
                .collect::<Option<Vec<_>>>()?;
            Some(Rules {
                floors,
                portals,
                blindness,
                sunset,
                counts: self.counts,
                distances: self.distances.map(expand_ranges),
                blindness_distances: expand_ranges(self.blindness_distances),
                sunset_types: self.sunset_types,
                initial_action_points: self.initial_action_points,
            })
        }
    }

    pub(super) fn rules() -> Option<&'static Rules> {
        static RULES: LazyLock<Option<Rules>> = LazyLock::new(|| {
            Source::deserialize(crate::rlv2::catalog::table("rogue_6.map"))
                .ok()?
                .decode()
        });
        RULES.as_ref()
    }
}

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
    pub blur_exit: bool,
    pub resident_camps: bool,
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
    pub initial_ap: i64,
    /// V 层「窥视箱中」的真实坐标；只可存服务端状态，不能下发。
    pub fate_box: Option<(usize, usize)>,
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
        let zone = some_or!(self.map["zones"].as_object_mut().and_then(|zones| zones.values_mut().next()), return);
        let Some(zone_id) = zone["id"]
            .as_str()
            .and_then(|id| id.strip_prefix("zone_"))
            .and_then(|id| id.parse().ok())
        else {
            return;
        };
        let nodes = some_or!(zone["nodes"].as_object_mut(), return);
        let stages = CombatPools::new(detail, zone_id, false);
        super::replace_stage_candidates(nodes,None,config,seed, |id,kind| {
            if self.island_nodes.iter().any(|node| node == id) { return None; }
            let (role,pool)=match kind {
                BATTLE_NORMAL => (PoolKind::StageNormal, &stages.normal),
                BATTLE_ELITE => (PoolKind::StageElite, &stages.elite),
                _ => return None,
            };
            Some((role,std::borrow::Cow::Borrowed(pool.as_slice())))
        });
    }
}

/// 坐标使用客户端节点 ID 编码（x * 100 + y）。
pub struct Rogue6Construction {
    pub id: String,
    pub grid_shape: (usize, usize),
    pub start: u16,
    pub terminals: Vec<u16>,
    pub terminal_type: i64,
    pub fixed: Vec<(u16, i64)>,
    pub slots: Vec<u16>,
    pub edges: Vec<(u16, u16)>,
    pub action: Option<i64>,
    pub portal_families: Vec<u8>,
}

struct SunsetConstruction {
    story: u16,
    slots: Vec<u16>,
    edges: Vec<(u16, u16)>,
}

pub fn rogue_6_portal_templates(family: u8) -> impl Iterator<Item = &'static Rogue6Construction> {
    data::rules().into_iter().flat_map(|data| &data.portals)
        .filter(move |template| template.portal_families.contains(&family))
}

pub(super) fn validate_catalog() -> RuleResult {
    RuleError::internal_if(data::rules().is_none(), "黑流树海自定义地图配置无效")
}

pub fn generate_rogue_6_floor(
    pkg: &Package,
    floor: i64,
    seed: u64,
    config: Option<&RunMapConfig>,
    options: Rogue6FloorOptions,
) -> RuleResult<Rogue6Floor> {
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
    let detail = pkg.rogue_detail("rogue_6").or_bad_request("黑流树海主题缺失")?;
    let rules = config.filter(|_| pkg.allows_custom_rlv2_layouts())
        .and_then(|config| config.floor(floor))
        .ok_or_else(|| super::missing_layout("rogue_6", floor, "常规地图"))?;
    let seed = fnv1a(seed, &format!("map|zone|rogue_6|{floor}"));
    let zone_id = if floor == 6 && options.route == Rogue6Route::Replicate {
        7
    } else {
        ix + 1
    };
    let data = data::rules().or_internal("黑流树海自定义地图配置无效")?;
    detail.dict_record("Zones", &format!("zone_{zone_id}")).or_bad_request("当前原包缺少黑流区域")?;
    let template = if zone_id == 7 {
        &data.blindness
    } else {
        let pool = &data.floors[ix];
        &pool[Rng::new(seed, "construction").below(pool.len())]
    };
    build_floor(&detail, ix, zone_id, seed, rules, options, template)
}

pub(super) fn rogue_6_types(floor: i64) -> &'static [(i64, usize, usize)] {
    data::rules().and_then(|d| d.distances.get((floor - 1) as usize)).map(Vec::as_slice).unwrap_or_default()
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
        let adjacent = adjacency(&template.slots, &template.edges);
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
) -> RuleResult<Rogue6Floor> {
    let floor = ix + 1;
    let layout = Layout::new(template);
    if !layout.adjacent.contains_key(&template.start)
        || template.slots.iter().any(|&id| {
            let (x, y) = position(id);
            x >= template.grid_shape.0 || y >= template.grid_shape.1
        })
    {
        return Err(RuleError::internal(format!(
            "黑流树海构造 {} 坐标无效",
            template.id
        )));
    }
    let data = data::rules().or_internal("黑流树海自定义地图配置无效")?;
    let initial_ap = template.action.unwrap_or(data.initial_action_points[ix]);
    let mut allocation = Allocation {
        nodes: BTreeMap::from([(template.start, EMPTY_GLADE)]),
        counts: BTreeMap::new(), // 「起点」与随机林间空地分别计数。
        free: layout.distances.clone(),
        distances: if zone_id == 7 {
            &data.blindness_distances
        } else {
            &data.distances[ix]
        },
        limits: data.counts.get(ix).map(Vec::as_slice).unwrap_or_default(),
        allow_resident: options.resident_camps,
        portal_unlocked: options.portal_unlocked,
        scout_unlocked: options.scout_unlocked,
    };
    allocation.free.remove(&template.start);
    for &node in &template.terminals {
        allocation.place(node, template.terminal_type);
    }
    for &(node, kind) in &template.fixed {
        if (kind == PORTAL && !options.portal_unlocked)
            || (kind == EXPEDITION && !options.scout_unlocked)
        {
            allocation.place(node, EMPTY_GLADE);
        } else {
            allocation.place(node, kind);
        }
    }
    for &node in &template.slots {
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
        RuleError::internal_if(candidates.len() < 3, "黑流树海第五层没有足够的命运所指位置")?;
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

    // Visibility and resident placement are independent flags from the active difficulty.
    let hidden_end = (options.blur_exit && template.terminal_type == VISIBLE_END)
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
            BATTLE_SHOP | SHOP => super::shop_stage(detail, "rogue_6", floor as i64),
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
            super::NodeCoord::new(x as i64,y as i64).edge(false)
        })
        .collect::<Vec<_>>();
    let index = node.to_string();
    let mut value = json!({
        "index":index, "pos":super::NodeCoord::new(x as i64,y as i64).position(), "next":next, "type":kind, "visibility":visibility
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
) -> RuleResult<(String, Vec<String>)> {
    let ix = floor - 3;
    let mut rng = Rng::new(seed, "sunset-island");
    let data = data::rules().or_internal("黑流树海自定义余径配置无效")?;
    let templates = &data.sunset[ix];
    let template = &templates[rng.below(templates.len())];
    // x 从主图宽度再右移一格；地图表中本地 y=0 对齐三行岛屿的第一行。
    let offset = ((main_cols + 1) * 100 + rng.below(main_rows - 2)) as u16;
    let neighbors = adjacency(&template.slots, &template.edges);
    let mut kinds = data.sunset_types[ix].clone();
    kinds.resize(template.slots.len() - 1, EMPTY_GLADE);
    // Use only actual DLC1 stages in the selected package. Prefer the next tier;
    // cap at the highest available tier no later than it with both battle kinds.
    let stages = (1..=floor + 1).rev().map(|tier| CombatPools::new(detail, tier, true))
        .find(|pool| !pool.normal.is_empty() && !pool.elite.is_empty())
        .or_internal("黑流树海当前主题没有可用的余径 DLC1 关卡")?;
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
            BATTLE_SHOP => super::shop_stage(detail, "rogue_6", super::listed::rules().shop_battles.late_from_floor),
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
) -> RuleResult<String> {
    // ro6_b_* 的编号不是层号；熄日的 _b 变体由生命蓝图指定。
    let stages = stage_pool(detail, "ro6_b_");
    let base = match floor {
        3 => pick_stage(&mut Rng::new(seed, "boss"), &super::bosses::middle(detail, "rogue_6", false)),
        5 | 6 => {
            let replicate = floor == 6 && options.route == Rogue6Route::Replicate;
            let route = if replicate { "6/replicate".to_owned() } else { floor.to_string() };
            let variant = if replicate && options.blueprint { "b" } else { "" };
            super::bosses::ending(detail, "rogue_6", &route, variant).and_then(|v| v.into_iter().next())
        }
        _ => None,
    }.or_bad_request("当前原包不能唯一匹配黑流树海楼层首领")?;
    if floor == 3 && options.pilgrimage {
        let upgraded = format!("{base}_dlc1");
        if stages.contains(&upgraded) {
            return Ok(upgraded);
        }
    }
    stages
        .into_iter()
        .find(|stage| stage == &base)
        .ok_or_else(|| RuleError::internal(format!("黑流树海缺少首领关卡：{base}")))
}

pub(super) fn override_stage_candidates(_: &Record<'_>, _: i64, kind: PoolKind, _: &str) -> StageCandidates {
    if kind == PoolKind::StageBoss { StageCandidates::AlreadyBound } else { StageCandidates::Standard }
}
