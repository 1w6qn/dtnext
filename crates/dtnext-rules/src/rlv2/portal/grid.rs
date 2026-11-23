use crate::RuleError;
use crate::rlv2::common::seed;
use crate::rlv2::scrap;
use crate::workshop_synth::{SeededRng, WorkshopRng};
use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const PORTAL_PATH: &[&str] = &["rlv2", "run", "gridPortal"];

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
        8 | SHOP | SECRET_SHOP | EMERGENCY_AID | GLADE | VISIBLE_END | VISIBLE_PATH | TUNNEL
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
    state: &mut PlayerState,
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
    if crate::ext::ext_get(state, PORTAL_PATH).is_some() {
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
        "returnZone": return_zone,
        "returnNode": return_node,
        "zoneKey": zone_key,
        "returnStepRemain": return_step_remain,
    });

    let mut current_candidate = current.clone();
    let mut player_candidate = player.clone();
    current_candidate["module"]["gridZone"]["zones"][&module_key] = module_zone;
    current_candidate["module"]["gridZone"]["stepRemain"] = json!(template.action);
    current_candidate["module"]["gridZone"]["needConfirmStepZero"] = json!(true);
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

    crate::ext::ext_set(state, PORTAL_PATH, portal)?;
    *current = current_candidate;
    *player = player_candidate;
    Ok(())
}

pub(in crate::rlv2) fn is_portal(state: &mut PlayerState, zone: i64) -> bool {
    crate::ext::ext_get_i64(state, &["rlv2", "run", "gridPortal", "zoneKey"]) == Some(zone)
}

pub(in crate::rlv2) fn leave(
    state: &mut PlayerState,
    current: &mut Value,
    player: &mut Value,
    zone: i64,
) -> Result<bool, RuleError> {
    let Some(portal) = crate::ext::ext_get(state, PORTAL_PATH)
        .filter(|portal| portal.get("zoneKey").and_then(Value::as_i64) == Some(zone))
    else {
        return Ok(false);
    };
    let return_zone = portal
        .get("returnZone")
        .and_then(Value::as_i64)
        .ok_or_else(|| RuleError::internal("黑潭返回区域缺失"))?;
    let return_node = portal
        .get("returnNode")
        .and_then(Value::as_i64)
        .filter(|value| *value >= 0)
        .ok_or_else(|| RuleError::internal("黑潭返回节点无效"))?;
    let return_step_remain = portal
        .get("returnStepRemain")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let zone_key = zone.to_string();
    let module_key = format!("zone_{zone}");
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

    state.remove_value_with_delta(&["rlv2", "current", "map", "zones", &zone_key])?;
    state.remove_value_with_delta(&[
        "rlv2",
        "current",
        "module",
        "gridZone",
        "zones",
        &module_key,
    ])?;
    crate::ext::ext_remove(state, PORTAL_PATH)?;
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
            if id.is_empty() || !id.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(RuleError::bad_request("网格节点索引无效"));
            }
            Ok(id.to_string())
        })
        .collect()
}

struct MovePlan {
    route: Vec<String>,
    zone: i64,
    map_key: String,
    module_key: String,
    origin: String,
    destination: Value,
    kind: i64,
    stage: Option<String>,
    remaining_ap: i64,
    vehicle: Option<VehicleMove>,
    hidden_before: BTreeSet<String>,
}

impl MovePlan {
    fn destination_id(&self) -> &str {
        self.route.last().expect("validated grid route")
    }

    fn opens_event(&self) -> bool {
        !matches!(self.kind, GLADE | TUNNEL | RAIN_VIEW)
    }
}

struct VehicleMove {
    inst_id: String,
    destination: String,
    cost: i64,
    change_kind: Option<i64>,
}

fn node_index(position: &Value) -> Option<i64> {
    let x = position.get("x")?.as_i64().filter(|x| *x >= 0)?;
    let y = position
        .get("y")?
        .as_i64()
        .filter(|y| (0..100).contains(y))?;
    x.checked_mul(100)?.checked_add(y)
}

fn node_kind(map_node: &Value, grid_node: &Value) -> Option<i64> {
    grid_node
        .pointer("/content/kind")
        .and_then(Value::as_i64)
        .or_else(|| map_node.get("type").and_then(Value::as_i64))
}

