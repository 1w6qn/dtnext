use crate::RuleError;
use crate::rlv2::common::seed;
use crate::workshop_synth::{SeededRng, WorkshopRng};
use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, VecDeque};

const CHOICE_TELEPORT: i64 = 7;
const CHOICE_SCRAP_PAY_SHOW: i64 = 27;

const BATTLE_NORMAL: i64 = 1;
const BATTLE_ELITE: i64 = 2;
const BATTLE_BOSS: i64 = 4;
const REST: i64 = 16;
const INCIDENT: i64 = 32;
const WISH: i64 = 512;
const SACRIFICE: i64 = 1024;
const SHOP: i64 = 4096;
const PORTAL: i64 = 8192;
const DUEL: i64 = 262_144;
const SECRET_SHOP: i64 = 2_097_152;
const TUNNEL: i64 = 4_194_304;
const VISIBLE_END: i64 = 8_388_608;
const VISIBLE_PATH: i64 = 16_777_216;
const EMERGENCY_AID: i64 = 33_554_432;
const RAIN_VIEW: i64 = 67_108_864;
const RESIDENT: i64 = 134_217_728;
const GLADE: i64 = 268_435_456;

#[derive(Clone, Copy)]
struct Template {
    families: &'static [usize],
    action: i64,
    start: (usize, usize),
    slots: &'static [(usize, usize)],
    fixed: &'static [((usize, usize), i64)],
    edges: &'static [((usize, usize), (usize, usize))],
}

// Hidden-zone constructions are the Rogue 6 treehole templates from DoctorateTs
// blackstream-data.ts; portal selection follows blackstream-model.ts metadata.
const TEMPLATES: &[Template] = &[
    Template {
        families: &[1, 2, 3, 4],
        action: 2,
        start: (3, 0),
        slots: &[(0, 0), (1, 0), (2, 0), (3, 0), (4, 0), (5, 0), (6, 0)],
        fixed: &[],
        edges: &[
            ((0, 0), (1, 0)),
            ((1, 0), (2, 0)),
            ((2, 0), (3, 0)),
            ((3, 0), (4, 0)),
            ((4, 0), (5, 0)),
            ((5, 0), (6, 0)),
        ],
    },
    Template {
        families: &[1, 2, 3, 4],
        action: 2,
        start: (3, 3),
        slots: &[
            (3, 0),
            (2, 1),
            (3, 1),
            (1, 2),
            (2, 2),
            (3, 2),
            (0, 3),
            (1, 3),
            (2, 3),
            (3, 3),
        ],
        fixed: &[],
        edges: &[
            ((3, 0), (3, 1)),
            ((2, 1), (3, 1)),
            ((2, 1), (2, 2)),
            ((3, 1), (3, 2)),
            ((1, 2), (2, 2)),
            ((1, 2), (1, 3)),
            ((2, 2), (3, 2)),
            ((2, 2), (2, 3)),
            ((3, 2), (3, 3)),
            ((0, 3), (1, 3)),
            ((1, 3), (2, 3)),
            ((2, 3), (3, 3)),
        ],
    },
    Template {
        families: &[1, 2, 3, 4],
        action: 2,
        start: (1, 1),
        slots: &[
            (0, 0),
            (1, 0),
            (2, 0),
            (0, 1),
            (1, 1),
            (2, 1),
            (0, 2),
            (1, 2),
            (2, 2),
        ],
        fixed: &[],
        edges: &[
            ((0, 0), (1, 0)),
            ((0, 0), (0, 1)),
            ((1, 0), (2, 0)),
            ((1, 0), (1, 1)),
            ((2, 0), (2, 1)),
            ((0, 1), (1, 1)),
            ((0, 1), (0, 2)),
            ((1, 1), (2, 1)),
            ((1, 1), (1, 2)),
            ((2, 1), (2, 2)),
            ((0, 2), (1, 2)),
            ((1, 2), (2, 2)),
        ],
    },
    Template {
        families: &[1, 2, 3, 4],
        action: 3,
        start: (0, 1),
        slots: &[
            (1, 0),
            (2, 0),
            (0, 1),
            (1, 1),
            (2, 1),
            (3, 1),
            (4, 1),
            (1, 2),
            (2, 2),
        ],
        fixed: &[],
        edges: &[
            ((1, 0), (2, 0)),
            ((1, 0), (1, 1)),
            ((2, 0), (2, 1)),
            ((0, 1), (1, 1)),
            ((1, 1), (2, 1)),
            ((1, 1), (1, 2)),
            ((2, 1), (3, 1)),
            ((2, 1), (2, 2)),
            ((3, 1), (4, 1)),
            ((1, 2), (2, 2)),
        ],
    },
    Template {
        families: &[5],
        action: 2,
        start: (2, 3),
        slots: &[
            (0, 0),
            (1, 0),
            (2, 0),
            (3, 0),
            (4, 0),
            (0, 1),
            (1, 1),
            (2, 1),
            (3, 1),
            (4, 1),
            (0, 2),
            (1, 2),
            (2, 2),
            (3, 2),
            (4, 2),
            (2, 3),
        ],
        fixed: &[],
        edges: &[
            ((0, 0), (1, 0)),
            ((0, 0), (0, 1)),
            ((1, 0), (2, 0)),
            ((1, 0), (1, 1)),
            ((2, 0), (3, 0)),
            ((2, 0), (2, 1)),
            ((3, 0), (4, 0)),
            ((3, 0), (3, 1)),
            ((4, 0), (4, 1)),
            ((0, 1), (1, 1)),
            ((0, 1), (0, 2)),
            ((1, 1), (2, 1)),
            ((1, 1), (1, 2)),
            ((2, 1), (3, 1)),
            ((2, 1), (2, 2)),
            ((3, 1), (4, 1)),
            ((3, 1), (3, 2)),
            ((4, 1), (4, 2)),
            ((0, 2), (1, 2)),
            ((1, 2), (2, 2)),
            ((2, 2), (3, 2)),
            ((2, 2), (2, 3)),
            ((3, 2), (4, 2)),
        ],
    },
    Template {
        families: &[6],
        action: 2,
        start: (0, 0),
        slots: &[
            (0, 0),
            (1, 0),
            (2, 0),
            (0, 1),
            (1, 1),
            (2, 1),
            (3, 1),
            (4, 1),
            (0, 2),
            (1, 2),
            (2, 2),
            (3, 2),
            (4, 2),
            (0, 3),
            (1, 3),
            (2, 3),
            (3, 3),
            (4, 3),
            (1, 4),
            (2, 4),
            (3, 4),
            (4, 4),
        ],
        fixed: &[((2, 2), RESIDENT)],
        edges: &[
            ((0, 0), (1, 0)),
            ((0, 0), (0, 1)),
            ((1, 0), (2, 0)),
            ((1, 0), (1, 1)),
            ((2, 0), (2, 1)),
            ((0, 1), (1, 1)),
            ((0, 1), (0, 2)),
            ((1, 1), (2, 1)),
            ((1, 1), (1, 2)),
            ((2, 1), (3, 1)),
            ((2, 1), (2, 2)),
            ((3, 1), (4, 1)),
            ((3, 1), (3, 2)),
            ((4, 1), (4, 2)),
            ((0, 2), (1, 2)),
            ((0, 2), (0, 3)),
            ((1, 2), (2, 2)),
            ((1, 2), (1, 3)),
            ((2, 2), (3, 2)),
            ((2, 2), (2, 3)),
            ((3, 2), (4, 2)),
            ((3, 2), (3, 3)),
            ((4, 2), (4, 3)),
            ((0, 3), (1, 3)),
            ((1, 3), (2, 3)),
            ((1, 3), (1, 4)),
            ((2, 3), (3, 3)),
            ((2, 3), (2, 4)),
            ((3, 3), (4, 3)),
            ((3, 3), (3, 4)),
            ((4, 3), (4, 4)),
            ((1, 4), (2, 4)),
            ((2, 4), (3, 4)),
            ((3, 4), (4, 4)),
        ],
    },
    Template {
        families: &[7],
        action: 2,
        start: (0, 1),
        slots: &[
            (0, 0),
            (1, 0),
            (2, 0),
            (3, 0),
            (4, 0),
            (0, 1),
            (1, 1),
            (2, 1),
            (3, 1),
            (4, 1),
        ],
        fixed: &[((4, 0), SHOP)],
        edges: &[
            ((0, 0), (1, 0)),
            ((0, 0), (0, 1)),
            ((1, 0), (2, 0)),
            ((1, 0), (1, 1)),
            ((2, 0), (3, 0)),
            ((2, 0), (2, 1)),
            ((3, 0), (4, 0)),
            ((3, 0), (3, 1)),
            ((4, 0), (4, 1)),
            ((0, 1), (1, 1)),
            ((1, 1), (2, 1)),
            ((2, 1), (3, 1)),
            ((3, 1), (4, 1)),
        ],
    },
    Template {
        families: &[8],
        action: 2,
        start: (0, 0),
        slots: &[(0, 0), (1, 0), (2, 0), (3, 0), (4, 0), (5, 0)],
        fixed: &[],
        edges: &[
            ((0, 0), (1, 0)),
            ((1, 0), (2, 0)),
            ((2, 0), (3, 0)),
            ((3, 0), (4, 0)),
            ((4, 0), (5, 0)),
        ],
    },
    Template {
        families: &[9],
        action: 2,
        start: (0, 1),
        slots: &[
            (0, 0),
            (1, 0),
            (2, 0),
            (0, 1),
            (1, 1),
            (2, 1),
            (0, 2),
            (1, 2),
            (2, 2),
        ],
        fixed: &[],
        edges: &[
            ((0, 0), (1, 0)),
            ((0, 0), (0, 1)),
            ((1, 0), (2, 0)),
            ((2, 0), (2, 1)),
            ((0, 1), (1, 1)),
            ((0, 1), (0, 2)),
            ((1, 1), (2, 1)),
            ((2, 1), (2, 2)),
            ((0, 2), (1, 2)),
            ((1, 2), (2, 2)),
        ],
    },
];

