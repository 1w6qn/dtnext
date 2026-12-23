use crate::rlv2::runtime::pending::EventKind;
use crate::rlv2::common::RunSection;
use crate::rlv2::development::effects::{self as native_growth, Effect as Growth};
#[path = "exploration/transitions.rs"]
pub(in crate::rlv2) mod policy;
use policy::{landing, zone_flow};

pub(super) use zone_flow::{FloorEntry, ZoneFlow, advance_zone_flow};

pub(super) use landing::{LandingIntent, LandingPlan, plan_landing, plan_grid_landing};
use dtnext_rules_core::prelude::*;
use super::runtime::{Decision,pending::PendingQueue};
use super::*;

/// A node visit is identified by the actual traversal, not by a wire event number or click time.
pub(in crate::rlv2) fn visit_key(player: &Value, zone: i64, x: i64, y: i64, arriving: bool) -> String {
    let same = |entry: &&Value| entry["zone"].as_i64() == Some(zone)
        && entry["position"]["x"].as_i64() == Some(x) && entry["position"]["y"].as_i64() == Some(y);
    let visits = player.field_array("trace").into_iter().flatten().filter(same).count();
    format!("{zone}:{x}:{y}:{}", (visits + usize::from(arriving)).max(1))
}

pub(in crate::rlv2) fn cursor_visit_key(player: &Value) -> Option<String> {
    let cursor = player.get("cursor")?;
    let pos = map::NodeCoord::parse(cursor.get("position")?)?;
    Some(visit_key(player, cursor.field_i64("zone")?, pos.x, pos.y, false))
}

pub(in crate::rlv2) fn complete_visit(state: &mut PlayerState, current: &Value, player: &Value) -> RuleResult {
    let Some(key) = cursor_visit_key(player) else { return Ok(()) };
    let cursor = &player["cursor"];
    let Some(zone) = cursor.field_i64("zone") else { return Ok(()) };
    let Some(node) = map::NodeCoord::parse(&cursor["position"]).and_then(|p| p.index()) else { return Ok(()) };
    let path = ["rlv2", "run", "completedVisits", &key];
    if let Some(kind) = current["map"]["zones"][zone.to_string()]["nodes"][node.to_string()].field_i64("type") {
        if crate::ext::ext_get(state, &path).is_none() {
            crate::ext::ext_set(state, &path, json!({"zone":zone,"node":node,"type":kind}))?;
        }
    }
    Ok(())
}

/// 开局前置事件可单独消费，处理后仍处于 INIT。实际进层时才生成地图与游标。
pub fn finish_event(state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64) -> RuleResult<Vec<Value>> {
    super::runtime::opening::finish(state, pkg, now)
}

pub(super) fn enter_first_main_floor(
    state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64, theme: &str,
    mut current: Value, mut player: Value, consumed: i64,
) -> RuleResult<Vec<Value>> {
    let rules = policy::require(theme)?;
    let event_seq = crate::ext::ext_get_i64(state, &["rlv2", "eventSeq"]).unwrap_or(consumed);
    let map_seed = random::RunRandom::load(state)?.derive(random::RngDomain::MapTopology, &[theme, "main", "1"]);
    let retained = saved_floor_cursor(&current, &player, 1, false)?;
    if let Some(cursor) = retained.as_ref().filter(|cursor| cursor["position"].is_object()) {
        player["cursor"] = cursor.clone();
        player["pending"] = json!([]);
        player["state"] = json!("WAIT_MOVE");
        state.save_part(RunSection::Player, player)?;
        return Ok(Vec::new());
    }
    let mut map = current.get("map").cloned().unwrap_or_else(|| json!({}));
    let truth = if retained.is_some() {
        None
    } else {
        let (generated, truth) = generate_run_zone(state, pkg, &theme, 1, map_seed)?;
        merge_generated_zones(&mut map, &generated);
        truth
    };
    let mut module = current.get("module").cloned().unwrap_or_else(|| json!({}));
    let retained = retained.is_some();
    let mut floor = policy::FirstFloor {
        state, pkg, current: &mut current, player: &mut player, map: &mut map,
        module: &mut module, now, seed: map_seed, retained,
    };
    (rules.first.prepare)(&mut floor)?;
    if let Some(truth) = truth {
        crate::ext::ext_set(floor.state, &["rlv2", "truth", "1"], truth)?;
        if rules.movement.paint_fog.is_none() {
            let raw = vision_value(floor.module);
            let distance = vision_distance(pkg, theme, raw).unwrap_or(raw);
            reveal_entry_layer(floor.state, "1", floor.map, distance)?;
        }
    }
    let mut pending = PendingQueue::default();
    if rules.first.predict {
        pending.extend([policy::predict_event(event_seq)]);
    }
    let next_seq = event_seq + i64::from(rules.first.predict);
    floor.player["state"] = json!(if rules.first.predict { "PENDING" } else { "WAIT_MOVE" });
    floor.player["cursor"] = json!({"zone":1,"position":null});
    (rules.first.on_cursor)(&mut floor)?;
    if !retained {
        floor.player["trace"] = json!([]);
    }
    pending.install(floor.player);
    (rules.first.before_player)(&mut floor)?;
    floor.state.save_part(RunSection::Player, &*floor.player)?;
    (rules.first.after_player)(&mut floor)?;
    floor.state.save_part(RunSection::Map, &*floor.map)?;
    floor.state.save_part(RunSection::Module, &*floor.module)?;
    set_event_seq(floor.state, next_seq)?;
    (rules.first.after_install)(&mut floor)?;
    if !floor.retained {
        let entry = common::require_current(floor.state)?;
        monthly::entered_first_zone(floor.state, pkg, &entry, 1, now)?;
    }
    Ok(Vec::new())
}

