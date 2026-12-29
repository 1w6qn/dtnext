use super::layout::{blind_spot_types, build_zones, pick_template, pick_variation, stage_ids};
use super::*;

pub(crate) fn resolve_scene_node(current: &mut Value) {
    let Some(CursorNode { zone_key: zone, index: node, node: map_node, .. }) = cursor_node(current) else {
        return;
    };
    if map_node.get("fts").is_none() {
        return;
    }
    let zone_id = some_or!(current["map"]["zones"][zone]["id"].as_str(), return);
    let path = format!("/module/gridZone/zones/{zone_id}/nodes/{node}");
    let map_node = map_node.clone();
    let grid_node = some_or!(current.pointer_mut(&path), return);
    if grid_node["state"].as_i64() == Some(GRID_NOT_REACHED)
        && node_kind(&map_node, grid_node).is_some_and(|kind| !is_revisitable(kind))
    {
        grid_node["state"] = json!(GRID_FINISHED);
    }
}

pub(crate) fn finish_duel_node(state: &mut PlayerState, zone: i64, node: &str) -> RuleResult {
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
    let Some(CursorNode { zone_key, index: node, zone, node: map_node, .. }) = cursor_node(current)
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
    let zone_id = some_or!(current["map"]["zones"][zone_key]["id"].as_str(), return false);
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

pub(super) fn deferred_story(node: &Value, grid: &Value) -> bool {
    node["type"].as_i64() == Some(32_768) && grid["state"].as_i64() == Some(1)
}

// The caller validates and consumes MOVE scrap for choices 1-3, then owns the
// selected scene's pending-event removal and PENDING transition.
pub(crate) fn enter(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    choice: &str,
    zone_key: i64,
) -> RuleResult {
    RuleError::reject_if(current["game"]["theme"].as_str() != Some("rogue_6"), "黑潭仅适用于 rogue_6")?;
    let (zone_id, family) = resolve_target(detail, choice).or_bad_request("该选项不是黑潭入口")?;
    RuleError::reject_if(!(3000..3900).contains(&zone_key), "黑潭区域索引无效")?;
    let zone_key_str = zone_key.to_string();
    let module_key = zone_id.clone();
    let grid = current.pointer("/module/gridZone").or_bad_request("当前对局没有网格区域模块")?;
    if grid.field_object("zones").is_none()
        || current["map"]["zones"].as_object()
            .is_none()
    {
        return Err(RuleError::bad_request("当前网格区域数据无效"));
    }
    RuleError::reject_if(crate::ext::ext_get(state, PORTAL_PATH).is_some(), "当前已在黑潭中")?;
    if grid.pointer(&format!("/zones/{module_key}")).is_some()
        || current
            .pointer(&format!("/map/zones/{zone_key_str}"))
            .is_some()
    {
        return Err(RuleError::bad_request("黑潭区域索引已占用"));
    }

    let cursor = player.pointer("/cursor").or_bad_request("当前玩家位置无效")?;
    let return_zone = cursor.field_i64("zone").or_bad_request("当前玩家区域无效")?;
    RuleError::reject_if(!portal_family_available(family, return_zone), "该乌托邦不会出现在当前层")?;
    let position = cursor.get("position").or_bad_request("当前玩家位置无效")?;
    let return_x = position
        .field_i64("x").filter(|value| *value >= 0).or_bad_request("当前玩家坐标无效")?;
    let return_y = position.field_i64("y")
        .filter(|value| (0..100).contains(value)).or_bad_request("当前玩家坐标无效")?;
    let return_node = return_x
        .checked_mul(100).and_then(|value| value.checked_add(return_y)).or_bad_request("当前玩家坐标溢出")?;
    if current["map"]["zones"][return_zone.to_string()]["nodes"][return_node.to_string()]["type"].as_i64() != Some(PORTAL) {
        return Err(RuleError::bad_request("当前节点不是黑潭入口"));
    }
    require_new_portal_layout(state, pkg, return_zone)?;
    let initial_ap = crate::rogue_6_mechanics::secret_entry_ap(pkg, detail, &zone_id)
        .or_internal("当前内容包没有该黑潭区域的唯一步数奖励")?;
    let return_step_remain = grid.field_i64("stepRemain").unwrap_or(20);

    let random_seed = keyed(state, current, "rogue_6.portal", &format!("{choice}|{zone_key}"));
    let mut rng = SeededRng::new(random_seed);
    let variation = pick_variation(detail, family, &mut rng)?;
    let template = pick_template(pkg, family, &mut rng)?;
    let stages = stage_ids(detail, return_zone);
    let blind_spot = blind_spot_types(detail, &zone_id);
    RuleError::internal_if(family == 5 && blind_spot.is_empty(), "全知者盲区缺少节点池")?;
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
        dynamics::view_radius(state, pkg, current,false)?,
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
    current_candidate["module"]["gridZone"]["stepRemain"] = json!(initial_ap);
    current_candidate["module"]["gridZone"]["needConfirmStepZero"] = json!(true);
    current_candidate["map"]["zones"][&zone_key_str] = map_zone;
    if family == 6 {
        dynamics::initialize_zone_dynamics(state, pkg, detail, &mut current_candidate, zone_key, (start_x, start_y), false)?;
    }
    let return_id = current["map"]["zones"][return_zone.to_string()]["id"].as_str()
        .or_internal("黑潭返回区域缺少 ID")?;
    if let Some(source_node) = current_candidate.pointer_mut(&format!(
        "/module/gridZone/zones/{return_id}/nodes/{return_node}"
    )) {
        source_node["state"] = json!(2);
    }
    let cursor = player_candidate
        .pointer_mut("/cursor").and_then(Value::as_object_mut).or_bad_request("当前玩家位置无效")?;
    cursor.insert("zone".into(), json!(zone_key));
    cursor.insert("position".into(), json!({ "x": start_x, "y": start_y }));
    reveal_walkable_from_cursor(state, &mut current_candidate, &player_candidate["cursor"]);

    crate::rogue_6_mechanics::discover_domain(state, "buff", &variation)?;
    crate::ext::ext_set(state, PORTAL_PATH, portal)?;
    *current = current_candidate;
    *player = player_candidate;
    Ok(())
}

pub(crate) fn is_portal(state: &mut PlayerState, zone: i64) -> bool {
    crate::ext::ext_get_i64(state, &["rlv2", "run", "gridPortal", "zoneKey"]) == Some(zone)
}

pub(crate) fn variation(current: &Value, zone: i64) -> Option<&str> {
    (3000..3900).contains(&zone).then_some(())?;
    current["map"]["zones"][zone.to_string()]["variation"].get(0)?.as_str()
}

/// 在待办耗尽时结算落点，不能重复从已完成的商店或事件领取奖励。
pub(crate) fn complete_domain_node(
    state: &mut PlayerState,
    current: &Value,
    player: &mut Value,
) -> RuleResult {
    let zone = player["cursor"]["zone"].i64_or_zero();
    let Some(var) = variation(current, zone) else { return Ok(()) };
    let Some(node) = player.pointer("/cursor/position").and_then(node_index) else { return Ok(()) };
    let (zone, node) = (zone.to_string(), node.to_string());
    let cell = &current["map"]["zones"][&zone]["nodes"][&node];
    if cell.get("fts").is_none() {
        return Ok(());
    }
    let kind = cell["type"].i64_or_zero();
    let gold = match var {
        "variation_7" if kind != EMPTY_GLADE => 10,
        "variation_9" if kind == SACRIFICE => 5,
        _ => return Ok(()),
    };
    let path = ["rlv2", "run", "domainCompleted", &zone, &node];
    if crate::ext::ext_get_i64(state, &path).is_none() {
        crate::ext::ext_set_i64(state, &path, 1)?;
        crate::add_property_i64(player, "gold", gold);
    }
    Ok(())
}

pub(crate) fn leave(
    state: &mut PlayerState,
    current: &mut Value,
    player: &mut Value,
    zone: i64,
) -> RuleResult<bool> {
    let Some(portal) = crate::ext::ext_get(state, PORTAL_PATH)
        .filter(|portal| portal.field_i64("zoneKey") == Some(zone))
    else {
        return Ok(false);
    };
    let return_zone = portal.field_i64("returnZone").or_internal("黑潭返回区域缺失")?;
    let return_node = portal
        .field_i64("returnNode").filter(|value| *value >= 0).or_internal("黑潭返回节点无效")?;
    let return_step_remain = portal.field_i64("returnStepRemain")
        .unwrap_or(0);
    let zone_key = zone.to_string();
    let map_zone = &current["map"]["zones"][&zone_key];
    let module_key = map_zone["id"].as_str().or_internal("黑潭区域缺少 ID")?;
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
        .pointer_mut("/cursor").and_then(Value::as_object_mut).or_bad_request("当前玩家位置无效")?;
    cursor.insert("zone".into(), json!(return_zone));
    cursor.insert(
        "position".into(),
        json!({ "x": return_node / 100, "y": return_node % 100 }),
    );
    reveal_walkable_from_cursor(state, &mut current_candidate, &player_candidate["cursor"]);
    let has_pending = player_candidate.field_array("pending")
        .is_some_and(|pending| !pending.is_empty());
    player_candidate["state"] = json!(if has_pending { "PENDING" } else { "WAIT_MOVE" });

    // 黑潭离开后移除地图，同一种黑潭的不同访问按本局区域索引分别保留。
    crate::ext::ext_set(state, &["rlv2", "run", "gridPortalZones", &zone_key], json!({
        "id": module_key,
        "variation": map_zone["variation"].as_array().map(Vec::as_slice).unwrap_or_default(),
    }))?;
    state.remove_value_with_delta(&["rlv2", "current", "map", "zones", &zone_key])?;
    state.remove_value_with_delta(&[
        "rlv2",
        "current",
        "module",
        "gridZone",
        "zones",
        module_key,
    ])?;
    crate::rogue_6_battle::clear_duel_locks(state, &mut current_candidate)?;
    crate::ext::ext_remove(state, PORTAL_PATH)?;
    for branch in ["gridBandits", "scrapShops", "scrapSoldAtShop", "storeroomShops", "domainCompleted"] {
        crate::ext::ext_remove(state, &["rlv2", "run", branch, &zone_key])?;
    }
    crate::run_counter_add(state, &["passedZones"], 1);
    *current = current_candidate;
    *player = player_candidate;
    Ok(true)
}