#[derive(Clone, Copy)]
struct TypeRule {
    kind: i64,
    min_distance: usize,
    max_distance: usize,
    max_count: Option<usize>,
}

// Rogue 6 layer-six distance/count rules, in content-table order. The TS portal
// generator calls pickTypeByRules with an empty count map for every open slot.
const PORTAL_RULES: &[TypeRule] = &[
    TypeRule {
        kind: PORTAL,
        min_distance: 3,
        max_distance: 8,
        max_count: Some(1),
    },
    TypeRule {
        kind: DUEL,
        min_distance: 2,
        max_distance: 4,
        max_count: Some(1),
    },
    TypeRule {
        kind: SHOP,
        min_distance: 1,
        max_distance: usize::MAX,
        max_count: Some(2),
    },
    TypeRule {
        kind: SECRET_SHOP,
        min_distance: 2,
        max_distance: usize::MAX,
        max_count: Some(2),
    },
    TypeRule {
        kind: GLADE,
        min_distance: 2,
        max_distance: usize::MAX,
        max_count: Some(16),
    },
    TypeRule {
        kind: BATTLE_NORMAL,
        min_distance: 1,
        max_distance: usize::MAX,
        max_count: Some(5),
    },
    TypeRule {
        kind: BATTLE_ELITE,
        min_distance: 3,
        max_distance: usize::MAX,
        max_count: Some(5),
    },
    TypeRule {
        kind: BATTLE_BOSS,
        min_distance: 5,
        max_distance: usize::MAX,
        max_count: Some(1),
    },
    TypeRule {
        kind: RESIDENT,
        min_distance: 4,
        max_distance: usize::MAX,
        max_count: Some(1),
    },
    TypeRule {
        kind: REST,
        min_distance: 2,
        max_distance: usize::MAX,
        max_count: Some(2),
    },
    TypeRule {
        kind: INCIDENT,
        min_distance: 1,
        max_distance: usize::MAX,
        max_count: Some(4),
    },
    TypeRule {
        kind: WISH,
        min_distance: 1,
        max_distance: usize::MAX,
        max_count: Some(6),
    },
    TypeRule {
        kind: SACRIFICE,
        min_distance: 2,
        max_distance: usize::MAX,
        max_count: Some(2),
    },
    TypeRule {
        kind: EMERGENCY_AID,
        min_distance: 3,
        max_distance: 5,
        max_count: Some(1),
    },
    TypeRule {
        kind: TUNNEL,
        min_distance: 1,
        max_distance: usize::MAX,
        max_count: Some(2),
    },
    TypeRule {
        kind: RAIN_VIEW,
        min_distance: 5,
        max_distance: 8,
        max_count: Some(1),
    },
];