/// 官服的预测确认响应包含未变化的 record 和 map，只需修改 player。
pub fn confirm_predict(state: &mut PlayerState) -> RuleResult {
    let mut pending = PendingQueue::stored(state)?;
    let first = pending.front().filter(|event| event["type"] == "PREDICT").or_bad_request("当前没有待确认的预测")?;
    let id = super::runtime::pending::EventId::read(first)?;
    pending.consume_kind(id.as_str(), EventKind::Predict);
    pending.commit_ready(state)
}

/// 官服确认结局变化时保留 pending、cursor 和 trace。
pub fn read_ending_change(state: &mut PlayerState) -> RuleResult<bool> {
    let mut player = common::require_player(state)?;
    common::ensure_active(&player)?;
    if player["chgEnding"].as_bool() != Some(true) {
        return Ok(false);
    }
    player["chgEnding"] = json!(false);
    if matches!(player["state"].as_str(), Some("WAIT_MOVE" | "PENDING")) {
        let ready = if player["pending"].as_array().is_some_and(|entries| !entries.is_empty()) {
            "PENDING"
        } else {
            "WAIT_MOVE"
        };
        player["state"] = json!(ready);
    }
    state.save_part(RunSection::Player, player)?;
    Ok(true)
}

/// zoneReward 是已入包奖励的展示队列，确认时不能重复发奖。
pub fn confirm_zone_reward(state: &mut PlayerState, item_type: &str) -> RuleResult<bool> {
    RuleError::reject_if(item_type.is_empty(), "区域奖励类型不能为空")?;
    common::ensure_active(&common::require_player(state)?)?;
    state.remove_value_with_delta(&["rlv2", "current", "player", "zoneReward", item_type])
        .map_err(Into::into)
}

pub fn reroll_node(state: &mut PlayerState, pkg: &Package, now: i64, node_index: &str) -> RuleResult<bool> {
    let theme = common::require_theme(state)?;
    if node_index.is_empty() {
        return Ok(false);
    }
    if let Some(reroll) = policy::for_theme(&theme).and_then(|rules| rules.movement.reroll) {
        return reroll(state, pkg, now, node_index, &theme);
    }
    Ok(false)
}

pub fn move_to(state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64, to: &Value) -> RuleResult {
    let theme = current_theme(state);
    RuleError::reject_if(
        theme.as_deref().and_then(map::topology) == Some(map::MapTopology::WalkableGrid),
        "黑流树海必须使用网格移动",
    )?;
    crate::rlv2::runtime::ActionContext::new(state, pkg, now).apply(|candidate, pkg, now| {
        move_to_event(candidate, pkg, now, to)?;
        if let Some(rules) = theme.as_deref().and_then(policy::for_theme) {
            (rules.movement.after_column_move)(candidate, pkg)?;
        }
        Ok(())
    })
}

pub(super) fn shop_closed(cols: &crate::rlv2::map::ColumnMaps, state: &mut PlayerState, theme: &str, node_type: i64) -> bool {
    matches!(node_type, EV_BATTLE_SHOP | EV_SHOP)
        && map::shop_stages(cols, theme).is_some_and(|stages| stages.into_iter().any(|stage| {
            crate::ext::ext_get_i64(state, &["rlv2", "run", "wonStages", stage]).unwrap_or(0) > 0
        }))
}