fn can_land(grid_node: &Value, kind: i64) -> bool {
    grid_node.get("resolved").and_then(Value::as_bool) != Some(true) || is_revisitable(kind)
}

fn has_pending(player: &Value) -> bool {
    player
        .get("pending")
        .and_then(Value::as_array)
        .is_some_and(|pending| !pending.is_empty())
}

fn accepts_vehicle_node(filter: &str, kind: i64) -> bool {
    let battle = matches!(kind, BATTLE_NORMAL | BATTLE_ELITE | BATTLE_BOSS | RESIDENT);
    match filter {
        "ALL" => true,
        "BATTLES" => battle,
        "EVENTS" => !battle && kind != GLADE,
        "EMPTY" => kind == GLADE,
        "BATTLE_SHOP" => matches!(kind, 8 | SHOP),
        "BATTLE_NORMAL" => kind == BATTLE_NORMAL,
        "BATTLE_ELITE" => kind == BATTLE_ELITE,
        "BATTLE_BOSS" => kind == BATTLE_BOSS,
        "BATTLE_SAVAGE" => kind == RESIDENT,
        "INCIDENT" => kind == INCIDENT,
        "SCRAP_SHOP" => kind == SECRET_SHOP,
        "FINAL" => kind == VISIBLE_END,
        "EVACUATE" => kind == VISIBLE_PATH,
        _ => false,
    }
}