fn portal_choice(detail: &Record<'_>, choice: &str) -> Option<(usize, usize)> {
    let selector = choice.strip_prefix("choice_ro6_portal")?;
    let (family, suffix) = selector.rsplit_once('_')?;
    let suffix = suffix.parse::<usize>().ok()?;
    let family = family
        .strip_suffix('a')
        .or_else(|| family.strip_suffix('b'))
        .unwrap_or(family);
    if family.is_empty() || !family.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let family = family.parse::<usize>().ok()?;
    if !(1..=9).contains(&family) {
        return None;
    }
    let choice_type = find_choice_type(detail, choice)?;
    match suffix {
        1..=3 if choice_type == CHOICE_SCRAP_PAY_SHOW => Some((family, suffix)),
        4 if choice_type == CHOICE_TELEPORT => Some((family, suffix)),
        _ => None,
    }
}

fn find_choice_type(detail: &Record<'_>, choice: &str) -> Option<i64> {
    let choices = detail.list("Choices")?;
    for index in 0..choices.len() {
        let entry = choices.table(index)?;
        if entry.str("Key") == Some(choice) {
            return entry.table("Value")?.i64("Type");
        }
    }
    None
}

pub(in crate::rlv2) fn resolve_target(
    detail: &Record<'_>,
    choice: &str,
) -> Option<(String, usize)> {
    let (family, _) = portal_choice(detail, choice)?;
    Some((format!("zone_portal_normal_{family}"), family))
}

fn contains_key(detail: &Record<'_>, list_name: &str, key: &str) -> bool {
    let Some(list) = detail.list(list_name) else {
        return false;
    };
    (0..list.len()).any(|index| list.table(index).and_then(|entry| entry.str("Key")) == Some(key))
}

fn random_index(rng: &mut SeededRng, len: usize) -> usize {
    ((rng.next_f64() * len as f64) as usize).min(len.saturating_sub(1))
}

fn pick_template(family: usize, rng: &mut SeededRng) -> Result<&'static Template, RuleError> {
    let candidates = TEMPLATES
        .iter()
        .filter(|template| template.families.contains(&family))
        .collect::<Vec<_>>();
    let index = random_index(rng, candidates.len());
    candidates
        .get(index)
        .copied()
        .ok_or_else(|| RuleError::internal("黑潭构造模板缺失"))
}

fn pick_variation(
    detail: &Record<'_>,
    family: usize,
    rng: &mut SeededRng,
) -> Result<String, RuleError> {
    let candidates = if family <= 4 {
        (1..=4)
            .map(|index| format!("variation_{index}"))
            .collect::<Vec<_>>()
    } else {
        vec![format!("variation_{family}")]
    };
    let available = candidates
        .into_iter()
        .filter(|key| contains_key(detail, "VariationData", key))
        .collect::<Vec<_>>();
    if available.is_empty() {
        return Err(RuleError::internal("黑潭乌托邦效果数据缺失"));
    }
    Ok(available[random_index(rng, available.len())].clone())
}

fn stage_ids(detail: &Record<'_>) -> Vec<String> {
    let mut ids = Vec::new();
    let Some(stages) = detail.list("Stages") else {
        return ids;
    };
    for index in 0..stages.len() {
        if let Some(id) = stages.table(index).and_then(|entry| entry.str("Key")) {
            ids.push(id.to_string());
        }
    }
    ids
}

fn distances(template: &Template) -> BTreeMap<(usize, usize), usize> {
    let mut adjacent = BTreeMap::<(usize, usize), Vec<(usize, usize)>>::new();
    for &(a, b) in template.edges {
        adjacent.entry(a).or_default().push(b);
        adjacent.entry(b).or_default().push(a);
    }
    let mut result = BTreeMap::from([(template.start, 0)]);
    let mut pending = VecDeque::from([template.start]);
    while let Some(node) = pending.pop_front() {
        let next_distance = result[&node] + 1;
        for &next in adjacent.get(&node).into_iter().flatten() {
            if let std::collections::btree_map::Entry::Vacant(entry) = result.entry(next) {
                entry.insert(next_distance);
                pending.push_back(next);
            }
        }
    }
    result
}

fn pick_type(distance: usize, rng: &mut SeededRng) -> i64 {
    let candidates = PORTAL_RULES
        .iter()
        .filter(|rule| distance >= rule.min_distance && distance <= rule.max_distance)
        .collect::<Vec<_>>();
    let under_limit = candidates
        .iter()
        .copied()
        .filter(|rule| rule.max_count.is_none_or(|max| 0 < max))
        .collect::<Vec<_>>();
    let pool = if under_limit.is_empty() {
        candidates
    } else {
        under_limit
    };
    pool.get(random_index(rng, pool.len()))
        .map(|rule| rule.kind)
        .unwrap_or(GLADE)
}

