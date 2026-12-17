use crate::rlv2::push;
use crate::rlv2::blackstream_bands as bands;
use crate::rlv2::common::seed;
use crate::rlv2::event_kind::{
    BATTLE_BOSS, BATTLE_ELITE, BATTLE_NORMAL, BATTLE_SHOP, DUEL, EMERGENCY_AID,
    EMPTY_GLADE, INCIDENT, PORTAL, RAIN_VIEW, RESIDENT, REST, SACRIFICE, SECRET_SHOP, SHOP,
    TUNNEL, VISIBLE_END, VISIBLE_PATH, WISH,
};
use crate::rlv2::scrap;
use crate::rlv2::map::rogue6::{
    position as template_position, rogue6_portal_templates, Rogue6Construction,
};
use dtnext_rules_core::random::{SeededRng, RandomSource};
use crate::RuleError;
use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

mod dynamics;
pub(in crate::rlv2) use dynamics::{
    initialize_zone_dynamics, is_wandering_resident, settle_resident_victory,
};

const PORTAL_PATH: &[&str] = &["rlv2", "run", "gridPortal"];

const CHOICE_TELEPORT: i64 = 7;
const CHOICE_SCRAP_PAY_SHOW: i64 = 27;

const GRID_NOT_REACHED: i64 = 0;
const GRID_RECURSIVE: i64 = 1;
const GRID_FINISHED: i64 = 2;

#[derive(Clone, Copy)]
struct TypeRule {
    kind: i64,
    min_distance: usize,
    max_distance: usize,
    max_count: Option<usize>,
}

// 黑潭未取得完整官方分布；使用构造快照的距离和数量范围。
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
        kind: BATTLE_SHOP,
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
        kind: EMPTY_GLADE,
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