pub(super) fn move_to_event(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    to: &Value,
) -> RuleResult {
    let theme = common::require_playable_theme(state, pkg)?;
    let current = common::require_current(state)?;
    let landing = plan_landing(state, pkg, &current, &theme, to, LandingIntent::Scene)?;
    open_landing(state, pkg, now, &theme, current, landing)
}

pub(super) fn open_grid_landing(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    proof: super::portal::GridLanding<'_>,
) -> RuleResult {
    let theme = common::require_playable_theme(state, pkg)?;
    let current = common::require_current(state)?;
    let landing = plan_grid_landing(state, &current, proof, LandingIntent::Scene)?;
    open_landing(state, pkg, now, &theme, current, landing)
}

fn open_landing(
    state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64, theme: &str, mut current: Value, landing: LandingPlan,
) -> RuleResult {
    let pool = active_pool_config(state, theme)?;
    let detail = common::theme_detail(pkg, theme)?;
    let rules = &policy::require(theme)?.node;
    let module_before_move = current.get("module").cloned();
    landing.apply_grid_projection(&mut current);
    let access = landing.begin(state, pkg, theme, &detail, &mut current, now)?;
    let index = next_event_index(state)?;
    let changed_inventory = rules.save_changed_inventory
        .then(|| (current["buff"].clone(), current["inventory"].clone()));
    let mut visit = policy::NodeVisit {
        state, pkg, detail: &detail, current: &mut current, landing: &landing,
        pool: pool.as_ref(), key_spend: access.key_spend, key_edge: access.key_edge, now, index,
    };
    (rules.enter)(&mut visit)?;
    let reward_keys = visit.state.get(&["rlv2", "outer", theme, "bank", "reward"])
        .and_then(|value| value.as_object().map(|items| items.keys().cloned().collect::<Vec<_>>()))
        .unwrap_or_default();
    let event = if let Some(event) = (rules.custom_event)(&mut visit)? {
        event
    } else if matches!(landing.kind, EV_BATTLE_SHOP | EV_SHOP) || (rules.extra_shop)(landing.kind) {
        open_node_shop(&mut visit, rules, theme, &reward_keys)?
    } else {
        open_node_scene(&mut visit, rules, theme)?
    };
    let rest_heal = if rules.rest_heal && visit.first_visit() && landing.kind == EV_REST {
        let learned = super::development::run_nodes(visit.state, theme);
        native_growth::amount(pkg, theme, learned.as_ref(), Growth::RestHeal, None)
            + native_growth::linked(pkg, theme, learned.as_ref(), &visit.current["game"], Growth::RestHeal, None)
    } else {
        0
    };
    landing.install_cursor(visit.current.get_mut("player").or_bad_request("当前没有进行中的集成战略对局")?);
    (rules.before_queue)(&mut visit, &event)?;
    let mut pending = PendingQueue::default();
    pending.extend([event]);
    pending.install(&mut visit.current["player"]);
    (rules.after_queue)(&mut visit)?;
    if rest_heal > 0 {
        let player = &mut visit.current["player"];
        add_hp(player, "current", rest_heal);
        clamp_hp_current(player);
    }
    landing.project_node(&mut visit.current["map"], now, None)?;
    (rules.after_projection)(&mut visit)?;
    let vision = vision_value(&visit.current["module"]);
    landing.reveal(visit.state, pkg, theme, vision, &mut visit.current["map"])?;
    (rules.after_reveal)(&mut visit)?;

    let mut player = common::player_from_current(visit.current)?;
    (rules.before_save_player)(&mut visit, &mut player)?;
    visit.state.save_part(RunSection::Player, player)?;
    let map = visit.current.get("map").or_bad_request("当前没有地图")?;
    visit.state.save_part(RunSection::Map, map)?;
    if let Some(spend) = &visit.key_spend {
        let key = match spend {
            RouteKeySpend::Vision => RunSection::Module,
            RouteKeySpend::Consumable => RunSection::Inventory,
        };
        visit.state.save_present(visit.current, &[key])?;
    }
    visit.state.save_changed(visit.current, RunSection::Module, &module_before_move)?;
    (rules.after_save)(&mut visit)?;
    if let Some((buff, inventory)) = changed_inventory {
        if visit.current["buff"] != buff {
            visit.state.save_part(RunSection::Buff, &visit.current["buff"])?;
        }
        if visit.current["inventory"] != inventory {
            visit.state.save_part(RunSection::Inventory, &visit.current["inventory"])?;
        }
    }
    super::endbook::note_current_scene(visit.state, pkg, now)
}