fn is_shop(kind: i64) -> bool {
    matches!(kind, SHOP | SECRET_SHOP | EMERGENCY_AID)
}

fn is_battle(kind: i64) -> bool {
    matches!(
        kind,
        BATTLE_NORMAL | BATTLE_ELITE | BATTLE_BOSS | RESIDENT | DUEL
    )
}

fn is_initially_lit(kind: i64) -> bool {
    matches!(kind, BATTLE_BOSS | TUNNEL | RAIN_VIEW)
}

fn is_map_initially_visible(kind: i64) -> bool {
    kind == GLADE || is_initially_lit(kind)
}

fn is_revisitable(kind: i64) -> bool {
    matches!(
        kind,
        SHOP | SECRET_SHOP | EMERGENCY_AID | GLADE | VISIBLE_END | VISIBLE_PATH | TUNNEL
    )
}

fn build_zones(
    template: &Template,
    zone_key: i64,
    zone_id: &str,
    variation: &str,
    stages: &[String],
    rng: &mut SeededRng,
) -> (Value, Value) {
    let dist = distances(template);
    let mut kinds = BTreeMap::from([(template.start, GLADE)]);
    for &(slot, kind) in template.fixed {
        kinds.insert(slot, kind);
    }
    for &slot in template.slots {
        if kinds.contains_key(&slot) {
            continue;
        }
        let kind = dist
            .get(&slot)
            .map(|distance| pick_type(*distance, rng))
            .unwrap_or(GLADE);
        kinds.insert(slot, kind);
    }

    let mut adjacent = BTreeMap::<(usize, usize), Vec<(usize, usize)>>::new();
    for &(a, b) in template.edges {
        adjacent.entry(a).or_default().push(b);
        adjacent.entry(b).or_default().push(a);
    }
    for neighbours in adjacent.values_mut() {
        neighbours.sort_unstable();
    }

    let mut module_nodes = Map::new();
    let mut map_nodes = Map::new();
    for (&(x, y), &kind) in &kinds {
        let id = format!("{}", x * 100 + y);
        let state = if (x, y) == template.start || is_initially_lit(kind) {
            2
        } else {
            0
        };
        let mut content = Map::new();
        if is_shop(kind) {
            content.insert("shop".into(), json!({ "goods": [] }));
        }
        module_nodes.insert(
            id.clone(),
            json!({ "content": Value::Object(content), "state": state, "show": true }),
        );

        let initial_show = (x, y) == template.start
            || is_map_initially_visible(kind)
            || adjacent
                .get(&template.start)
                .is_some_and(|nodes| nodes.contains(&(x, y)));
        let visibility = if initial_show {
            0
        } else if is_battle(kind) {
            2
        } else {
            1
        };
        let next = adjacent
            .get(&(x, y))
            .into_iter()
            .flatten()
            .map(|&(next_x, next_y)| json!({ "x": next_x, "y": next_y }))
            .collect::<Vec<_>>();
        let mut map_node = Map::new();
        map_node.insert("index".into(), json!(id));
        map_node.insert("pos".into(), json!({ "x": x, "y": y }));
        map_node.insert("next".into(), json!(next));
        map_node.insert("type".into(), json!(kind));
        map_node.insert("visibility".into(), json!(visibility));
        if is_battle(kind) && !stages.is_empty() {
            map_node.insert(
                "stage".into(),
                json!(stages[random_index(rng, stages.len())]),
            );
        }
        map_nodes.insert(id, Value::Object(map_node));
    }

    let module_zone = json!({ "nodes": Value::Object(module_nodes) });
    let map_zone = json!({
        "id": zone_id,
        "index": zone_key,
        "nodes": Value::Object(map_nodes),
        "variation": [variation],
        "type": 0,
    });
    (module_zone, map_zone)
}