fn portal_choice(detail: &Record<'_>, choice: &str) -> Option<(usize, Option<usize>)> {
    let selector = choice.strip_prefix("choice_ro6_portal")?;
    let (family, suffix) = selector.rsplit_once('_')?;
    let suffix = suffix.parse::<usize>().ok()?;
    let variant = family.as_bytes().last().and_then(|ch| match ch {
        b'a'..=b'c' => Some(usize::from(*ch - b'a') + 1),
        _ => None,
    });
    let family = if variant.is_some() { &family[..family.len() - 1] } else { family };
    if family.is_empty() || !family.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let family = family.parse::<usize>().ok()?;
    if !(1..=9).contains(&family) {
        return None;
    }
    let choice_type = find_choice_type(detail, choice)?;
    match suffix {
        1..=3 if choice_type == CHOICE_SCRAP_PAY_SHOW => Some((family, variant)),
        4 if choice_type == CHOICE_TELEPORT => Some((family, variant)),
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
    let (family, variant) = portal_choice(detail, choice)?;
    let id = match variant {
        Some(n) => format!("zone_portal_normal_{family}_{n}"),
        None => format!("zone_portal_normal_{family}"),
    };
    contains_key(detail, "Zones", &id).then_some((id, family))
}

pub(in crate::rlv2) fn portal_family_available(family: usize, zone: i64) -> bool {
    match family {
        7 | 8 => (1003..=1004).contains(&zone),
        9 => zone == 1002,
        _ => true,
    }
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

fn pick_template(
    family: usize,
    rng: &mut SeededRng,
) -> Result<&'static Rogue6Construction, RuleError> {
    let candidates = rogue6_portal_templates(family as u8).collect::<Vec<_>>();
    candidates
        .get(random_index(rng, candidates.len()))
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

fn blind_spot_types(detail: &Record<'_>, zone_id: &str) -> Vec<i64> {
    crate::rlv2::scrap::row(detail, "RollNodeData", zone_id)
        .and_then(|row| row.list("Groups"))
        .map(|rows| {
            (0..rows.len())
                .filter_map(|index| match rows.table(index)?.str("Key")? {
                    "INCIDENT" => Some(INCIDENT),
                    "BATTLE_NORMAL" => Some(BATTLE_NORMAL),
                    "BATTLE_ELITE" => Some(BATTLE_ELITE),
                    "BATTLE_SHOP" => Some(BATTLE_SHOP),
                    "WISH" => Some(WISH),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

fn stage_ids(detail: &Record<'_>, return_zone: i64) -> Vec<String> {
    let mut ids = Vec::new();
    let Some(stages) = detail.list("Stages") else {
        return ids;
    };
    for index in 0..stages.len() {
        if let Some(id) = stages.table(index).and_then(|entry| entry.str("Key")) {
            if matches!((id, return_zone), ("ro6_t_6", 1003..) | ("ro6_t_7", ..=1002)) {
                continue;
            }
            ids.push(id.to_string());
        }
    }
    ids
}

fn distances(template: &Rogue6Construction) -> BTreeMap<(usize, usize), usize> {
    let mut adjacent = BTreeMap::<(usize, usize), Vec<(usize, usize)>>::new();
    for &(a, b) in template.edges {
        let (a, b) = (template_position(a), template_position(b));
        adjacent.entry(a).or_default().push(b);
        adjacent.entry(b).or_default().push(a);
    }
    let start = template_position(template.start);
    let mut result = BTreeMap::from([(start, 0)]);
    let mut pending = VecDeque::from([start]);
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

fn pick_type(distance: usize, counts: &BTreeMap<i64, usize>, rng: &mut SeededRng) -> i64 {
    let candidates = PORTAL_RULES
        .iter()
        .filter(|rule| {
            (rule.min_distance..=rule.max_distance).contains(&distance)
                && rule
                    .max_count
                    .is_none_or(|max| counts.get(&rule.kind).copied().unwrap_or_default() < max)
        })
        .filter(|rule| rule.kind != TUNNEL)
        .collect::<Vec<_>>();
    candidates
        .get(random_index(rng, candidates.len()))
        .map(|rule| rule.kind)
        .unwrap_or(EMPTY_GLADE)
}

fn is_shop(kind: i64) -> bool {
    matches!(kind, SHOP | BATTLE_SHOP | SECRET_SHOP | EMERGENCY_AID)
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
    kind == EMPTY_GLADE || is_initially_lit(kind)
}

fn is_revisitable(kind: i64) -> bool {
    matches!(
        kind,
        SHOP | BATTLE_SHOP | SECRET_SHOP | EMERGENCY_AID | EMPTY_GLADE | VISIBLE_END | VISIBLE_PATH | TUNNEL
    )
}

pub(in crate::rlv2) fn resolve_scene_node(current: &mut Value) {
    let Some((zone, node, _, _, _, map_node)) = super::super::choice::cursor_node_with_index(current) else {
        return;
    };
    if map_node.get("fts").is_none() {
        return;
    }
    let Some(zone_id) = current["map"]["zones"][zone]["id"].as_str() else {
        return;
    };
    let path = format!("/module/gridZone/zones/{zone_id}/nodes/{node}");
    let Some(grid_node) = current.pointer_mut(&path) else {
        return;
    };
    if grid_node["state"].as_i64() == Some(GRID_NOT_REACHED)
        && node_kind(&map_node, grid_node).is_some_and(|kind| !is_revisitable(kind))
    {
        grid_node["state"] = json!(GRID_FINISHED);
    }
}

pub(in crate::rlv2) fn finish_duel_node(
    state: &mut PlayerState,
    zone: i64,
    node: &str,
) -> Result<(), RuleError> {
    let Some(zone_id) = state
        .get(&["rlv2", "current", "map", "zones", &zone.to_string(), "id"])
        .and_then(|id| id.as_str().map(str::to_owned))
    else {
        return Ok(());
    };
    let path = [
        "rlv2", "current", "module", "gridZone", "zones", &zone_id, "nodes", node, "state",
    ];
    if state.get(&path).and_then(|value| value.as_i64()) == Some(GRID_NOT_REACHED) {
        state.set_value(&path, json!(GRID_FINISHED))?;
    }
    Ok(())
}

/// 恢复旧版提前结算的狭路相逢。已启动的普通模式战斗须重新编队进场。
pub fn repair_duel_node(current: &mut Value, snapshot: Option<&Value>) -> bool {
    if current["game"]["theme"] != "rogue_6"
        || current["player"]["state"] != "PENDING"
    {
        return false;
    }
    let Some((zone_key, node, zone, _, _, map_node)) = super::super::cursor_node_with_index(current)
    else {
        return false;
    };
    if map_node["type"].as_i64() != Some(DUEL) || map_node.get("fts").is_none() {
        return false;
    }
    let continuations = match map_node["stage"].as_str() {
        Some("ro6_duel_1") => ["scene_ro6_sala1_1", "scene_ro6_sala1_2"],
        Some("ro6_duel_2") => ["scene_ro6_sala2_1", "scene_ro6_sala2_2"],
        _ => return false,
    };
    let Some(zone_id) = current["map"]["zones"][zone_key]["id"].as_str() else {
        return false;
    };
    let pointer = format!("/module/gridZone/zones/{zone_id}/nodes/{node}/state");
    let finished = current.pointer(&pointer).and_then(Value::as_i64) == Some(GRID_FINISHED);
    let pending = &current["player"]["pending"][0];
    let restart = match (
        pending["type"].as_str(),
        pending["content"]["battle"]["state"].as_i64(),
        snapshot,
    ) {
        (Some("SCENE"), _, None)
            if pending["content"]["scene"]["id"].as_str()
                .is_some_and(|scene| continuations.contains(&scene)) =>
        {
            if pending["content"]["scene"]["id"] == continuations[1] {
                let scene = &mut current["player"]["pending"][0]["content"]["scene"];
                scene["choices"] = json!({"choice_leave": 1});
                scene["choiceAdditional"] = json!({"choice_leave": {"rewards": []}});
            }
            false
        }
        (Some("BATTLE"), Some(0), None) if finished => false,
        (Some("BATTLE"), Some(1), Some(snapshot))
            if finished
                && snapshot["stage"] == map_node["stage"]
                && snapshot["zone"].as_i64() == Some(zone)
                && snapshot["node"].as_str() == Some(node.as_str())
                && snapshot["position"] == map_node["pos"] =>
        {
            true
        }
        _ => return false,
    };
    if finished {
        *current.pointer_mut(&pointer).expect("resolved grid node state") = json!(GRID_NOT_REACHED);
    }
    if restart {
        current["player"]["pending"][0]["content"]["battle"] = json!({"state": 0});
    }
    restart
}

fn deferred_story(node: &Value, grid: &Value) -> bool {
    node["type"].as_i64() == Some(32_768) && grid["state"].as_i64() == Some(1)
}

fn portal_stage<'a>(stages: &'a [String], kind: i64, rng: &mut SeededRng) -> Option<&'a str> {
    let pool = stages.iter().map(String::as_str).filter(|id| match kind {
        BATTLE_NORMAL => matches!(*id, "ro6_t_1" | "ro6_t_2" | "ro6_t_3" | "ro6_t_4" | "ro6_t_5"),
        BATTLE_ELITE => id.starts_with("ro6_e_t_"),
        BATTLE_BOSS => matches!(*id, "ro6_t_13" | "ro6_t_14" | "ro6_t_15"),
        RESIDENT => matches!(*id, "ro6_t_10" | "ro6_t_11"),
        DUEL => id.starts_with("ro6_duel_"),
        SHOP | BATTLE_SHOP => matches!(*id, "ro6_t_6" | "ro6_t_7"),
        _ => false,
    }).collect::<Vec<_>>();
    pool.get(random_index(rng, pool.len())).copied()
}

fn build_zones(
    template: &Rogue6Construction,
    zone_key: i64,
    zone_id: &str,
    variation: &str,
    family: usize,
    blind_spot: &[i64],
    stages: &[String],
    rng: &mut SeededRng,
) -> (Value, Value) {
    let dist = distances(template);
    let start = template_position(template.start);
    let mut kinds = BTreeMap::from([(start, EMPTY_GLADE)]);
    let mut counts = BTreeMap::new();
    for &(slot, kind) in template.fixed {
        kinds.insert(template_position(slot), kind);
        *counts.entry(kind).or_default() += 1;
    }
    for &slot in template.slots {
        let slot = template_position(slot);
        if kinds.contains_key(&slot) {
            continue;
        }
        let kind = match family {
            1..=4 => if random_index(rng, 3) == 0 { BATTLE_ELITE } else { BATTLE_NORMAL },
            5 => blind_spot.get(random_index(rng, blind_spot.len())).copied().unwrap_or(EMPTY_GLADE),
            7 => BATTLE_NORMAL,
            8 => DUEL,
            9 => SACRIFICE,
            6 if random_index(rng, 3) != 0 => EMPTY_GLADE,
            _ => dist.get(&slot).map(|distance| pick_type(*distance, &counts, rng)).unwrap_or(EMPTY_GLADE),
        };
        kinds.insert(slot, kind);
        *counts.entry(kind).or_default() += 1;
    }

    let mut adjacent = BTreeMap::<(usize, usize), Vec<(usize, usize)>>::new();
    for &(a, b) in template.edges {
        let (a, b) = (template_position(a), template_position(b));
        adjacent.entry(a).or_default().push(b);
        adjacent.entry(b).or_default().push(a);
    }
    for neighbours in adjacent.values_mut() {
        neighbours.sort_unstable();
    }

    let mut module_nodes = Map::new();
    let mut map_nodes = Map::new();
    let city_stage = (family == 7).then(|| portal_stage(stages, BATTLE_NORMAL, rng)).flatten();
    for (&(x, y), &kind) in &kinds {
        let id = format!("{}", x * 100 + y);
        let state = if (x, y) == start { 2 } else { 0 };
        let mut content = Map::new();
        if is_shop(kind) {
            content.insert("shop".into(), json!({ "goods": [] }));
        }
        module_nodes.insert(
            id.clone(),
            json!({ "content": Value::Object(content), "state": state, "show": true }),
        );

        let initial_show = (x, y) == start
            || is_map_initially_visible(kind)
            || adjacent
                .get(&start)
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
        if let Some(stage) = city_stage.filter(|_| kind == BATTLE_NORMAL)
            .or_else(|| portal_stage(stages, kind, rng))
        {
            map_node.insert("stage".into(), json!(stage));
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
    pkg: &Package,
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
    let (zone_id, family) = resolve_target(detail, choice)
        .ok_or_else(|| RuleError::bad_request("该选项不是黑潭入口"))?;
    if !(3000..3900).contains(&zone_key) {
        return Err(RuleError::bad_request("黑潭区域索引无效"));
    }
    let zone_key_str = zone_key.to_string();
    let module_key = zone_id.clone();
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
    if !portal_family_available(family, return_zone) {
        return Err(RuleError::bad_request("该乌托邦不会出现在当前层"));
    }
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
    if current["map"]["zones"][return_zone.to_string()]["nodes"][return_node.to_string()]["type"].as_i64() != Some(PORTAL) {
        return Err(RuleError::bad_request("当前节点不是黑潭入口"));
    }
    let return_step_remain = grid.get("stepRemain").and_then(Value::as_i64).unwrap_or(20);

    let random_seed = seed(
        now,
        "rogue_6",
        &format!("gridZone|portal|{choice}|{zone_key}"),
    );
    let mut rng = SeededRng::new(random_seed);
    let variation = pick_variation(detail, family, &mut rng)?;
    let template = pick_template(family, &mut rng)?;
    let stages = stage_ids(detail, return_zone);
    let blind_spot = blind_spot_types(detail, &zone_id);
    if family == 5 && blind_spot.is_empty() {
        return Err(RuleError::internal("全知者盲区缺少节点池"));
    }
    let (module_zone, mut map_zone) = build_zones(
        template,
        zone_key,
        &zone_id,
        &variation,
        family,
        &blind_spot,
        &stages,
        &mut rng,
    );
    dynamics::reveal_portal_viewpoints(
        &mut map_zone,
        &module_zone,
        dynamics::view_radius(state, pkg, current),
    );
    let (start_x, start_y) = template_position(template.start);
    let portal = json!({
        "returnZone": return_zone,
        "returnNode": return_node,
        "zoneKey": zone_key,
        "returnStepRemain": return_step_remain,
    });

    let mut current_candidate = current.clone();
    let mut player_candidate = player.clone();
    current_candidate["module"]["gridZone"]["zones"][&module_key] = module_zone;
    current_candidate["module"]["gridZone"]["stepRemain"] =
        json!(template.action.unwrap_or(if (7..=9).contains(&family) { 3 } else { 2 }));
    current_candidate["module"]["gridZone"]["needConfirmStepZero"] = json!(true);
    current_candidate["map"]["zones"][&zone_key_str] = map_zone;
    if family == 6 {
        dynamics::initialize_zone_dynamics(state, pkg, detail, &mut current_candidate, zone_key, (start_x, start_y), now, false)?;
    }
    let return_id = current["map"]["zones"][return_zone.to_string()]["id"].as_str()
        .ok_or_else(|| RuleError::internal("黑潭返回区域缺少 ID"))?;
    if let Some(source_node) = current_candidate.pointer_mut(&format!(
        "/module/gridZone/zones/{return_id}/nodes/{return_node}"
    )) {
        source_node["state"] = json!(2);
    }
    let cursor = player_candidate
        .pointer_mut("/cursor")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| RuleError::bad_request("当前玩家位置无效"))?;
    cursor.insert("zone".into(), json!(zone_key));
    cursor.insert("position".into(), json!({ "x": start_x, "y": start_y }));
    reveal_walkable_from_cursor(state, &mut current_candidate, &player_candidate["cursor"]);

    crate::rlv2::blackstream_mechanics::discover_domain(state, "buff", &variation)?;
    crate::ext::ext_set(state, PORTAL_PATH, portal)?;
    *current = current_candidate;
    *player = player_candidate;
    Ok(())
}

pub(in crate::rlv2) fn is_portal(state: &mut PlayerState, zone: i64) -> bool {
    crate::ext::ext_get_i64(state, &["rlv2", "run", "gridPortal", "zoneKey"]) == Some(zone)
}

pub(in crate::rlv2) fn variation(current: &Value, zone: i64) -> Option<&str> {
    (3000..3900).contains(&zone).then_some(())?;
    current["map"]["zones"][zone.to_string()]["variation"].get(0)?.as_str()
}

/// 在待办耗尽时结算落点，不能重复从已完成的商店或事件领取奖励。
pub(in crate::rlv2) fn complete_domain_node(
    state: &mut PlayerState,
    current: &Value,
    player: &mut Value,
) -> Result<(), RuleError> {
    let zone = player.pointer("/cursor/zone").and_then(Value::as_i64).unwrap_or(0);
    let Some(var) = variation(current, zone) else { return Ok(()) };
    let Some(node) = player.pointer("/cursor/position").and_then(node_index) else { return Ok(()) };
    let (zone, node) = (zone.to_string(), node.to_string());
    let cell = &current["map"]["zones"][&zone]["nodes"][&node];
    if cell.get("fts").is_none() {
        return Ok(());
    }
    let kind = cell["type"].as_i64().unwrap_or(0);
    let gold = match var {
        "variation_7" if kind != EMPTY_GLADE => 10,
        "variation_9" if kind == SACRIFICE => 5,
        _ => return Ok(()),
    };
    let path = ["rlv2", "run", "domainCompleted", &zone, &node];
    if crate::ext::ext_get_i64(state, &path).is_none() {
        crate::ext::ext_set_i64(state, &path, 1)?;
        crate::rlv2::add_property_i64(player, "gold", gold);
    }
    Ok(())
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
    let module_key = current["map"]["zones"][&zone_key]["id"].as_str()
        .ok_or_else(|| RuleError::internal("黑潭区域缺少 ID"))?;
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
        zones.remove(module_key);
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
    reveal_walkable_from_cursor(state, &mut current_candidate, &player_candidate["cursor"]);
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
        module_key,
    ])?;
    crate::rlv2::blackstream_battle::clear_duel_locks(state, &mut current_candidate)?;
    crate::ext::ext_remove(state, PORTAL_PATH)?;
    for branch in ["gridBandits", "scrapShops", "scrapSoldAtShop", "storeroomShops", "domainCompleted"] {
        crate::ext::ext_remove(state, &["rlv2", "run", branch, &zone_key])?;
    }
    super::super::run_counter_add(state, &["passedZones"], 1);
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
    tunnel_exit: Option<String>,
    base_kind: i64,
    kind: i64,
    wandering_resident: bool,
    stage: Option<String>,
    remaining_ap: i64,
    vehicle: Option<VehicleMove>,
    hidden_before: BTreeSet<String>,
}

fn refresh_blind_spot(
    state: &mut PlayerState,
    detail: &Record<'_>,
    plan: &MovePlan,
    map: &mut Value,
    module: &mut Value,
    now: i64,
    changed: &mut BTreeSet<String>,
) -> Result<(), RuleError> {
    let zone = &mut map["zones"][&plan.map_key];
    if zone["variation"].get(0).and_then(Value::as_str) != Some("variation_5") {
        return Ok(());
    }
    let config_id = zone["id"].as_str().unwrap_or_default();
    let node_types = blind_spot_types(detail, config_id);
    if node_types.is_empty() {
        return Ok(());
    }
    let return_zone = crate::ext::ext_get_i64(state, &["rlv2", "run", "gridPortal", "returnZone"])
        .ok_or_else(|| RuleError::internal("全知者盲区缺少返回层"))?;
    let stages = stage_ids(detail, return_zone);
    let step_path = ["rlv2", "run", "gridPortal", "steps"];
    let step = crate::ext::ext_get_i64(state, &step_path).unwrap_or(0).saturating_add(1);
    let mut rng = SeededRng::new(seed(now, "rogue_6", &format!("blind-spot|{}|{step}", plan.zone)));
    let nodes = zone["nodes"].as_object_mut().ok_or_else(|| RuleError::internal("黑潭网格缺失"))?;
    let grid = module["gridZone"]["zones"][&plan.module_key]["nodes"]
        .as_object_mut().ok_or_else(|| RuleError::internal("黑潭节点缺失"))?;
    for (id, cell) in nodes {
        let cell_state = &mut grid[id];
        let old_kind = node_kind(cell, cell_state).unwrap_or(EMPTY_GLADE);
        if cell.get("fts").is_some()
            || cell_state["state"].as_i64() != Some(0)
            || matches!(old_kind, TUNNEL | RAIN_VIEW)
        {
            continue;
        }
        let kind = node_types[random_index(&mut rng, node_types.len())];
        let stage = portal_stage(&stages, kind, &mut rng);
        if old_kind == kind && cell["stage"].as_str() == stage {
            continue;
        }
        cell["type"] = json!(kind);
        if cell["visibility"].as_i64() != Some(0) {
            cell["visibility"] = json!(if is_battle(kind) { 2 } else { 1 });
        }
        if let Some(stage) = stage {
            cell["stage"] = json!(stage);
        } else if cell.as_object_mut().and_then(|row| row.remove("stage")).is_some() {
            state.remove_value_with_delta(&["rlv2", "current", "map", "zones", &plan.map_key, "nodes", id, "stage"])?;
        }
        if is_shop(kind) {
            cell_state["content"]["shop"] = json!({"goods":[]});
        } else if cell_state["content"].as_object_mut().and_then(|row| row.remove("shop")).is_some() {
            state.remove_value_with_delta(&["rlv2", "current", "module", "gridZone", "zones",
                &plan.module_key, "nodes", id, "content", "shop"])?;
        }
        changed.insert(id.clone());
    }
    crate::ext::ext_set_i64(state, &step_path, step)?;
    Ok(())
}

impl MovePlan {
    fn destination_id(&self) -> &str {
        self.route.last().expect("validated grid route")
    }

    fn opens_event(&self) -> bool {
        !matches!(self.kind, EMPTY_GLADE | TUNNEL | RAIN_VIEW)
    }
}

struct VehicleMove {
    inst_id: String,
    destination: String,
    cost: i64,
    change_kind: Option<i64>,
    random: bool,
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
    grid_node["state"].as_i64() != Some(2) || is_revisitable(kind)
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
        "EVENTS" => !battle && kind != EMPTY_GLADE,
        "EMPTY" => kind == EMPTY_GLADE,
        "BATTLE_SHOP" => matches!(kind, SHOP | BATTLE_SHOP),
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
    occupied: &BTreeMap<String, String>,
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
            || !dtnext_data::record::strings(Some(filters))
                .any(|filter| {
                    accepts_vehicle_node(
                        filter,
                        if occupied.contains_key(id) {
                            RESIDENT
                        } else {
                            kind
                        },
                    )
                })
        {
            return false;
        }
        let col = node["pos"]["x"].as_i64().expect("validated node position") - origin_x;
        let row = node["pos"]["y"].as_i64().expect("validated node position") - origin_y;
        match range_type {
            1 => true,
            2 => row == 0 || col == 0,
            _ => offsets.is_some_and(|grids| {
                grids.records().any(|grid| {
                    grid.i64("Col").unwrap_or_default() == col
                        && grid.i64("Row").unwrap_or_default() == row
                })
            }),
        }
    };
    let random = definition.bool("IsRandomMove") == Some(true);
    let destination = if random {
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
        // 原生载具路线可能以当前节点开头；起点不作为额外落点。
        let id = match requested {
            [id] => id,
            [start, id] if start == origin => id,
            _ => return Err(RuleError::bad_request("加工品移动只能选择一个落点")),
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
        random,
        change_kind: definition
            .i64("NodeChangeTargetType")
            .filter(|kind| *kind != 0),
    }))
}

fn prepare_route(
    state: &mut PlayerState,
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
    let zone_map = zones
        .get(&map_key)
        .ok_or_else(|| RuleError::bad_request("当前网格地图不存在"))?;
    let module_key = zone_map["id"].as_str()
        .ok_or_else(|| RuleError::internal("网格区域缺少 ID"))?.to_owned();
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
    let occupied = dynamics::bandits(state, &map_key);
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

    let mut vehicle = plan_vehicle(
        pkg, current, now, &map_key, &origin, position, &ids, map_nodes, grid_nodes, &occupied,
    )?;
    let (route, cost) = if let Some(vehicle) = &vehicle {
        (vec![vehicle.destination.clone()], vehicle.cost)
    } else {
        validate_walk(&origin, &ids, map_nodes, grid_nodes, &occupied)?;
        let cost = ids.len() as i64;
        (ids, cost)
    };
    let last = route.last().expect("validated grid route");
    let map_node = map_nodes
        .get(last)
        .ok_or_else(|| RuleError::internal("移动计划的落点不在网格地图中"))?;
    let grid_node = &grid_nodes[last];
    let resident_stage = occupied.get(last);
    if resident_stage.is_some() {
        if let Some(vehicle) = &mut vehicle {
            vehicle.change_kind = None;
        }
    }
    let base_kind = vehicle
        .as_ref()
        .and_then(|vehicle| vehicle.change_kind)
        .or_else(|| node_kind(map_node, grid_node))
        .ok_or_else(|| RuleError::bad_request("目标网格节点类型无效"))?;
    if vehicle.as_ref().is_some_and(|move_| move_.change_kind.is_some())
        && crate::rlv2::blackstream_mechanics::active_weather(current, zone).is_eye(last)
    {
        return Err(RuleError::bad_request("不能改写实托邦的理想源节点"));
    }
    let kind = if resident_stage.is_some() {
        BATTLE_NORMAL
    } else {
        base_kind
    };
    if last == &origin && kind != EMPTY_GLADE {
        return Err(RuleError::bad_request("已经在该节点"));
    }
    let tunnel_exit = if kind == TUNNEL {
        dynamics::tunnel_exit(map_nodes, grid_nodes, last)
    } else {
        None
    };
    let stage = if let Some(stage) = resident_stage {
        Some(stage.clone())
    } else if vehicle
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
        tunnel_exit,
        base_kind,
        kind,
        wandering_resident: resident_stage.is_some(),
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

fn walk_through(map_node: &Value, grid_node: &Value) -> bool {
    grid_node.pointer("/content/savage").is_none_or(Value::is_null)
        && (matches!(grid_node["state"].as_i64(), Some(GRID_RECURSIVE | GRID_FINISHED))
            || matches!(node_kind(map_node, grid_node), Some(EMPTY_GLADE | TUNNEL)))
}

fn validate_walk(
    origin: &str,
    route: &[String],
    map_nodes: &Map<String, Value>,
    grid_nodes: &Map<String, Value>,
    occupied: &BTreeMap<String, String>,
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
        if index + 1 < route.len() {
            if occupied.contains_key(id) {
                return Err(RuleError::bad_request("不能越过流窜居民占领的节点"));
            }
            if !walk_through(&map_nodes[id], grid_node) {
                return Err(RuleError::bad_request("网格路线经过尚未解锁的节点"));
            }
        }
        previous = id;
    }
    Ok(())
}

fn same_position(left: &Value, right: &Value) -> bool {
    left.get("x") == right.get("x") && left.get("y") == right.get("y")
}

fn reveal_walkable(
    state: &mut PlayerState,
    map: &mut Value,
    module: &Value,
    zone: &str,
    origin: &str,
    weather: &crate::rlv2::blackstream_effects::Weather,
) -> Vec<String> {
    let Some(area) = map.get_mut("zones").and_then(|zones| zones.get_mut(zone)) else {
        return Vec::new();
    };
    let Some(grid) = area["id"]
        .as_str()
        .and_then(|id| module["gridZone"]["zones"][id]["nodes"].as_object())
    else {
        return Vec::new();
    };
    let Some(nodes) = area.get_mut("nodes").and_then(Value::as_object_mut) else {
        return Vec::new();
    };
    let occupied = dynamics::bandits(state, zone);
    let mut seen = BTreeSet::from([origin.to_owned()]);
    let mut remaining = VecDeque::from([origin.to_owned()]);
    let mut revealed = Vec::new();
    // 未完成节点本身可观测，是否能继续搜索取决于徒步通行状态。
    while let Some(from) = remaining.pop_front() {
        let Some(node) = nodes.get(&from) else { continue };
        for target in dynamics::neighbours(node) {
            if !seen.insert(target.clone()) {
                continue;
            }
            let Some((map_node, cell)) = nodes.get(&target).zip(grid.get(&target)) else { continue };
            if cell["show"] == false {
                continue;
            }
            if matches!(map_node["visibility"].as_i64(), Some(1 | 2))
                && !weather.blocks_natural_reveal(&target)
            {
                revealed.push(target.clone());
            }
            if !occupied.contains_key(&target) && walk_through(map_node, cell) {
                remaining.push_back(target);
            }
        }
    }
    for id in &revealed {
        nodes[id]["visibility"] = json!(0);
    }
    revealed
}

pub fn reveal_walkable_from_cursor(
    state: &mut PlayerState,
    current: &mut Value,
    cursor: &Value,
) -> Vec<String> {
    let Some(zone) = cursor["zone"].as_i64() else {
        return Vec::new();
    };
    let Some(origin) = node_index(&cursor["position"]) else {
        return Vec::new();
    };
    if current["game"]["theme"] != "rogue_6" || !current["map"].is_object() {
        return Vec::new();
    }
    let weather = crate::rlv2::blackstream_mechanics::active_weather(current, zone);
    let mut map = current["map"].take();
    let revealed = reveal_walkable(
        state,
        &mut map,
        &current["module"],
        &zone.to_string(),
        &origin.to_string(),
        &weather,
    );
    current["map"] = map;
    revealed
}

struct TemporaryEdge {
    next: Value,
    covered_stage: Option<Value>,
}

fn enable_temporary_edge(
    state: &mut PlayerState,
    plan: &MovePlan,
) -> Result<TemporaryEdge, RuleError> {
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
    let covered_stage = target.get("stage").cloned();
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
    Ok(TemporaryEdge {
        next: original,
        covered_stage,
    })
}

fn finish_grid_route(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    plan: &MovePlan,
    now: i64,
    temporary: Option<TemporaryEdge>,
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
    let ordinary_zone = (1000..=1005).contains(&zone);
    let mut weather = crate::rlv2::blackstream_mechanics::active_weather(&current, zone);
    let last = plan.destination_id();
    let landing = plan.tunnel_exit.as_deref().unwrap_or(last);
    let radius = dynamics::view_radius(state, pkg, &current) + 1;
    if let Some(temporary) = temporary {
        let node = map
            .pointer_mut(&format!("/zones/{map_key}/nodes/{}", plan.origin))
            .ok_or_else(|| RuleError::internal("移动后原网格节点缺失"))?;
        node["next"] = temporary.next;
        if plan.wandering_resident {
            let target = &mut map["zones"][map_key]["nodes"][last];
            target["type"] = json!(plan.base_kind);
            if let Some(stage) = temporary.covered_stage {
                target["stage"] = stage;
            } else {
                target
                    .as_object_mut()
                    .expect("validated map node")
                    .remove("stage");
            }
        }
    }
    bands::record_geology_nodes(
        state,
        pkg,
        &current,
        plan.route
            .iter()
            .chain(plan.tunnel_exit.iter())
            .filter(|id| *id != &plan.origin)
            .filter_map(|id| {
                if id == last {
                    Some(plan.base_kind)
                } else {
                    map["zones"][map_key]["nodes"][id]["type"].as_i64()
                }
            }),
    )?;
    crate::rlv2::blackstream_relics::triggers::record_visit_kinds(
        state, pkg, plan.route.iter().chain(plan.tunnel_exit.iter())
            .filter(|id| *id != &plan.origin)
            .filter_map(|id| if id == last {
                Some(plan.base_kind)
            } else {
                map["zones"][map_key]["nodes"][id]["type"].as_i64()
            }),
    )?;
    for id in plan.route.iter().chain(plan.tunnel_exit.iter()) {
        let kind = if id == last { Some(plan.kind) } else { map["zones"][map_key]["nodes"][id]["type"].as_i64() };
        if let Some(kind) = kind {
            super::super::monthly::visit_node(state, pkg, kind);
        }
    }
    let mut changed = BTreeSet::from([last.to_string()]);
    let mut passed = BTreeSet::from([plan.origin.as_str()]);
    passed.extend(plan.route.iter().map(String::as_str));
    passed.remove(last);
    for id in passed {
        let map_node = &mut map["zones"][map_key]["nodes"][id];
        let grid_node = &mut current["module"]["gridZone"]["zones"][module_key]["nodes"][id];
        let kind = node_kind(map_node, grid_node).unwrap_or(EMPTY_GLADE);
        if !is_revisitable(kind) && kind != EMPTY_GLADE
            && !deferred_story(map_node, grid_node)
            && !(ordinary_zone && weather.is_eye(id))
        {
            changed.insert(id.to_string());
            map_node["type"] = json!(EMPTY_GLADE);
            map_node["visibility"] = json!(0);
            if map_node
                .as_object_mut()
                .and_then(|node| node.remove("stage"))
                .is_some()
            {
                state.remove_value_with_delta(&[
                    "rlv2", "current", "map", "zones", map_key, "nodes", id, "stage",
                ])?;
            }
            if grid_node.pointer("/content/savage").is_some() {
                state.remove_value_with_delta(&[
                    "rlv2", "current", "module", "gridZone", "zones", module_key, "nodes", id,
                    "content", "savage",
                ])?;
            }
            grid_node["content"] = json!({});
            grid_node["state"] = json!(2);
        }
    }
    let mut reveal = BTreeSet::new();
    let mut rain_ap = false;
    let opens_scene = current.pointer("/player/pending/0/type").and_then(Value::as_str) == Some("SCENE");
    for id in plan.route.iter().chain(plan.tunnel_exit.iter()) {
        let map_node = &mut map["zones"][map_key]["nodes"][id];
        map_node["fts"] = json!(now);
        let grid_node = &mut current["module"]["gridZone"]["zones"][module_key]["nodes"][id];
        let kind = if id == last {
            plan.base_kind
        } else {
            node_kind(map_node, grid_node).unwrap_or(EMPTY_GLADE)
        };
        if kind == RAIN_VIEW && grid_node["state"].as_i64() != Some(2) {
            rain_ap = true;
        }
        let next_state = if is_revisitable(kind)
            && kind != EMPTY_GLADE
            && (id == last || id == landing || grid_node["state"] == GRID_RECURSIVE)
        {
            GRID_RECURSIVE
        } else if id == last && opens_scene {
            // PC 2.7.91 的 CheckPending 按重载后的节点类型开页，FINISHED 会把事件节点视为林间空地。
            GRID_NOT_REACHED
        } else {
            GRID_FINISHED
        };
        if grid_node["state"].as_i64() != Some(next_state) {
            grid_node["state"] = json!(next_state);
            changed.insert(id.clone());
        }
        reveal.insert(id.clone());
        if kind == RAIN_VIEW {
            let nodes = map["zones"][map_key]["nodes"]
                .as_object()
                .expect("validated map nodes");
            reveal.extend(dynamics::nearby(nodes, id, radius + 1).cloned());
        } else {
            reveal.extend(
                dynamics::neighbours(map_node)
                    .filter(|neighbour| !weather.blocks_natural_reveal(neighbour)),
            );
        }
    }
    if rain_ap {
        current["module"]["gridZone"]["stepRemain"] = json!(plan.remaining_ap.saturating_add(1));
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
    if let Some(exit) = &plan.tunnel_exit {
        changed.insert(exit.clone());
    }
    if plan.route.iter().any(|id| id != &plan.origin) {
        dynamics::step_bandits(
            state,
            &mut map,
            &mut current["module"],
            map_key,
            landing,
            now,
            &mut changed,
        )?;
        if !ordinary_zone {
            let detail = pkg.record(crate::rlv2::RLV2_TABLE, crate::rlv2::RLV2_DETAILS, "rogue_6")
                .ok_or_else(|| RuleError::internal("黑流树海主题缺失"))?;
            refresh_blind_spot(state, &detail, plan, &mut map, &mut current["module"], now, &mut changed)?;
        }
    }
    changed.extend(reveal_walkable(state, &mut map, &current["module"], map_key, landing, &weather));
    if plan.vehicle.is_some() {
        let nodes = map["zones"][map_key]["nodes"]
            .as_object_mut()
            .expect("validated map nodes");
        let move_seed = seed(
            now,
            "rogue_6",
            &format!("band-vehicle|{zone}|{}|{landing}", plan.origin),
        );
        for id in bands::vehicle_reveals(pkg, &current, nodes, move_seed) {
            nodes[&id]["visibility"] = json!(0);
            changed.insert(id);
        }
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
    trace.extend(plan.route.iter().chain(plan.tunnel_exit.iter()).map(|id| {
        let position = &map["zones"][map_key]["nodes"][id]["pos"];
        json!({"zone": zone, "position": position})
    }));
    player["trace"] = Value::Array(trace);
    if plan.tunnel_exit.is_some() {
        player["cursor"]["position"] = map["zones"][map_key]["nodes"][landing]["pos"].clone();
    }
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
    if ordinary_zone {
        crate::rlv2::blackstream_mechanics::weather_move(
            pkg,
            &mut current,
            &mut player,
            &mut weather,
            plan.route
                .iter()
                .chain(plan.tunnel_exit.iter())
                .filter(|id| *id != &plan.origin)
                .map(String::as_str),
        )?;
    }
    let closed = crate::rlv2::exploration::shop_closed(state, "rogue_6", plan.kind);
    if !closed {
        pushes.extend(crate::rlv2::blackstream_relics::triggers::shop_visit(
            state, pkg, &mut current, &mut player, map_key, last, plan.kind, now,
        )?);
    }
    crate::rlv2::blackstream_relics::triggers::dynamic_layers(state, pkg, &mut current);
    if let Some(shop) = player.pointer_mut("/pending/0/content/battleShop").filter(|_| !closed) {
        // 商店先建立终点事件，回收报价则以移动后的库存和估价为准。
        let detail = pkg
            .record(
                crate::rlv2::RLV2_TABLE,
                crate::rlv2::RLV2_DETAILS,
                "rogue_6",
            )
            .ok_or_else(|| RuleError::internal("黑流树海主题缺失"))?;
        super::super::shop::sync_rl06_merchant_shelf(pkg, &detail, &current, shop);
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
    bands::project_geology(state, pkg, &mut current);
    bands::on_zone_revealed(state, pkg, &current, &mut player, zone, &current["map"])?;
    if plan.vehicle.as_ref().is_some_and(|vehicle| vehicle.random) {
        pushes.push(push::empty("rlv2VehicleRandMove"));
    }
    pushes.push(push::node_arrive(plan.kind));
    pushes.push(push::node_change(changed));
    crate::rlv2::blackstream_mechanics::after_action(state, pkg, now, &mut current, &mut player, &mut pushes)?;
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
        squad: &'a Value,
    },
}

impl Terminal<'_> {
    fn validate(&self, plan: &MovePlan) -> Result<(), RuleError> {
        let is_battle = is_battle(plan.kind) && plan.kind != DUEL;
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
    pkg: &crate::Context<'_>,
    now: i64,
    route: &Value,
    terminal: Terminal<'_>,
) -> Result<Vec<Value>, RuleError> {
    let current = state
        .get(&["rlv2", "current"])
        .ok_or_else(|| RuleError::bad_request("当前对局状态缺失"))?;
    let plan = prepare_route(state, pkg, &current, now, route)?;
    terminal.validate(&plan)?;

    // 终点处理会写入事件序号、战斗私有状态等；候选状态失败时整体丢弃。
    let mut candidate = state.fork();
    if matches!(terminal, Terminal::Move) {
        use crate::rlv2::blackstream_relics::surprise;
        if let Some(vehicle) = plan.vehicle.as_ref().filter(|vehicle| {
            current["module"]["scrap"]["inventory"][&vehicle.inst_id]["id"].as_str()
                == Some("rogue_6_scrap_M_07")
                && surprise::roll(now, plan.zone, &plan.origin, &vehicle.inst_id)
        }) {
            let pushes = surprise::enter(&mut candidate, pkg, current, &vehicle.inst_id, now)?;
            *state = candidate;
            return Ok(pushes);
        }
    }
    let cost = current["module"]["gridZone"]["stepRemain"].as_i64().unwrap_or(0) - plan.remaining_ap;
    crate::rlv2::training::spent(&mut candidate, &current, "moveAp", cost)?;
    if plan.wandering_resident {
        crate::rlv2::training::spent(&mut candidate, &current, "bandits", 1)?;
    } else if plan.opens_event() {
        crate::rlv2::training::nonbattle_node(
            &mut candidate, &current, plan.zone, plan.destination_id(), plan.kind,
        )?;
    }
    candidate.set_i64(
        &["rlv2", "current", "module", "gridZone", "stepRemain"],
        plan.remaining_ap,
    )?;
    let temporary = if plan.opens_event() {
        let temporary = enable_temporary_edge(&mut candidate, &plan)?;
        match terminal {
            Terminal::Move => {
                super::super::exploration::move_to_event(
                    &mut candidate,
                    pkg,
                    now,
                    &plan.destination,
                )?;
            }
            Terminal::Battle { battle_id, squad, .. } => {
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
                super::super::mercenary::record_squad(&mut candidate, squad)?;
            }
        }
        Some(temporary)
    } else {
        candidate.set_value(
            &["rlv2", "current", "player", "cursor", "position"],
            plan.destination.clone(),
        )?;
        None
    };
    let pushes = finish_grid_route(&mut candidate, pkg, &plan, now, temporary)?;
    if let Terminal::Battle { squad, .. } = terminal {
        crate::rlv2::blackstream_battle::prepare(&mut candidate, pkg, squad)?;
        super::super::battle::record_battle_squad(&mut candidate, squad)?;
    }
    *state = candidate;
    Ok(pushes)
}

pub(crate) fn move_to(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    route: &Value,
) -> Result<Vec<Value>, RuleError> {
    if let Some(pushes) = reopen_current_merchant(state, pkg, now, route)? {
        return Ok(pushes);
    }
    execute_route(state, pkg, now, route, Terminal::Move)
}

fn reopen_current_merchant(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    route: &Value,
) -> Result<Option<Vec<Value>>, RuleError> {
    use super::super::{blackstream_relics::triggers, monthly, shop, training};

    let Some([target]) = route.as_array().map(Vec::as_slice) else {
        return Ok(None);
    };
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Ok(None);
    };
    let mut player = current["player"].clone();
    if current["game"]["theme"] != "rogue_6"
        || player["state"] != "WAIT_MOVE"
        || has_pending(&player)
    {
        return Ok(None);
    }
    let Some((zone, node, _, _, _, map_node)) = super::super::cursor_node_with_index(&current) else {
        return Ok(None);
    };
    let Some(kind) = map_node["type"].as_i64().filter(|&kind| shop::is_rl06_merchant(kind)) else {
        return Ok(None);
    };
    if target.as_str() != Some(&node) || dynamics::bandits(state, &zone).contains_key(&node) {
        return Ok(None);
    }
    if crate::rlv2::exploration::shop_closed(state, "rogue_6", kind) {
        return Ok(None);
    }
    let Some(mut shelf) = crate::ext::ext_get(state, &["rlv2", "run", "scrapShops", &zone, &node])
    else {
        return Ok(None);
    };
    if scrap::overloaded(&current) {
        return Err(RuleError::bad_request("零件箱超载，无法移动"));
    }
    let remaining = current["module"]["gridZone"]["stepRemain"]
        .as_i64()
        .filter(|&remain| remain > 0)
        .ok_or_else(|| RuleError::bad_request("网格行动力不足"))?;
    let detail = pkg
        .record(super::super::RLV2_TABLE, super::super::RLV2_DETAILS, "rogue_6")
        .ok_or_else(|| RuleError::internal("黑流树海主题缺失"))?;

    let mut candidate = state.fork();
    let event = super::super::next_event_index(&mut candidate)?;
    training::spent(&mut candidate, &current, "moveAp", 1)?;
    monthly::visit_node(&mut candidate, pkg, kind);
    current["module"]["gridZone"]["stepRemain"] = json!(remaining - 1);
    // 原地进店需消耗行动力，并触发到店效果。零距离不计移动或载具使用。
    let mut pushes = scrap::movement_effects(
        &mut candidate, pkg, &mut current, &mut player, now, kind, 0, 0, None,
    )?;
    pushes.extend(triggers::shop_visit(
        &mut candidate, pkg, &mut current, &mut player, &zone, &node, kind, now,
    )?);
    triggers::dynamic_layers(&mut candidate, pkg, &mut current);
    shop::sync_rl06_merchant_shelf(pkg, &detail, &current, &mut shelf);
    shop::sync_rl06_scrap_recycle(&mut shelf, &current, &detail);
    shop::project_rl06_shelf(&mut current, &zone, &node, &shelf);
    let mut pending = player["pending"].as_array().cloned().unwrap_or_default();
    pending.push(json!({
        "index": format!("e_{event}"),
        "type": "BATTLE_SHOP",
        "content": {"battleShop": shelf},
    }));
    player["pending"] = Value::Array(pending);
    player["state"] = json!("PENDING");
    candidate.set_value(&["rlv2", "current", "module"], current["module"].take())?;
    candidate.set_value(&["rlv2", "current", "player"], player)?;
    if let Some(inventory) = current.get_mut("inventory") {
        candidate.set_value(&["rlv2", "current", "inventory"], inventory.take())?;
    }
    pushes.push(push::node_arrive(kind));
    *state = candidate;
    Ok(Some(pushes))
}

pub(crate) fn move_and_battle_start(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    route: &Value,
    stage_id: &str,
    squad: &Value,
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
            squad,
        },
    )
}

pub(crate) fn empty_step(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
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
    let mut candidate = state.fork();
    super::super::run_counter_add(&mut candidate, &["emptySteps"], 1);
    crate::rlv2::training::spent(&mut candidate, &current, "moveAp", 1)?;
    let mut pushes = Vec::new();
    if crate::rlv2::blackstream_mechanics::after_action(&mut candidate, pkg, now, &mut current, &mut player, &mut pushes)?
    {
        candidate.set_value(&["rlv2", "current", "map"], current["map"].take())?;
        candidate.set_value(&["rlv2", "current", "player"], player)?;
    }
    candidate.set_value(&["rlv2", "current", "module"], current["module"].take())?;
    *state = candidate;
    Ok(pushes)
}

pub(crate) fn read_step_zero(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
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
        return Ok(Vec::new());
    }
    let mut player = player;
    let mut candidate = state.fork();
    current["module"]["gridZone"]["needConfirmStepZero"] = json!(false);
    player["state"] = json!(if has_pending(&player) {
        "PENDING"
    } else {
        "WAIT_MOVE"
    });
    let mut pushes = Vec::new();
    if crate::rlv2::blackstream_mechanics::after_action(&mut candidate, pkg, now, &mut current, &mut player, &mut pushes)?
    {
        candidate.set_value(&["rlv2", "current", "map"], current["map"].take())?;
    }
    candidate.set_value(&["rlv2", "current", "module"], current["module"].take())?;
    candidate.set_value(&["rlv2", "current", "player"], player)?;
    *state = candidate;
    Ok(pushes)
}