fn plan_vehicle(
    pkg: &Package,
    current: &Value,
    now: i64,
    map_key: &str,
    origin: &str,
    position: &Value,
    requested: &[String],
    map_nodes: &Map<String, Value>,
    grid_nodes: &Map<String, Value>,
) -> Result<Option<VehicleMove>, RuleError> {
    let Some(active) = current.pointer("/module/scrap/activeVehicle") else {
        return Ok(None);
    };
    if active
        .get("isWalk")
        .is_some_and(|walk| walk.as_bool() == Some(true) || walk.as_i64() == Some(1))
    {
        return Ok(None);
    }
    let inst_id = active
        .get("instId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| RuleError::bad_request("当前载具实例无效"))?;
    let item = current["module"]["scrap"]["inventory"]
        .get(inst_id)
        .ok_or_else(|| RuleError::bad_request("当前载具已不在零件箱中"))?;
    let definition = item
        .get("id")
        .and_then(Value::as_str)
        .and_then(|id| scrap::move_definition(pkg, id))
        .ok_or_else(|| RuleError::bad_request("当前加工品不能用于移动"))?;
    let count = definition.i64("Count").unwrap_or(0);
    let used = item
        .get("useCnt")
        .and_then(Value::as_i64)
        .filter(|used| (0..count).contains(used))
        .ok_or_else(|| RuleError::bad_request("当前加工品没有可用次数"))?;
    let cost = definition.i64("Step").unwrap_or(0);
    if cost < 0 {
        return Err(RuleError::internal("加工品行动力配置无效"));
    }
    // 2.7.91 的该效果只配置 LAST_CHANCE；先算实际成本，再校验行动力。
    let cost =
        if used + 1 == count && scrap::has_relic_buff(pkg, current, "vehicle_move_no_ap_cost") {
            0
        } else {
            cost
        };
    let range_type = definition.i64("RangeType").unwrap_or_default();
    let offsets = match range_type {
        0 => {
            let module = scrap::module_definition(pkg)
                .ok_or_else(|| RuleError::internal("零件模块配置缺失"))?;
            let grids = definition
                .str("Range")
                .and_then(|id| scrap::row(&module, "MoveScrapRangeData", id))
                .and_then(|range| range.list("Grids"))
                .ok_or_else(|| RuleError::internal("加工品移动范围配置无效"))?;
            Some(grids)
        }
        1 | 2 => None, // FULL_MAP / FULL_ROW_COL
        _ => return Err(RuleError::internal("未知加工品移动范围")),
    };
    let filters = definition
        .list("Node")
        .ok_or_else(|| RuleError::internal("加工品落点类型配置缺失"))?;
    let origin_x = position["x"].as_i64().expect("validated grid position");
    let origin_y = position["y"].as_i64().expect("validated grid position");
    let available = |id: &str, node: &Value| {
        let Some(grid_node) = grid_nodes.get(id).filter(|node| node.is_object()) else {
            return false;
        };
        let Some(kind) = node_kind(node, grid_node) else {
            return false;
        };
        if id == origin
            || !has_node_index(id, node)
            || !can_land(grid_node, kind)
            || !(0..filters.len())
                .filter_map(|index| filters.str(index))
                .any(|filter| accepts_vehicle_node(filter, kind))
        {
            return false;
        }
        let col = node["pos"]["x"].as_i64().expect("validated node position") - origin_x;
        let row = node["pos"]["y"].as_i64().expect("validated node position") - origin_y;
        match range_type {
            1 => true,
            2 => row == 0 || col == 0,
            _ => offsets.is_some_and(|grids| {
                (0..grids.len()).filter_map(|i| grids.table(i)).any(|grid| {
                    grid.i64("Col").unwrap_or_default() == col
                        && grid.i64("Row").unwrap_or_default() == row
                })
            }),
        }
    };
    let destination = if definition.bool("IsRandomMove") == Some(true) {
        let mut candidates = map_nodes
            .iter()
            .filter(|(id, node)| available(id, node))
            .map(|(id, _)| id)
            .collect::<Vec<_>>();
        if candidates.is_empty() {
            return Err(RuleError::bad_request("当前加工品没有可到达的节点"));
        }
        candidates.sort_unstable();
        let mut rng = SeededRng::new(seed(
            now,
            "rogue_6",
            &format!("gridZone|vehicle|{map_key}|{origin}|{inst_id}|{used}"),
        ));
        candidates[random_index(&mut rng, candidates.len())].clone()
    } else {
        let [id] = requested else {
            return Err(RuleError::bad_request("加工品移动只能选择一个落点"));
        };
        if !available(id, &map_nodes[id]) {
            return Err(RuleError::bad_request("目标不在加工品的可移动范围内"));
        }
        id.clone()
    };
    Ok(Some(VehicleMove {
        inst_id: inst_id.to_owned(),
        destination,
        cost,
        change_kind: definition
            .i64("NodeChangeTargetType")
            .filter(|kind| *kind != 0),
    }))
}

fn prepare_route(
    pkg: &Package,
    current: &Value,
    now: i64,
    route: &Value,
) -> Result<MovePlan, RuleError> {
    let ids = route_nodes(route)?;
    let player = current
        .get("player")
        .ok_or_else(|| RuleError::bad_request("当前没有进行中的集成战略对局"))?;
    if player.get("state").and_then(Value::as_str) != Some("WAIT_MOVE") || has_pending(player) {
        return Err(RuleError::bad_request("当前不处于网格移动状态"));
    }
    if current.pointer("/game/theme").and_then(Value::as_str) != Some("rogue_6") {
        return Err(RuleError::bad_request("网格区域仅适用于 rogue_6"));
    }
    if scrap::overloaded(current) {
        return Err(RuleError::bad_request("零件箱超载，无法移动"));
    }
    let zone = player
        .pointer("/cursor/zone")
        .and_then(Value::as_i64)
        .filter(|zone| *zone > 0)
        .ok_or_else(|| RuleError::bad_request("当前区域无效"))?;
    let position = player
        .pointer("/cursor/position")
        .ok_or_else(|| RuleError::bad_request("当前网格位置无效"))?;
    let origin = node_index(position)
        .ok_or_else(|| RuleError::bad_request("当前网格位置无效"))?
        .to_string();
    let zones = current
        .pointer("/map/zones")
        .and_then(Value::as_object)
        .ok_or_else(|| RuleError::bad_request("当前网格地图不存在"))?;
    let map_key = zone.to_string();
    let module_key = format!("zone_{zone}");
    let zone_map = zones
        .get(&map_key)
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
    if !map_nodes
        .get(&origin)
        .is_some_and(|node| has_node_index(&origin, node))
        || !grid_nodes.get(&origin).is_some_and(Value::is_object)
    {
        return Err(RuleError::bad_request("当前网格节点不存在"));
    }
    for id in &ids {
        let map_node = map_nodes
            .get(id)
            .ok_or_else(|| RuleError::bad_request("路线包含不存在的网格节点"))?;
        if !grid_nodes.get(id).is_some_and(Value::is_object) || !has_node_index(id, map_node) {
            return Err(RuleError::bad_request("路线包含无效网格节点"));
        }
    }
    let requested = ids.last().expect("validated grid route");
    let requested_kind = node_kind(&map_nodes[requested], &grid_nodes[requested])
        .ok_or_else(|| RuleError::bad_request("目标网格节点类型无效"))?;
    if !can_land(&grid_nodes[requested], requested_kind) {
        return Err(RuleError::bad_request("不能再次进入已解决的网格节点"));
    }

    let vehicle = plan_vehicle(
        pkg, current, now, &map_key, &origin, position, &ids, map_nodes, grid_nodes,
    )?;
    let (route, cost) = if let Some(vehicle) = &vehicle {
        (vec![vehicle.destination.clone()], vehicle.cost)
    } else {
        validate_walk(&origin, &ids, map_nodes, grid_nodes)?;
        let cost = ids.len() as i64;
        (ids, cost)
    };
    let last = route.last().expect("validated grid route");
    let map_node = map_nodes
        .get(last)
        .ok_or_else(|| RuleError::internal("移动计划的落点不在网格地图中"))?;
    let grid_node = &grid_nodes[last];
    let kind = vehicle
        .as_ref()
        .and_then(|vehicle| vehicle.change_kind)
        .or_else(|| node_kind(map_node, grid_node))
        .ok_or_else(|| RuleError::bad_request("目标网格节点类型无效"))?;
    if last == &origin && !matches!(kind, GLADE | TUNNEL) {
        return Err(RuleError::bad_request("已经在该节点"));
    }
    let stage = if vehicle
        .as_ref()
        .is_some_and(|vehicle| vehicle.change_kind.is_some())
    {
        None
    } else {
        grid_node
            .pointer("/content/savage/stageId")
            .and_then(Value::as_str)
            .or_else(|| map_node.get("stage").and_then(Value::as_str))
            .map(str::to_owned)
    };
    let remaining_ap = current
        .pointer("/module/gridZone/stepRemain")
        .and_then(Value::as_i64)
        .filter(|ap| cost >= 0 && *ap >= cost)
        .ok_or_else(|| RuleError::bad_request("网格行动力不足"))?
        - cost;
    Ok(MovePlan {
        route,
        zone,
        map_key,
        module_key,
        origin,
        destination: map_node["pos"].clone(),
        kind,
        stage,
        remaining_ap,
        vehicle,
        hidden_before: map_nodes
            .iter()
            .filter(|(_, node)| node.get("visibility").and_then(Value::as_i64) != Some(0))
            .map(|(id, _)| id.clone())
            .collect(),
    })
}

fn has_node_index(id: &str, map_node: &Value) -> bool {
    map_node
        .get("pos")
        .and_then(node_index)
        .is_some_and(|index| index.to_string() == id)
}

fn validate_walk(
    origin: &str,
    route: &[String],
    map_nodes: &Map<String, Value>,
    grid_nodes: &Map<String, Value>,
) -> Result<(), RuleError> {
    let mut previous = origin;
    for (index, id) in route.iter().enumerate() {
        let target = &map_nodes[id]["pos"];
        if id == previous {
            if route.len() != 1 {
                return Err(RuleError::bad_request("网格路线包含重复空步"));
            }
        } else if !map_nodes[previous]
            .get("next")
            .and_then(Value::as_array)
            .is_some_and(|edges| edges.iter().any(|edge| same_position(edge, target)))
        {
            return Err(RuleError::bad_request("网格路线包含不可达节点"));
        }
        let grid_node = &grid_nodes[id];
        if index + 1 < route.len()
            && grid_node.get("state").and_then(Value::as_i64) != Some(2)
            && node_kind(&map_nodes[id], grid_node) != Some(GLADE)
        {
            return Err(RuleError::bad_request("网格路线经过尚未解锁的节点"));
        }
        previous = id;
    }
    Ok(())
}

fn same_position(left: &Value, right: &Value) -> bool {
    left.get("x") == right.get("x") && left.get("y") == right.get("y")
}

fn enable_temporary_edge(state: &mut PlayerState, plan: &MovePlan) -> Result<Value, RuleError> {
    let mut map = state
        .get(&["rlv2", "current", "map"])
        .ok_or_else(|| RuleError::bad_request("当前地图缺失"))?;
    let nodes = map
        .pointer_mut(&format!("/zones/{}/nodes", plan.map_key))
        .and_then(Value::as_object_mut)
        .ok_or_else(|| RuleError::bad_request("当前网格地图节点无效"))?;
    let target = nodes
        .get_mut(plan.destination_id())
        .ok_or_else(|| RuleError::bad_request("目标网格节点不存在"))?;
    // 通用终点处理读取地图投影；网格实时节点类型和关卡才是本次落点依据。
    target["type"] = json!(plan.kind);
    target["visibility"] = json!(0);
    if let Some(stage) = &plan.stage {
        target["stage"] = json!(stage);
    } else if plan
        .vehicle
        .as_ref()
        .is_some_and(|vehicle| vehicle.change_kind.is_some())
    {
        if let Some(target) = target.as_object_mut() {
            target.remove("stage");
        }
    }
    let from = nodes
        .get_mut(&plan.origin)
        .ok_or_else(|| RuleError::bad_request("当前网格节点不存在"))?;
    let original = from.get("next").cloned().unwrap_or_else(|| json!([]));
    // 此边只供通用终点处理读取，实际移动已在计划里校验过。
    from["next"] = json!([plan.destination]);
    state.set_value(&["rlv2", "current", "map"], map)?;
    Ok(original)
}

fn finish_grid_route(
    state: &mut PlayerState,
    pkg: &Package,
    plan: &MovePlan,
    now: i64,
    original_next: Option<Value>,
) -> Result<Vec<Value>, RuleError> {
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Err(RuleError::bad_request("当前对局状态缺失"));
    };
    let mut map = current
        .get("map")
        .cloned()
        .ok_or_else(|| RuleError::bad_request("当前地图缺失"))?;
    let map_key = &plan.map_key;
    let module_key = &plan.module_key;
    let zone = plan.zone;
    let last = plan.destination_id();
    if let Some(original_next) = original_next {
        let node = map
            .pointer_mut(&format!("/zones/{map_key}/nodes/{}", plan.origin))
            .ok_or_else(|| RuleError::internal("移动后原网格节点缺失"))?;
        node["next"] = original_next;
    }
    let mut changed = BTreeSet::from([last.to_string()]);
    let mut passed = BTreeSet::from([plan.origin.as_str()]);
    passed.extend(plan.route.iter().map(String::as_str));
    passed.remove(last);
    for id in passed {
        let map_node = &mut map["zones"][map_key]["nodes"][id];
        let grid_node = &mut current["module"]["gridZone"]["zones"][module_key]["nodes"][id];
        let kind = node_kind(map_node, grid_node).unwrap_or(GLADE);
        if !is_revisitable(kind) && kind != GLADE {
            changed.insert(id.to_string());
            map_node["type"] = json!(GLADE);
            map_node["visibility"] = json!(0);
            map_node.as_object_mut().map(|node| node.remove("stage"));
            grid_node["content"] = json!({"kind": GLADE});
            grid_node["state"] = json!(2);
        }
    }
    let mut reveal = BTreeSet::new();
    for id in &plan.route {
        let map_node = &mut map["zones"][map_key]["nodes"][id];
        map_node["fts"] = json!(now);
        let grid_node = &mut current["module"]["gridZone"]["zones"][module_key]["nodes"][id];
        let kind = node_kind(map_node, grid_node).unwrap_or(GLADE);
        grid_node["state"] = json!(if id == last && is_revisitable(kind) && kind != GLADE {
            1
        } else {
            2
        });
        reveal.insert(id.clone());
        if let Some(edges) = map_node.get("next").and_then(Value::as_array) {
            reveal.extend(
                edges
                    .iter()
                    .filter_map(node_index)
                    .map(|index| index.to_string()),
            );
        }
    }
    for id in reveal {
        if let Some(map_node) = map["zones"][map_key]["nodes"].get_mut(&id) {
            map_node["visibility"] = json!(0);
        }
    }
    if plan
        .vehicle
        .as_ref()
        .is_some_and(|vehicle| vehicle.change_kind.is_some())
    {
        let content = if is_shop(plan.kind) {
            json!({"shop": {"goods": []}})
        } else {
            json!({})
        };
        current["module"]["gridZone"]["zones"][module_key]["nodes"][last]["content"] = content;
        map["zones"][map_key]["nodes"][last]["type"] = json!(plan.kind);
    }
    let revealed: Vec<_> = plan
        .hidden_before
        .iter()
        .filter(|id| map["zones"][map_key]["nodes"][*id]["visibility"].as_i64() == Some(0))
        .cloned()
        .collect();
    let reveals = revealed.len() as i64;
    changed.extend(revealed);
    let mut player = current["player"].take();
    let mut trace = player["trace"]
        .as_array_mut()
        .map(std::mem::take)
        .unwrap_or_default();
    if plan.opens_event() {
        // 通用终点已追加落点；用完整实际路线替换这一条。
        trace.pop();
    }
    trace.extend(plan.route.iter().map(|id| {
        let position = &map["zones"][map_key]["nodes"][id]["pos"];
        json!({"zone": zone, "position": position})
    }));
    player["trace"] = Value::Array(trace);
    current["map"] = map;
    current["player"] = player.clone();
    let mut pushes = scrap::movement_effects(
        state,
        pkg,
        &mut current,
        &mut player,
        now,
        plan.kind,
        plan.route.len() as i64,
        reveals,
        plan.vehicle
            .as_ref()
            .map(|vehicle| vehicle.inst_id.as_str()),
    )?;
    if let Some(shop) = player.pointer_mut("/pending/0/content/battleShop") {
        // 商店先建立终点事件，回收报价则以移动后的库存和估价为准。
        let detail = pkg
            .record(
                crate::rlv2::RLV2_TABLE,
                crate::rlv2::RLV2_DETAILS,
                "rogue_6",
            )
            .ok_or_else(|| RuleError::internal("黑流树海主题缺失"))?;
        super::super::shop::sync_rl06_scrap_recycle(shop, &current, &detail);
        super::super::shop::project_rl06_shelf(&mut current, map_key, last, shop);
    }
    changed.extend(
        plan.hidden_before
            .iter()
            .filter(|id| {
                current["map"]["zones"][map_key]["nodes"][*id]["visibility"].as_i64() == Some(0)
            })
            .cloned(),
    );
    pushes.push(json!({"path":"rlv2NodeArrive","payload":{"nodeType":plan.kind}}));
    pushes.push(json!({"path":"rlv2NodeChange","payload":{"nodeList":changed}}));
    leave_if_exhausted(state, &mut current, &mut player, zone)?;
    scrap::removal_delta(state, &current)?;
    state.set_value(&["rlv2", "current", "map"], current["map"].take())?;
    state.set_value(&["rlv2", "current", "module"], current["module"].take())?;
    state.set_value(&["rlv2", "current", "player"], player)?;
    if let Some(inventory) = current.get_mut("inventory") {
        state.set_value(&["rlv2", "current", "inventory"], inventory.take())?;
    }
    Ok(pushes)
}