// The caller validates and consumes MOVE scrap for choices 1-3, then owns the
// selected scene's pending-event removal and PENDING transition.
pub(in crate::rlv2) fn enter(
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    choice: &str,
    zone_key: i64,
    now: i64,
) -> Result<(), RuleError> {
    if current.pointer("/game/theme").and_then(Value::as_str) != Some("rogue_6") {
        return Err(RuleError::bad_request("黑潭仅适用于 rogue_6"));
    }
    let (family, _) = portal_choice(detail, choice)
        .ok_or_else(|| RuleError::bad_request("该选项不是黑潭入口"))?;
    if !(3000..3900).contains(&zone_key) {
        return Err(RuleError::bad_request("黑潭区域索引无效"));
    }
    let zone_key_str = zone_key.to_string();
    let module_key = format!("zone_{zone_key}");
    let grid = current
        .pointer("/module/gridZone")
        .ok_or_else(|| RuleError::bad_request("当前对局没有网格区域模块"))?;
    if grid.get("zones").and_then(Value::as_object).is_none()
        || current
            .pointer("/map/zones")
            .and_then(Value::as_object)
            .is_none()
    {
        return Err(RuleError::bad_request("当前网格区域数据无效"));
    }
    if grid
        .pointer("/portal/active")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return Err(RuleError::bad_request("当前已在黑潭中"));
    }
    if grid.pointer(&format!("/zones/{module_key}")).is_some()
        || current
            .pointer(&format!("/map/zones/{zone_key_str}"))
            .is_some()
    {
        return Err(RuleError::bad_request("黑潭区域索引已占用"));
    }

    let cursor = player
        .pointer("/cursor")
        .ok_or_else(|| RuleError::bad_request("当前玩家位置无效"))?;
    let return_zone = cursor
        .get("zone")
        .and_then(Value::as_i64)
        .ok_or_else(|| RuleError::bad_request("当前玩家区域无效"))?;
    let position = cursor
        .get("position")
        .ok_or_else(|| RuleError::bad_request("当前玩家位置无效"))?;
    let return_x = position
        .get("x")
        .and_then(Value::as_i64)
        .filter(|value| *value >= 0)
        .ok_or_else(|| RuleError::bad_request("当前玩家坐标无效"))?;
    let return_y = position
        .get("y")
        .and_then(Value::as_i64)
        .filter(|value| (0..100).contains(value))
        .ok_or_else(|| RuleError::bad_request("当前玩家坐标无效"))?;
    let return_node = return_x
        .checked_mul(100)
        .and_then(|value| value.checked_add(return_y))
        .ok_or_else(|| RuleError::bad_request("当前玩家坐标溢出"))?;
    let return_step_remain = grid.get("stepRemain").and_then(Value::as_i64).unwrap_or(20);

    let random_seed = seed(
        now,
        "rogue_6",
        &format!("gridZone|portal|{choice}|{zone_key}"),
    );
    let mut rng = SeededRng::new(random_seed);
    let variation = pick_variation(detail, family, &mut rng)?;
    let template = pick_template(family, &mut rng)?;
    let stages = stage_ids(detail);
    let (module_zone, map_zone) = build_zones(
        template,
        zone_key,
        &format!("zone_portal_normal_{family}"),
        &variation,
        &stages,
        &mut rng,
    );
    let (start_x, start_y) = template.start;
    let portal = json!({
        "active": true,
        "returnZone": return_zone,
        "returnNode": return_node.to_string(),
        "variation": variation,
        "zoneKey": zone_key_str,
        "family": family.to_string(),
        "returnStepRemain": return_step_remain,
    });

    let mut current_candidate = current.clone();
    let mut player_candidate = player.clone();
    current_candidate["module"]["gridZone"]["zones"][&module_key] = module_zone;
    current_candidate["module"]["gridZone"]["stepRemain"] = json!(template.action);
    current_candidate["module"]["gridZone"]["needConfirmStepZero"] = json!(true);
    current_candidate["module"]["gridZone"]["portal"] = portal;
    current_candidate["map"]["zones"][&zone_key_str] = map_zone;
    if let Some(source_node) = current_candidate.pointer_mut(&format!(
        "/module/gridZone/zones/zone_{return_zone}/nodes/{return_node}"
    )) {
        source_node["state"] = json!(2);
    }
    let cursor = player_candidate
        .pointer_mut("/cursor")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| RuleError::bad_request("当前玩家位置无效"))?;
    cursor.insert("zone".into(), json!(zone_key));
    cursor.insert("position".into(), json!({ "x": start_x, "y": start_y }));

    *current = current_candidate;
    *player = player_candidate;
    Ok(())
}

fn portal_zone_key(portal: &Value) -> Option<i64> {
    portal
        .get("zoneKey")
        .and_then(Value::as_str)
        .and_then(|key| key.parse::<i64>().ok())
}

pub(in crate::rlv2) fn is_portal(current: &Value, zone: i64) -> bool {
    current
        .pointer("/module/gridZone/portal")
        .is_some_and(|portal| {
            portal.get("active").and_then(Value::as_bool) == Some(true)
                && (portal_zone_key(portal) == Some(zone)
                    || portal.get("returnZone").and_then(Value::as_i64) == Some(zone))
        })
}

pub(in crate::rlv2) fn leave(
    current: &mut Value,
    player: &mut Value,
    zone: i64,
) -> Result<bool, RuleError> {
    if !is_portal(current, zone) {
        return Ok(false);
    }
    let portal = current
        .pointer("/module/gridZone/portal")
        .ok_or_else(|| RuleError::internal("黑潭状态缺失"))?;
    let return_zone = portal
        .get("returnZone")
        .and_then(Value::as_i64)
        .ok_or_else(|| RuleError::internal("黑潭返回区域缺失"))?;
    let return_node = portal
        .get("returnNode")
        .and_then(Value::as_str)
        .and_then(|value| value.parse::<i64>().ok())
        .filter(|value| *value >= 0)
        .ok_or_else(|| RuleError::internal("黑潭返回节点无效"))?;
    let return_step_remain = portal
        .get("returnStepRemain")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let portal_zone =
        portal_zone_key(portal).ok_or_else(|| RuleError::internal("黑潭区域索引无效"))?;
    let zone_key = portal_zone.to_string();
    let module_key = format!("zone_{portal_zone}");
    let mut current_candidate = current.clone();
    let mut player_candidate = player.clone();

    if let Some(zones) = current_candidate
        .pointer_mut("/map/zones")
        .and_then(Value::as_object_mut)
    {
        zones.remove(&zone_key);
    }
    if let Some(zones) = current_candidate
        .pointer_mut("/module/gridZone/zones")
        .and_then(Value::as_object_mut)
    {
        zones.remove(&module_key);
    }
    if let Some(grid) = current_candidate
        .pointer_mut("/module/gridZone")
        .and_then(Value::as_object_mut)
    {
        grid.remove("portal");
    }
    current_candidate["module"]["gridZone"]["stepRemain"] = json!(return_step_remain);
    current_candidate["module"]["gridZone"]["needConfirmStepZero"] = json!(true);
    let cursor = player_candidate
        .pointer_mut("/cursor")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| RuleError::bad_request("当前玩家位置无效"))?;
    cursor.insert("zone".into(), json!(return_zone));
    cursor.insert(
        "position".into(),
        json!({ "x": return_node / 100, "y": return_node % 100 }),
    );
    let has_pending = player_candidate
        .get("pending")
        .and_then(Value::as_array)
        .is_some_and(|pending| !pending.is_empty());
    player_candidate["state"] = json!(if has_pending { "PENDING" } else { "WAIT_MOVE" });

    *current = current_candidate;
    *player = player_candidate;
    Ok(true)
}

fn route_nodes(route: &Value) -> Result<Vec<String>, RuleError> {
    let nodes = route
        .as_array()
        .filter(|nodes| !nodes.is_empty() && nodes.len() <= 256)
        .ok_or_else(|| RuleError::bad_request("网格路线无效"))?;
    nodes
        .iter()
        .map(|node| {
            let id = node
                .as_str()
                .ok_or_else(|| RuleError::bad_request("网格节点索引无效"))?;
            if !id.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(RuleError::bad_request("网格节点索引无效"));
            }
            Ok(id.to_string())
        })
        .collect()
}

