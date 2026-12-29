use super::*;

fn route_nodes(route: &Value) -> RuleResult<Vec<String>> {
    let nodes = route
        .as_array().filter(|nodes| !nodes.is_empty() && nodes.len() <= 256).or_bad_request("网格路线无效")?;
    nodes
        .iter()
        .map(|node| {
            let id = node.as_str().or_bad_request("网格节点索引无效")?;
            RuleError::reject_if(id.is_empty() || !id.bytes().all(|byte| byte.is_ascii_digit()), "网格节点索引无效")?;
            Ok(id.to_string())
        })
        .collect()
}

fn can_land(grid_node: &Value, kind: i64) -> bool {
    grid_node["state"].as_i64() != Some(2) || is_revisitable(kind)
}

pub(super) fn has_pending(player: &Value) -> bool {
    !crate::runtime::pending::PendingQueue::view(player).is_empty()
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
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    map_key: &str,
    origin: &str,
    position: &Value,
    requested: &[String],
    map_nodes: &Map<String, Value>,
    grid_nodes: &Map<String, Value>,
    occupied: &BTreeMap<String, String>,
) -> RuleResult<Option<VehicleMove>> {
    let active = some_or!(current.pointer("/module/scrap/activeVehicle"), return Ok(None));
    if active
        .get("isWalk")
        .is_some_and(|walk| walk.as_bool() == Some(true) || walk.as_i64() == Some(1))
    {
        return Ok(None);
    }
    let inst_id = active
        .field_str("instId").filter(|id| !id.is_empty()).or_bad_request("当前载具实例无效")?;
    let item = current["module"]["scrap"]["inventory"]
        .get(inst_id).or_bad_request("当前载具已不在零件箱中")?;
    let definition = item.field_str("id")
        .and_then(|id| scrap::move_definition(pkg, id)).or_bad_request("当前加工品不能用于移动")?;
    let count = definition.require_i64("Count")?;
    let used = item.field_i64("useCnt")
        .filter(|used| (0..count).contains(used)).or_bad_request("当前加工品没有可用次数")?;
    let cost = definition.require_i64("Step")?;
    RuleError::internal_if(cost < 0, "加工品行动力配置无效")?;
    // 2.7.91 的该效果只配置 LAST_CHANCE；先算实际成本，再校验行动力。
    let cost =
        if used + 1 == count && scrap::has_relic_buff(pkg, current, "vehicle_move_no_ap_cost") {
            0
        } else {
            cost
        };
    let range_type = definition.require_enum("RangeType", "enum__Torappu_RoguelikeMoveScrapRangeType")?;
    let offsets = match range_type {
        "RANGE" => {
            let module = scrap::module_definition(pkg).or_internal("零件模块配置缺失")?;
            let grids = definition
                .str("Range")
                .and_then(|id| module.dict_record("MoveScrapRangeData", id))
                .and_then(|range| range.list("Grids")).or_internal("加工品移动范围配置无效")?;
            let mut offsets = BTreeSet::new();
            for i in 0..grids.len() {
                let grid = grids.table(i).or_internal("加工品移动范围坐标无效")?;
                offsets.insert((grid.require_i64("Col")?, grid.require_i64("Row")?));
            }
            offsets
        }
        "FULL_MAP" | "FULL_ROW_COL" => BTreeSet::new(),
        _ => return Err(RuleError::internal("未知加工品移动范围")),
    };
    let filters = definition.list("Node").or_internal("加工品落点类型配置缺失")?;
    let origin_x = position["x"].as_i64().expect("validated grid position");
    let origin_y = position["y"].as_i64().expect("validated grid position");
    let available = |id: &str, node: &Value| {
        let grid_node = some_or!(grid_nodes.get(id).filter(|node| node.is_object()), return false);
        let kind = some_or!(node_kind(node, grid_node), return false);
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
            "FULL_MAP" => true,
            "FULL_ROW_COL" => row == 0 || col == 0,
            _ => offsets.contains(&(col, row)),
        }
    };
    let random = definition.require_bool("IsRandomMove")?;
    let destination = if random {
        let mut candidates = map_nodes
            .iter()
            .filter(|(id, node)| available(id, node))
            .map(|(id, _)| id)
            .collect::<Vec<_>>();
        RuleError::reject_if(candidates.is_empty(), "当前加工品没有可到达的节点")?;
        candidates.sort_unstable();
        let mut rng = SeededRng::new(keyed(
            state, current, "rogue_6.vehicle-target",
            &format!("{map_key}|{origin}|{inst_id}|{used}"),
        ));
        candidates[random_index(&mut rng, candidates.len())].clone()
    } else {
        // 原生载具路线可能以当前节点开头；起点不作为额外落点。
        let id = match requested {
            [id] => id,
            [start, id] if start == origin => id,
            _ => return Err(RuleError::bad_request("加工品移动只能选择一个落点")),
        };
        RuleError::reject_if(!available(id, &map_nodes[id]), "目标不在加工品的可移动范围内")?;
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

pub(super) fn prepare_route(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    route: &Value,
    quest: bool,
) -> RuleResult<MovePlan> {
    let ids = route_nodes(route)?;
    let player = current.get("player").or_bad_request("当前没有进行中的集成战略对局")?;
    RuleError::reject_if(player.field_str("state") != Some("WAIT_MOVE") || has_pending(player), "当前不处于网格移动状态")?;
    RuleError::reject_if(current["game"]["theme"].as_str() != Some("rogue_6"), "网格区域仅适用于 rogue_6")?;
    RuleError::reject_if(scrap::overloaded(current), "零件箱超载，无法移动")?;
    let zone = player["cursor"]["zone"].as_i64().filter(|zone| *zone > 0).or_bad_request("当前区域无效")?;
    let position = player.pointer("/cursor/position").or_bad_request("当前网格位置无效")?;
    let origin = node_index(position).or_bad_request("当前网格位置无效")?
        .to_string();
    let zones = current["map"]["zones"].as_object().or_bad_request("当前网格地图不存在")?;
    let map_key = zone.to_string();
    let zone_map = zones.get(&map_key).or_bad_request("当前网格地图不存在")?;
    let module_key = zone_map["id"].as_str().or_internal("网格区域缺少 ID")?.to_owned();
    let module_zone = current
        .pointer(&format!("/module/gridZone/zones/{module_key}")).or_bad_request("当前网格节点状态不存在")?;
    let grid_nodes = module_zone["nodes"].as_object().or_bad_request("当前网格节点状态无效")?;
    let map_nodes = zone_map["nodes"].as_object().or_bad_request("当前网格地图节点无效")?;
    let occupied = dynamics::bandits(state, &map_key);
    if !map_nodes
        .get(&origin)
        .is_some_and(|node| has_node_index(&origin, node))
        || !grid_nodes.get(&origin).is_some_and(Value::is_object)
    {
        return Err(RuleError::bad_request("当前网格节点不存在"));
    }
    for id in &ids {
        let map_node = map_nodes.get(id).or_bad_request("路线包含不存在的网格节点")?;
        if !grid_nodes.get(id).is_some_and(Value::is_object) || !has_node_index(id, map_node) {
            return Err(RuleError::bad_request("路线包含无效网格节点"));
        }
    }
    let requested = ids.last().expect("validated grid route");
    let requested_kind = node_kind(&map_nodes[requested], &grid_nodes[requested])
        .or_bad_request("目标网格节点类型无效")?;
    RuleError::reject_if(!can_land(&grid_nodes[requested], requested_kind), "不能再次进入已解决的网格节点")?;

    let mut vehicle = if quest {
        None
    } else {
        plan_vehicle(state, pkg, current, &map_key, &origin, position, &ids, map_nodes, grid_nodes, &occupied)?
    };
    let (route, cost) = if quest {
        // 剧情 MOVE 只给出直接目的地，未指定徒步路径、行动力价格或载具消耗。
        (ids, 0)
    } else if let Some(vehicle) = &vehicle {
        (vec![vehicle.destination.clone()], vehicle.cost)
    } else {
        validate_walk(&origin, &ids, map_nodes, grid_nodes, &occupied)?;
        let cost = ids.len() as i64;
        (ids, cost)
    };
    let last = route.last().expect("validated grid route");
    let map_node = map_nodes.get(last).or_internal("移动计划的落点不在网格地图中")?;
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
        .or_else(|| node_kind(map_node, grid_node)).or_bad_request("目标网格节点类型无效")?;
    if vehicle.as_ref().is_some_and(|move_| move_.change_kind.is_some())
        && crate::rogue_6_mechanics::active_weather(current, zone).is_eye(last)
    {
        return Err(RuleError::bad_request("不能改写实托邦的理想源节点"));
    }
    let kind = if resident_stage.is_some() {
        BATTLE_NORMAL
    } else {
        base_kind
    };
    RuleError::reject_if(last == &origin && kind != EMPTY_GLADE, "已经在该节点")?;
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
        grid_node["content"]["savage"]["stageId"].as_str()
            .or_else(|| map_node.field_str("stage"))
            .map(str::to_owned)
    };
    let remaining_ap = current["module"]["gridZone"]["stepRemain"].as_i64().filter(|ap| cost >= 0 && *ap >= cost).or_bad_request("网格行动力不足")?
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
        covered_stage: map_node.get("stage").cloned(),
        vehicle,
        hidden_before: map_nodes
            .iter()
            .filter(|(_, node)| node.field_i64("visibility") != Some(0))
            .map(|(id, _)| id.clone())
            .collect(),
    })
}