fn open_node_shop(
    visit: &mut policy::NodeVisit<'_, '_, '_>, rules: &policy::NodeRules, theme: &str, reward_keys: &[String],
) -> RuleResult<Value> {
    let closed = shop_closed(&crate::rlv2::catalog::loaded(visit.pkg)?.columns, visit.state, theme, visit.landing.kind);
    let zone = visit.landing.zone;
    let shop = if let Some(shop) = (rules.shop)(visit, closed)? {
        shop
    } else if closed {
        // Battle retains the existing free shelf. An empty shelf does not spawn or trigger stock.
        json!({
            "id": format!("zone_{zone}_shop"),
            "bank": {"open": false, "canPut": false, "canWithdraw": false, "withdraw": 0, "cost": 0},
            "goods": [], "hasBoss": false, "canBattle": false, "recycleCount": 0,
            "showRefresh": false, "refreshCnt": 0, "_done": false,
            "withdrawMethod":rules.withdraw,"refreshMethod":rules.refresh,
        })
    } else {
        (rules.before_stock)(visit)?;
        let mut shop = build_shop_content(
            visit.state, visit.detail, visit.pkg, visit.current, theme, zone, &visit.landing.node,
            reward_keys, visit.now, visit.index, super::shop::ShopRound::Direct(0), visit.pool,
        )?;
        (rules.after_stock)(visit, &mut shop)?;
        shop
    };
    Ok(json!({
        "index":format!("e_{}",visit.index), "type":"BATTLE_SHOP", "content":{"battleShop":shop},
    }))
}

fn open_node_scene(visit: &mut policy::NodeVisit<'_, '_, '_>, rules: &policy::NodeRules, theme: &str) -> RuleResult<Value> {
    let pinned = crate::ext::ext_get(
        visit.state, &["rlv2","portal","pinnedScenes",&visit.landing.zone.to_string(),&visit.landing.index],
    );
    // A theme can consume a newly triggered scene even when a portal's pinned scene wins.
    let special = (rules.scene)(visit)?;
    let portal = if visit.landing.sky {
        policy::require(theme)?.portal.branch.as_ref()
            .and_then(|branch| (branch.scene)(visit.state, visit.landing.zone, &visit.landing.index))
    } else { None };
    let mut player = visit.current.get("player").cloned().unwrap_or(Value::Null);
    let visit_id = visit_key(&player, visit.landing.zone, visit.landing.x, visit.landing.y, true);
    player["cursor"] = json!({"zone":visit.landing.zone, "position":{"x":visit.landing.x,"y":visit.landing.y}});
    let player = &player;
    let mut scene = if let Some(id) = pinned.as_ref().and_then(Value::as_str).or(special.as_deref()).or(portal.as_deref()) {
        let mut scene = super::choice::pinned_scene_content_native(visit.pkg, visit.detail, visit.current, player, id)?;
        let stream = random::RunRandom::load(visit.state)?.derive(random::RngDomain::Reward, &[theme, &visit_id, id, "preview"]);
        encounter::lock_previews(visit.state, visit.pkg, visit.detail, visit.current, &mut scene, stream, visit.now, visit.pool);
        scene
    } else {
        build_scene_content(
            visit.pkg, visit.state, visit.detail, theme, visit.landing.kind, visit.current,
            player, visit.now, &visit_id, visit.pool,
        )?
    };
    (rules.filter_scene)(visit, &mut scene)?;
    super::catalog::loaded(visit.pkg)?.ordinary_choices.project(visit.state, visit.pkg, visit.detail, visit.current, player, &mut scene);
    super::scene::ensure_exit(&mut scene);
    Ok(json!({"index":format!("e_{}",visit.index),"type":"SCENE","content":{"scene":scene}}))
}

pub(super) fn node_position_is(node: &Value, x: i64, y: i64) -> bool {
    map::NodeCoord::parse(&node["pos"]) == Some(map::NodeCoord::new(x, y))
}

pub(super) fn copper_vertical(pkg: &Package, current: &Value) -> bool {
    current["game"]["theme"].as_str().and_then(policy::for_theme)
        .is_some_and(|rules| (rules.movement.vertical)(pkg, current))
}