fn prepare_route(
    state: &mut PlayerState,
    route: &Value,
) -> Result<(Vec<String>, i64, String, String, i64), RuleError> {
    let ids = route_nodes(route)?;
    let player = state
        .get(&["rlv2", "current", "player"])
        .ok_or_else(|| RuleError::bad_request("当前没有进行中的集成战略对局"))?;
    if player.get("state").and_then(Value::as_str) != Some("WAIT_MOVE")
        || player
            .get("pending")
            .and_then(Value::as_array)
            .is_some_and(|pending| !pending.is_empty())
    {
        return Err(RuleError::bad_request("当前不处于网格移动状态"));
    }
    let zone = player
        .pointer("/cursor/zone")
        .and_then(Value::as_i64)
        .ok_or_else(|| RuleError::bad_request("当前区域无效"))?;
    let position = player
        .pointer("/cursor/position")
        .ok_or_else(|| RuleError::bad_request("当前网格位置无效"))?;
    let mut previous = format!(
        "{}",
        position.get("x").and_then(Value::as_i64).unwrap_or(-1) * 100
            + position.get("y").and_then(Value::as_i64).unwrap_or(-1)
    );
    if previous.starts_with('-') {
        return Err(RuleError::bad_request("当前网格位置无效"));
    }
    let current = state
        .get(&["rlv2", "current"])
        .ok_or_else(|| RuleError::bad_request("当前对局状态缺失"))?;
    if current.pointer("/game/theme").and_then(Value::as_str) != Some("rogue_6") {
        return Err(RuleError::bad_request("网格区域仅适用于 rogue_6"));
    }
    let portal = current
        .pointer("/module/gridZone/portal/active")
        .and_then(Value::as_bool)
        == Some(true);
    let map_key = if portal {
        current
            .pointer("/module/gridZone/portal/zoneKey")
            .and_then(Value::as_str)
            .ok_or_else(|| RuleError::bad_request("黑潭区域状态缺失"))?
            .to_string()
    } else {
        zone.to_string()
    };
    let module_key = format!("zone_{map_key}");
    let zone_map = current
        .pointer(&format!("/map/zones/{map_key}"))
        .ok_or_else(|| RuleError::bad_request("当前网格地图不存在"))?;
    let module_zone = current
        .pointer(&format!("/module/gridZone/zones/{module_key}"))
        .ok_or_else(|| RuleError::bad_request("当前网格节点状态不存在"))?;
    let grid_nodes = module_zone
        .pointer("/nodes")
        .and_then(Value::as_object)
        .ok_or_else(|| RuleError::bad_request("当前网格节点状态无效"))?;
    let map_nodes = zone_map
        .pointer("/nodes")
        .and_then(Value::as_object)
        .ok_or_else(|| RuleError::bad_request("当前网格地图节点无效"))?;
    let mut previous_is_start = true;
    for id in &ids {
        let node = map_nodes
            .get(id)
            .ok_or_else(|| RuleError::bad_request("路线包含不存在的网格节点"))?;
        if !grid_nodes.contains_key(id) {
            return Err(RuleError::bad_request("路线包含不存在的网格节点状态"));
        }
        if id != &previous {
            let from = map_nodes
                .get(&previous)
                .ok_or_else(|| RuleError::bad_request("当前网格节点不存在"))?;
            let target_x = node.pointer("/pos/x").and_then(Value::as_i64).unwrap_or(-1);
            let target_y = node.pointer("/pos/y").and_then(Value::as_i64).unwrap_or(-1);
            let adjacent = from
                .get("next")
                .and_then(Value::as_array)
                .is_some_and(|next| {
                    next.iter().any(|edge| {
                        edge.get("x").and_then(Value::as_i64) == Some(target_x)
                            && edge.get("y").and_then(Value::as_i64) == Some(target_y)
                    })
                });
            if !adjacent {
                return Err(RuleError::bad_request("网格路线包含不可达节点"));
            }
            let previous_node = grid_nodes
                .get(&previous)
                .ok_or_else(|| RuleError::bad_request("当前网格节点状态缺失"))?;
            let previous_kind = previous_node
                .pointer("/content/kind")
                .and_then(Value::as_i64)
                .or_else(|| {
                    map_nodes
                        .get(&previous)
                        .and_then(|node| node.get("type"))
                        .and_then(Value::as_i64)
                })
                .unwrap_or(0);
            if !previous_is_start
                && previous_node.get("state").and_then(Value::as_i64) != Some(2)
                && previous_kind != GLADE
            {
                return Err(RuleError::bad_request("网格路线经过尚未解锁的节点"));
            }
        }
        previous = id.clone();
        previous_is_start = false;
    }
    let step_remain = current
        .pointer("/module/gridZone/stepRemain")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if step_remain < ids.len() as i64 {
        return Err(RuleError::bad_request("黑潭行动力不足"));
    }
    Ok((ids, zone, map_key, module_key, step_remain))
}

fn enable_temporary_edge(
    state: &mut PlayerState,
    zone_key: &str,
    from_id: &str,
    to_id: &str,
) -> Result<Value, RuleError> {
    let mut map = state
        .get(&["rlv2", "current", "map"])
        .ok_or_else(|| RuleError::bad_request("当前地图缺失"))?;
    let target = map
        .pointer(&format!("/zones/{zone_key}/nodes/{to_id}/pos"))
        .cloned()
        .ok_or_else(|| RuleError::bad_request("目标网格节点不存在"))?;
    let from = map
        .pointer_mut(&format!("/zones/{zone_key}/nodes/{from_id}"))
        .ok_or_else(|| RuleError::bad_request("当前网格节点不存在"))?;
    let original = from.get("next").cloned().unwrap_or_else(|| json!([]));
    let next = from
        .get_mut("next")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| RuleError::bad_request("当前网格出边无效"))?;
    let x = target.get("x").and_then(Value::as_i64).unwrap_or(-1);
    let y = target.get("y").and_then(Value::as_i64).unwrap_or(-1);
    if !next.iter().any(|edge| {
        edge.get("x").and_then(Value::as_i64) == Some(x)
            && edge.get("y").and_then(Value::as_i64) == Some(y)
    }) {
        next.push(json!({"x":x,"y":y}));
    }
    state.set_value(&["rlv2", "current", "map"], map)?;
    Ok(original)
}