pub(super) fn has_node_index(id: &str, map_node: &Value) -> bool {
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
) -> RuleResult {
    let mut previous = origin;
    for (index, id) in route.iter().enumerate() {
        let target = crate::map::NodeCoord::parse(&map_nodes[id]["pos"])
            .or_bad_request("路线包含无效网格节点")?;
        if id == previous {
            RuleError::reject_if(route.len() != 1, "网格路线包含重复空步")?;
        } else if crate::map::ZoneGraph::edge_to(&map_nodes[previous], target).is_none() {
            return Err(RuleError::bad_request("网格路线包含不可达节点"));
        }
        let grid_node = &grid_nodes[id];
        if index + 1 < route.len() {
            RuleError::reject_if(occupied.contains_key(id), "不能越过流窜居民占领的节点")?;
            RuleError::reject_if(!walk_through(&map_nodes[id], grid_node), "网格路线经过尚未解锁的节点")?;
        }
        previous = id;
    }
    Ok(())
}

pub(super) fn reveal_walkable(
    state: &mut PlayerState,
    map: &mut Value,
    module: &Value,
    zone: &str,
    origin: &str,
    weather: &crate::rogue_6_effects::Weather,
) -> Vec<String> {
    let area = some_or!(map.get_mut("zones").and_then(|zones| zones.get_mut(zone)), return Vec::new());
    let Some(grid) = area["id"]
        .as_str()
        .and_then(|id| module["gridZone"]["zones"][id]["nodes"].as_object())
    else {
        return Vec::new();
    };
    let nodes = some_or!(area.get_mut("nodes").and_then(Value::as_object_mut), return Vec::new());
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
    let zone = some_or!(cursor["zone"].as_i64(), return Vec::new());
    let origin = some_or!(node_index(&cursor["position"]), return Vec::new());
    if current["game"]["theme"] != "rogue_6" || !current["map"].is_object() {
        return Vec::new();
    }
    let weather = crate::rogue_6_mechanics::active_weather(current, zone);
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