pub(super) fn check_reachable(
    nodes: &Map<String, Value>,
    from: &Value,
    x: i64,
    y: i64,
    entry_x: i64,
    vertical: bool,
) -> RuleResult<bool> {
    let graph = map::ZoneGraph::new(nodes);
    let target = map::NodeCoord::new(x,y);
    match from {
        Value::Object(_) => {
            let origin=map::NodeCoord::parse(from).or_bad_request("当前位置无效")?;
            RuleError::reject_if(origin == target, "已经在该节点")?;
            RuleError::reject_if(graph.contains_at(target, |node| node.get("fts").is_some()), "目标节点已经过")?;
            let (_, current) = graph.at(origin).or_bad_request("当前节点不存在")?;
            if vertical && origin.x == x && origin.y.abs_diff(y) == 1 {
                return Ok(false);
            }
            map::ZoneGraph::edge_to(current,target)
                .map(|edge| edge.field_bool("key").unwrap_or(false)).or_bad_request("目标节点不可达")
        }
        _ => {
            RuleError::reject_if(x != entry_x, "新层入口只能选择第一列节点")?;
            Ok(false)
        }
    }
}

pub(super) fn clear_run_context(state: &mut PlayerState) -> RuleResult {
    for key in ["truth", "battle", "shopRefresh", "portal", "run"] {
        crate::ext::ext_remove(state, &["rlv2", key])?;
    }
    Ok(())
}

const EV_UNKNOWN: i64 = 256;
pub(super) const HIDE_BATTLE: i64 = 2;
pub(super) const HIDE_INVISIBLE: i64 = 1;

/// A saved map is state, not a request to reroll. A grid also needs its matching
/// play-state and a recorded position; a column map starts before its first column.
pub(super) fn saved_floor_cursor(current: &Value, player: &Value, zone: i64, grid: bool) -> RuleResult<Option<Value>> {
    let Some(row) = current["map"]["zones"].get(zone.to_string()) else { return Ok(None) };
    let id = row.field_str("id").filter(|id| !id.is_empty()).or_bad_request("已有地图缺少区域标识，未重建")?;
    let nodes = row.field_object("nodes").filter(|nodes| !nodes.is_empty()).or_bad_request("已有地图缺少节点，未重建")?;
    RuleError::reject_if(row.field_i64("index").is_some_and(|index| index != zone), "已有地图的区域标识不符，未重建")?;
    let grid_nodes = if grid {
        let module = &current["module"]["gridZone"];
        RuleError::reject_if(!module.field_i64("stepRemain").is_some_and(|steps| steps >= 0), "已有网格缺少行动点，未重建")?;
        Some(module["zones"][id].field_object("nodes").filter(|nodes| !nodes.is_empty())
            .or_bad_request("已有地图缺少对应网格，未重建")?)
    } else { None };
    let mut cursors = player.get("cursor").into_iter()
        .chain(player.field_array("trace").into_iter().flatten().rev())
        .filter(|cursor| cursor.field_i64("zone") == Some(zone));
    if let Some(position) = cursors.find_map(|c| c.get("position").filter(|p| !p.is_null())) {
        let key = position.field_i64("x").filter(|x| *x >= 0).and_then(|x|
            x.checked_mul(100)?.checked_add(position.field_i64("y").filter(|y| (0..100).contains(y))?)
        ).map(|key| key.to_string()).or_bad_request("已有地图的游标无效，未重建")?;
        RuleError::reject_if(nodes.get(&key).is_none_or(|node| node["pos"]["x"] != position["x"] || node["pos"]["y"] != position["y"])
            || grid_nodes.is_some_and(|nodes| !nodes.contains_key(&key)), "已有地图的游标没有对应节点，未重建")?;
        return Ok(Some(json!({"zone":zone,"position":position})));
    }
    if grid {
        return Err(RuleError::bad_request("已有网格无可确认的入场位置，未重建"));
    }
    Ok(Some(json!({"zone":zone,"position":null})))
}

pub(super) fn truth_zone(state: &mut PlayerState, zone_key: &str) -> Option<Value> {
    crate::ext::ext_get(state, &["rlv2", "truth", zone_key])
}

pub(super) fn generate_run_zone(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    zone: i64,
    seed: u64,
) -> RuleResult<(Value, Option<Value>)> {
    generate_run_zone_inner(state, pkg, theme, zone, seed, false)
}