fn finish_grid_route(
    state: &mut PlayerState,
    now: i64,
    ids: &[String],
    zone: i64,
    map_key: &str,
    module_key: &str,
    step_remain: i64,
    from_id: &str,
    original_next: Value,
) -> Result<(), RuleError> {
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Err(RuleError::bad_request("当前对局状态缺失"));
    };
    let mut map = current
        .get("map")
        .cloned()
        .ok_or_else(|| RuleError::bad_request("当前地图缺失"))?;
    if let Some(node) = map.pointer_mut(&format!("/zones/{map_key}/nodes/{from_id}")) {
        node["next"] = original_next;
    }
    let mut passed = vec![from_id.to_string()];
    passed.extend(ids.iter().take(ids.len().saturating_sub(1)).cloned());
    passed.sort();
    passed.dedup();
    for id in passed {
        let kind = current
            .pointer(&format!(
                "/module/gridZone/zones/{module_key}/nodes/{id}/content/kind"
            ))
            .and_then(Value::as_i64)
            .or_else(|| {
                map.pointer(&format!("/zones/{map_key}/nodes/{id}/type"))
                    .and_then(Value::as_i64)
            })
            .unwrap_or(GLADE);
        if !is_revisitable(kind) {
            if let Some(node) = map.pointer_mut(&format!("/zones/{map_key}/nodes/{id}")) {
                node["type"] = json!(GLADE);
                node["visibility"] = json!(0);
                node.as_object_mut().map(|node| node.remove("stage"));
            }
            if let Some(node) =
                current.pointer_mut(&format!("/module/gridZone/zones/{module_key}/nodes/{id}"))
            {
                node["content"] = json!({"kind": GLADE});
                node["state"] = json!(2);
            }
        }
    }
    for id in ids {
        if let Some(node) = map.pointer_mut(&format!("/zones/{map_key}/nodes/{id}")) {
            node["fts"] = json!(now);
        }
        if let Some(node) =
            current.pointer_mut(&format!("/module/gridZone/zones/{module_key}/nodes/{id}"))
        {
            node["state"] = json!(2);
        }
        if let Some(node) = map.pointer_mut(&format!("/zones/{map_key}/nodes/{id}")) {
            node["visibility"] = json!(0);
        }
    }
    current["map"] = map.clone();
    let mut player = current
        .get("player")
        .cloned()
        .ok_or_else(|| RuleError::bad_request("当前玩家状态缺失"))?;
    let mut trace = player
        .get("trace")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if let Some(last) = ids.last().and_then(|id| id.parse::<i64>().ok()) {
        let is_grid_target = trace.last().is_some_and(|entry| {
            entry.get("zone").and_then(Value::as_i64) == Some(zone)
                && entry.pointer("/position/x").and_then(Value::as_i64) == Some(last / 100)
                && entry.pointer("/position/y").and_then(Value::as_i64) == Some(last % 100)
        });
        if is_grid_target {
            trace.pop();
        }
    }
    for id in ids {
        let index = id.parse::<i64>().unwrap_or(0);
        trace.push(json!({"zone":zone,"position":{"x":index/100,"y":index%100}}));
    }
    player["trace"] = Value::Array(trace);
    let remain = step_remain.saturating_sub(ids.len() as i64);
    current["module"]["gridZone"]["stepRemain"] = json!(remain);
    current["map"] = map;
    current["player"] = player.clone();
    if remain == 0
        && current
            .pointer("/module/gridZone/portal/active")
            .and_then(Value::as_bool)
            == Some(true)
    {
        leave(&mut current, &mut player, zone)?;
    }
    if let Some(map) = current.get("map").cloned() {
        state.set_value(&["rlv2", "current", "map"], map)?;
    }
    state.set_value(&["rlv2", "current", "module"], current["module"].clone())?;
    state.set_value(&["rlv2", "current", "player"], player)?;
    Ok(())
}

pub(crate) fn move_to(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    route: &Value,
) -> Result<(), RuleError> {
    let (ids, zone, map_key, module_key, remain) = prepare_route(state, route)?;
    let last = ids.last().expect("validated route");
    let current = state
        .get(&["rlv2", "current"])
        .ok_or_else(|| RuleError::bad_request("当前对局状态缺失"))?;
    let kind = current
        .pointer(&format!(
            "/module/gridZone/zones/{module_key}/nodes/{last}/content/kind"
        ))
        .and_then(Value::as_i64)
        .or_else(|| {
            current
                .pointer(&format!("/map/zones/{map_key}/nodes/{last}/type"))
                .and_then(Value::as_i64)
        })
        .unwrap_or(0);
    if kind & 0b111 != 0 || kind == RESIDENT {
        return Err(RuleError::bad_request("战斗节点必须使用网格战斗入口"));
    }
    let from = current
        .pointer("/player/cursor/position")
        .and_then(|pos| {
            Some(format!(
                "{}",
                pos.get("x")?.as_i64()? * 100 + pos.get("y")?.as_i64()?
            ))
        })
        .ok_or_else(|| RuleError::bad_request("当前网格位置无效"))?;
    let to = current
        .pointer(&format!("/map/zones/{map_key}/nodes/{last}/pos"))
        .cloned()
        .ok_or_else(|| RuleError::bad_request("目标网格节点不存在"))?;
    let original_next = enable_temporary_edge(state, &map_key, &from, last)?;
    if matches!(kind, GLADE | TUNNEL) {
        let mut player = state
            .get(&["rlv2", "current", "player"])
            .ok_or_else(|| RuleError::bad_request("当前玩家状态缺失"))?;
        player["cursor"]["position"] = to;
        player["state"] = json!("WAIT_MOVE");
        state.set_value(&["rlv2", "current", "player"], player)?;
    } else {
        super::super::exploration::move_to(state, pkg, now, &to)?;
    }
    finish_grid_route(
        state,
        now,
        &ids,
        zone,
        &map_key,
        &module_key,
        remain,
        &from,
        original_next,
    )
}