// 黑潭不是常规区域切换，进出时都保留不可携带至下一区域的加工品。
pub(in crate::rlv2) fn leave_if_exhausted(
    state: &mut PlayerState,
    current: &mut Value,
    player: &mut Value,
    zone: i64,
) -> Result<bool, RuleError> {
    if current
        .pointer("/module/gridZone/stepRemain")
        .and_then(Value::as_i64)
        == Some(0)
        && !has_pending(player)
    {
        return leave(state, current, player, zone);
    }
    Ok(false)
}

enum Terminal<'a> {
    Move,
    Battle {
        stage_id: &'a str,
        battle_id: &'a str,
    },
}

impl Terminal<'_> {
    fn validate(&self, plan: &MovePlan) -> Result<(), RuleError> {
        let is_battle = is_battle(plan.kind);
        match self {
            Self::Move if is_battle => Err(RuleError::bad_request("战斗节点必须使用网格战斗入口")),
            Self::Battle { .. } if !is_battle => {
                Err(RuleError::bad_request("目标节点不是战斗节点"))
            }
            Self::Battle { stage_id, .. }
                if stage_id.is_empty() || plan.stage.as_deref() != Some(*stage_id) =>
            {
                Err(RuleError::bad_request("请求关卡与网格战斗节点不匹配"))
            }
            _ => Ok(()),
        }
    }
}