fn generate_run_zone_inner(
    state: &mut PlayerState, pkg: &Package, theme: &str, zone: i64, seed: u64, replacing: bool,
) -> RuleResult<(Value, Option<Value>)> {
    let config = map::custom_floor_config(state, pkg, theme, zone, "区域地图")?;
    let pool = active_pool_config(state, theme)?;
    let rules = policy::require(theme)?;
    let mut draft = policy::MapDraft {
        state, pkg, theme, zone, seed, config: &config, pool: pool.as_ref(), replacing,
    };
    let mut generated = if let Some(custom) = (rules.generation.generate)(&mut draft)? {
        custom
    } else {
        let (map, truth) = map::generate_zone(pkg, theme, zone, seed, Some(&config))?;
        policy::GeneratedFloor { map, truth, fixed: false }
    };
    if !generated.fixed {
        if let (Some(pool), Some(detail)) = (pool.as_ref(), pkg.rogue_detail(theme)) {
            map::apply_stage_pool_config(&mut generated.map, generated.truth.as_mut(), &detail, theme, zone, seed, pool);
        }
        (rules.generation.finalize)(&mut draft, &mut generated)?;
    }
    Ok((generated.map, generated.truth))
}

pub(super) fn truth_node(
    state: &mut PlayerState,
    zone_key: &str,
    node_index: &str,
) -> Option<(i64, Option<String>)> {
    let zone = truth_zone(state, zone_key)?;
    let node = zone.get("nodes")?.get(node_index)?;
    let ty = node.field_i64("type")?;
    let stage = node.field_str("stage")
        .map(str::to_string);
    Some((ty, stage))
}

pub(super) fn vision_value(module: &Value) -> i64 {
    module
        .get("vision")
        .and_then(|vision| vision.get("value"))
        .and_then(Value::as_i64)
        .unwrap_or(0)
}

/// SightNum identifies the native VisionDatas row. DividedDis is its
/// map information distance; UI Level and the forecast flag are not distances.
fn vision_distance(pkg: &Package, theme: &str, value: i64) -> Option<i64> {
    let module = pkg.rogue_module(theme)?;
    let vision = module.table("Vision")?;
    let mut top = None;
    for entry in vision.records("VisionDatas") {
        let sight = entry.i64_or_zero("Key");
        let Some(row) = entry.table("Value").filter(|row| row.i64_or_zero("SightNum") == sight) else {
            continue;
        };
        let Some(distance) = row.i64("DividedDis").or_else(|| (sight == 0).then_some(0))
            .filter(|distance| *distance >= 0)
        else {
            continue;
        };
        if sight == value {
            return Some(distance);
        }
        if sight >= 0 && top.is_none_or(|(max, _)| sight > max) {
            top = Some((sight, distance));
        }
    }
    // Relics may extend the counter beyond the authored map-visibility tiers.
    // Only the lookup saturates; real vision and over-cap Buffs remain separate.
    top.filter(|(max, _)| value > *max).map(|(_, distance)| distance)
}

fn sight_columns(map: &Value, zone_key: &str, start: i64, span: i64) -> Vec<i64> {
    let end = start.saturating_add(span.max(1));
    map["zones"][zone_key]["nodes"].object_values().filter_map(node_pos_x)
        .filter(|x| (start..end).contains(x))
        .collect::<std::collections::BTreeSet<_>>().into_iter().collect()
}

pub(super) fn vision_max(pkg: &Package, theme: &str) -> Option<i64> {
    let module = pkg.rogue_module(theme)?;
    let vision = module.table("Vision")?;
    vision.table("ModuleConsts")?.i64("MaxVision")
}

pub(super) fn set_vision_value(module: &mut Value, value: i64, max: Option<i64>) {
    let vision = some_or!(module.get_mut("vision").and_then(Value::as_object_mut), return);
    let value = value.max(0);
    let value = match max {
        Some(max) => value.min(max.max(0)),
        None => value,
    };
    vision.insert("value".into(), json!(value));
    if let Some(max) = max {
        vision.insert("isMax".into(), json!(value >= max));
    }
}

pub(super) fn node_pos_x(node: &Value) -> Option<i64> {
    node.get("pos")
        .and_then(|pos| pos.get("x"))
        .and_then(Value::as_i64)
}

/// 层内已访问列：列内任一节点 fts>0（官方已访问列不回退）。
fn visited_columns(nodes: &Map<String, Value>) -> Vec<i64> {
    let mut out: Vec<i64> = Vec::new();
    for node in nodes.values() {
        if node.field_i64("fts").unwrap_or(0) > 0 {
            if let Some(x) = node_pos_x(node) {
                if !out.contains(&x) {
                    out.push(x);
                }
            }
        }
    }
    out
}