pub(crate) fn move_and_battle_start(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    route: &Value,
    stage_id: &str,
    _squad: &Value,
    battle_id: &str,
) -> Result<(), RuleError> {
    let (ids, zone, map_key, module_key, remain) = prepare_route(state, route)?;
    let last = ids.last().expect("validated route");
    let current = state
        .get(&["rlv2", "current"])
        .ok_or_else(|| RuleError::bad_request("当前对局状态缺失"))?;
    let kind = current
        .pointer(&format!(
            "/module/gridZone/zones/{module_key}/nodes/{last}/content/kind"
        ))
        .and_then(Value::as_i64)
        .or_else(|| {
            current
                .pointer(&format!("/map/zones/{map_key}/nodes/{last}/type"))
                .and_then(Value::as_i64)
        })
        .unwrap_or(0);
    if kind & 0b111 == 0 && kind != RESIDENT {
        return Err(RuleError::bad_request("目标节点不是战斗节点"));
    }
    let from = current
        .pointer("/player/cursor/position")
        .and_then(|pos| {
            Some(format!(
                "{}",
                pos.get("x")?.as_i64()? * 100 + pos.get("y")?.as_i64()?
            ))
        })
        .ok_or_else(|| RuleError::bad_request("当前网格位置无效"))?;
    let to = current
        .pointer(&format!("/map/zones/{map_key}/nodes/{last}/pos"))
        .cloned()
        .ok_or_else(|| RuleError::bad_request("目标网格节点不存在"))?;
    if let Some(expected) = current
        .pointer(&format!("/map/zones/{map_key}/nodes/{last}/stage"))
        .and_then(Value::as_str)
    {
        if !stage_id.is_empty() && stage_id != expected {
            return Err(RuleError::bad_request("请求关卡与网格战斗节点不匹配"));
        }
    }
    let original_next = enable_temporary_edge(state, &map_key, &from, last)?;
    super::super::battle::move_and_battle_start(state, pkg, now, &to)?;
    finish_grid_route(
        state,
        now,
        &ids,
        zone,
        &map_key,
        &module_key,
        remain,
        &from,
        original_next,
    )?;
    if let Some(mut battle) = crate::ext::ext_get(state, &["rlv2", "battle"]) {
        battle["battleId"] = json!(battle_id);
        crate::ext::ext_set(state, &["rlv2", "battle"], battle)?;
    }
    Ok(())
}

pub(crate) fn empty_step(state: &mut PlayerState) -> Result<(), RuleError> {
    let mut current = state
        .get(&["rlv2", "current"])
        .ok_or_else(|| RuleError::bad_request("当前没有进行中的集成战略对局"))?;
    let mut player = current
        .get("player")
        .cloned()
        .ok_or_else(|| RuleError::bad_request("当前玩家状态缺失"))?;
    if current.pointer("/game/theme").and_then(Value::as_str) != Some("rogue_6") {
        return Err(RuleError::bad_request("网格区域仅适用于 rogue_6"));
    }
    if player.get("state").and_then(Value::as_str) != Some("WAIT_MOVE")
        || player
            .get("pending")
            .and_then(Value::as_array)
            .is_some_and(|pending| !pending.is_empty())
    {
        return Err(RuleError::bad_request("当前不能消耗网格空步"));
    }
    let remain = current
        .pointer("/module/gridZone/stepRemain")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if remain <= 0 {
        return Err(RuleError::bad_request("网格行动力不足"));
    }
    current["module"]["gridZone"]["stepRemain"] = json!(remain - 1);
    player["state"] = json!("WAIT_MOVE");
    if remain == 1
        && current
            .pointer("/module/gridZone/portal/active")
            .and_then(Value::as_bool)
            == Some(true)
    {
        let zone = player
            .pointer("/cursor/zone")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        leave(&mut current, &mut player, zone)?;
    }
    state.set_value(&["rlv2", "current", "module"], current["module"].clone())?;
    if let Some(map) = current.get("map").cloned() {
        state.set_value(&["rlv2", "current", "map"], map)?;
    }
    state.set_value(&["rlv2", "current", "player"], player)?;
    Ok(())
}

pub(crate) fn read_step_zero(state: &mut PlayerState) -> Result<(), RuleError> {
    let mut current = state
        .get(&["rlv2", "current"])
        .ok_or_else(|| RuleError::bad_request("当前没有进行中的集成战略对局"))?;
    let player = current
        .get("player")
        .cloned()
        .ok_or_else(|| RuleError::bad_request("当前玩家状态缺失"))?;
    if current.pointer("/game/theme").and_then(Value::as_str) != Some("rogue_6") {
        return Err(RuleError::bad_request("网格区域仅适用于 rogue_6"));
    }
    current["module"]["gridZone"]["needConfirmStepZero"] = json!(false);
    state.set_value(&["rlv2", "current", "module"], current["module"].clone())?;
    let pending = player
        .get("pending")
        .and_then(Value::as_array)
        .is_some_and(|pending| !pending.is_empty());
    let mut player = player;
    player["state"] = json!(if pending { "PENDING" } else { "WAIT_MOVE" });
    state.set_value(&["rlv2", "current", "player"], player)?;
    Ok(())
}