fn execute_route(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    route: &Value,
    terminal: Terminal<'_>,
) -> Result<Vec<Value>, RuleError> {
    let current = state
        .get(&["rlv2", "current"])
        .ok_or_else(|| RuleError::bad_request("当前对局状态缺失"))?;
    let plan = prepare_route(pkg, &current, now, route)?;
    terminal.validate(&plan)?;

    // 终点处理会写入事件序号、战斗私有状态等；候选状态失败时整体丢弃。
    let mut candidate = state.fork();
    candidate.set_i64(
        &["rlv2", "current", "module", "gridZone", "stepRemain"],
        plan.remaining_ap,
    )?;
    let original_next = if plan.opens_event() {
        let original_next = enable_temporary_edge(&mut candidate, &plan)?;
        match terminal {
            Terminal::Move => {
                super::super::exploration::move_to_event(
                    &mut candidate,
                    pkg,
                    now,
                    &plan.destination,
                )?;
            }
            Terminal::Battle { battle_id, .. } => {
                super::super::battle::start_battle_at_node(
                    &mut candidate,
                    pkg,
                    now,
                    &plan.destination,
                )?;
                let mut battle = crate::ext::ext_get(&mut candidate, &["rlv2", "battle"])
                    .ok_or_else(|| RuleError::internal("网格战斗启动后缺少战斗状态"))?;
                battle["battleId"] = json!(battle_id);
                crate::ext::ext_set(&mut candidate, &["rlv2", "battle"], battle)?;
            }
        }
        Some(original_next)
    } else {
        candidate.set_value(
            &["rlv2", "current", "player", "cursor", "position"],
            plan.destination.clone(),
        )?;
        None
    };
    let pushes = finish_grid_route(&mut candidate, pkg, &plan, now, original_next)?;
    *state = candidate;
    Ok(pushes)
}