/// 层内 BOSS 列：shadow 真实 type 含 BATTLE_BOSS（官方任意时刻 BOSS 列可见）。
fn boss_columns(truth: &Value) -> Vec<i64> {
    let mut out: Vec<i64> = Vec::new();
    let nodes = some_or!(truth.field_object("nodes"), return out);
    for (index, node) in nodes {
        let ty = node.field_i64("type").unwrap_or(0);
        if ty & 0b100 == 0 {
            continue;
        }
        let x = some_or!(index.parse::<i64>().ok().map(|value| value / 100), continue);
        if !out.contains(&x) {
            out.push(x);
        }
    }
    out
}

/// 官服 1701→1703 显示可见性会回退，已访问列与首领列除外。
pub(super) fn recompute_fog(
    state: &mut PlayerState,
    zone_key: &str,
    map: &mut Value,
    visible_columns: &[i64],
    cursor: Option<&Value>,
) -> RuleResult<bool> {
    project_fog(state, zone_key, map, visible_columns, cursor, false)
}

fn project_fog(
    state: &mut PlayerState,
    zone_key: &str,
    map: &mut Value,
    visible_columns: &[i64],
    cursor: Option<&Value>,
    defer_adjacent_battle: bool,
) -> RuleResult<bool> {
    let is_portal_zone = map
        .get("zones")
        .and_then(|zones| zones.get(zone_key))
        .and_then(|zone| zone.get("id"))
        .and_then(Value::as_str)
        .is_some_and(|id| id.starts_with("zone_s_"));
    let truth = some_or!(truth_zone(state, zone_key), return Ok(false));
    let movement = current_theme(state).as_deref().and_then(policy::for_theme).map(|rules| &rules.movement);
    if let Some(paint) = movement.and_then(|rules| rules.paint_fog) {
        let zone = some_or!(map.get_mut("zones").and_then(|zones| zones.get_mut(zone_key)), return Ok(false));
        return Ok(paint(zone, &truth));
    }
    let truth_nodes = truth.field_object("nodes")
        .cloned()
        .unwrap_or_default();
    let Some(nodes) = map
        .get_mut("zones")
        .and_then(|zones| zones.get_mut(zone_key))
        .and_then(|zone| zone.get_mut("nodes"))
        .and_then(Value::as_object_mut)
    else {
        return Ok(false);
    };
    let before = Value::Object(nodes.clone());
    let visited = visited_columns(nodes);
    let boss = boss_columns(&truth);
    let entry = nodes.values().filter_map(node_pos_x).min();
    let next = cursor.and_then(|pos| nodes.values().find(|node| &node["pos"] == pos))
        .and_then(|node| node["next"].as_array()).cloned().unwrap_or_default();
    for (index, node) in nodes.iter_mut() {
        let x = some_or!(node_pos_x(node), continue);
        let has_visibility = node.get("visibility").is_some();
        let truth_node = truth_nodes.get(index);
        let real_ty = truth_node
            .and_then(|value| value.get("type"))
            .and_then(Value::as_i64)
            .unwrap_or_else(|| node.field_i64("type").unwrap_or(0));
        let visible = visible_columns.contains(&x) || visited.contains(&x) || boss.contains(&x)
            || truth_node.and_then(|node| node["totemVisible"].as_bool()).unwrap_or(false);
        if visible {
            node["type"] = json!(real_ty);
            if has_visibility {
                node["visibility"] = json!(if !visited.contains(&x)
                    { movement.map_or(0, |rules| (rules.unvisited_visibility)(node)) } else { 0 });
            }
            if let Some(rules) = movement {
                (rules.project_revealed)(node, is_portal_zone, real_ty);
            }
            let playable = boss.contains(&x) || node.get("fts").is_some()
                || (cursor.is_none() && Some(x) == entry)
                || ((!defer_adjacent_battle || real_ty & 0b11 == 0)
                    && next.iter().any(|edge| edge["x"] == node["pos"]["x"] && edge["y"] == node["pos"]["y"]));
            if playable && node.get("stage").is_none()
                && (real_ty & 0b111 != 0 || matches!(real_ty, EV_BATTLE_SHOP | EV_SHOP))
            {
                if let Some(stage) = truth_node
                    .and_then(|value| value.get("stage"))
                    .and_then(Value::as_str)
                {
                    node["stage"] = json!(stage);
                }
            }
        } else {
            let kind = if real_ty & 0b111 != 0 {
                HIDE_BATTLE
            } else {
                HIDE_INVISIBLE
            };
            node["type"] = json!(EV_UNKNOWN);
            if has_visibility {
                node["visibility"] = json!(kind);
            }
            if node.as_object_mut().and_then(|object| object.remove("stage")).is_some() {
                state.remove_value_with_delta(&[
                    "rlv2", "current", "map", "zones", zone_key, "nodes", index, "stage",
                ])?;
            }
        }
    }
    Ok(Value::Object(nodes.clone()) != before)
}