pub(crate) fn move_to(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    route: &Value,
) -> Result<Vec<Value>, RuleError> {
    execute_route(state, pkg, now, route, Terminal::Move)
}

pub(crate) fn move_and_battle_start(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    route: &Value,
    stage_id: &str,
    _squad: &Value,
    battle_id: &str,
) -> Result<Vec<Value>, RuleError> {
    execute_route(
        state,
        pkg,
        now,
        route,
        Terminal::Battle {
            stage_id,
            battle_id,
        },
    )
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
    if player.get("state").and_then(Value::as_str) != Some("WAIT_MOVE") || has_pending(&player) {
        return Err(RuleError::bad_request("当前不能消耗网格空步"));
    }
    if scrap::overloaded(&current) {
        return Err(RuleError::bad_request("零件箱超载，无法消耗网格空步"));
    }
    let remain = current
        .pointer("/module/gridZone/stepRemain")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if remain <= 0 {
        return Err(RuleError::bad_request("网格行动力不足"));
    }
    current["module"]["gridZone"]["stepRemain"] = json!(remain - 1);
    let zone = player
        .pointer("/cursor/zone")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let mut candidate = state.fork();
    if leave_if_exhausted(&mut candidate, &mut current, &mut player, zone)? {
        candidate.set_value(&["rlv2", "current", "map"], current["map"].take())?;
        candidate.set_value(&["rlv2", "current", "player"], player)?;
    }
    candidate.set_value(&["rlv2", "current", "module"], current["module"].take())?;
    *state = candidate;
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
    if current
        .pointer("/module/gridZone/needConfirmStepZero")
        .and_then(Value::as_bool)
        != Some(true)
    {
        return Ok(());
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