fn reveal_entry_layer(
    state: &mut PlayerState,
    zone_key: &str,
    map: &mut Value,
    vision: i64,
) -> RuleResult<bool> {
    let Some(nodes) = map
        .get("zones")
        .and_then(|zones| zones.get(zone_key))
        .and_then(|zone| zone.get("nodes"))
        .and_then(Value::as_object)
    else {
        return Ok(false);
    };
    let entry_x = nodes.values().filter_map(node_pos_x).min().unwrap_or(0);
    let visible = sight_columns(map, zone_key, entry_x, vision.saturating_sub(1));
    recompute_fog(state, zone_key, map, &visible, None)
}

pub(super) fn refresh_cursor_fog(state: &mut PlayerState, pkg: &Package, current: &mut Value) -> RuleResult {
    let theme = current["game"]["theme"].as_str().unwrap_or_default();
    let raw = vision_value(&current["module"]);
    let distance = vision_distance(pkg, theme, raw).unwrap_or(raw);

    let Some(zone) = current
        .get("player")
        .and_then(|player| player.get("cursor"))
        .and_then(|cursor| cursor.get("zone"))
        .and_then(Value::as_i64)
    else {
        return Ok(());
    };
    if zone <= 0 {
        return Ok(());
    }
    if current["game"]["theme"].as_str().and_then(policy::for_theme)
        .is_some_and(|rules| rules.movement.reveal_before_entry)
        && current["player"]["cursor"]["position"].is_null()
    {
        if let Some(map) = current.get_mut("map") {
            reveal_entry_layer(state, &zone.to_string(), map, distance)?;
        }
        return Ok(());
    }
    let Some(cx) = current
        .get("player")
        .and_then(|player| player.get("cursor"))
        .and_then(|cursor| cursor.get("position"))
        .and_then(|position| position.get("x"))
        .and_then(Value::as_i64)
    else {
        return Ok(());
    };
    let mut map = some_or!(current.get("map").cloned(), return Ok(()));
    let zone_key = zone.to_string();
    let visible = sight_columns(&map, &zone_key, cx, distance);
    // Sami 1681/1687: a vision reward reveals the adjacent battle type now;
    // the stage first appears when the reward is closed and movement resumes.
    let defer_adjacent_battle = theme == "rogue_3" && PendingQueue::view(&current["player"])
        .iter().any(|event| EventKind::read(event) == Some(EventKind::BattleReward));
    project_fog(
        state, &zone_key, &mut map, &visible, current.pointer("/player/cursor/position"),
        defer_adjacent_battle,
    )?;
    current["map"] = map;
    Ok(())
}

pub(super) enum RouteKeySpend {
    Vision,
    Consumable,
}

/// 原包指定路线费用，有独立资源账本的主题通过移动能力扣费。
pub(super) fn spend_route_key(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    detail: &Record<'_>,
    current: &mut Value,
    surcharge: i64,
) -> RuleResult<Option<RouteKeySpend>> {
    let game_const = detail.table("GameConst");
    let item_id = game_const
        .as_ref()
        .and_then(|consts| consts.str("UnlockRouteItemId"))
        .unwrap_or_default()
        .to_string();
    if item_id.is_empty() {
        return Ok(None);
    }
    let count = game_const
        .as_ref()
        .and_then(|consts| consts.i64("UnlockRouteItemCount"))
        .unwrap_or(1)
        .max(1)
        .saturating_add(surcharge.max(0));
    if let Some(rules) = policy::for_theme(theme) {
        if let Some(spent) = (rules.movement.debit_key)(pkg, current, &item_id, count)? {
            return Ok(spent);
        }
    }
    let have = current
        .get("inventory")
        .and_then(|inventory| inventory.get("consumable"))
        .and_then(|consumable| consumable.get(&item_id))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    RuleError::reject_if(have < count, "钥匙不足，无法开启该路线")?;
    consumable_add(current, &item_id, -count);
    if roguelike_item_type(pkg, detail, &item_id).as_deref() == Some("KEY_POINT") {
        super::monthly::note_item_use(state, pkg, &current["game"], "KEY_POINT", count)?;
    }
    Ok(Some(RouteKeySpend::Consumable))
}
