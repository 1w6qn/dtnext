//! Grid events and visibility; route costs and movement stay in the grid driver.

pub(in crate::rlv2) mod dynamics {
    use dtnext_rules_core::some_or;
    use crate::rlv2::portal::grid::*;

    const THEME: &str = "rogue_6";
    const BANDIT_STAGES: &[&str] = &["ro6_t_8", "ro6_t_9"];
    const CAMP_STAGES: &[&str] = &["ro6_t_10", "ro6_t_11"];

    type Bandits = BTreeMap<String, String>;

    fn savage_buoy(pkg: &Package) -> Option<&str> {
        let grid = pkg.rogue_module(THEME)?.table("GridZone")?;
        let id = grid.table("ModuleConsts")?.nonempty_str("SavageBubble")?;
        let buoy = grid.dict_record("BuoyItemDatas", id)?;
        (buoy.nonempty_str("ItemId") == Some(id) && buoy.bool("IsVisible") == Some(true)).then_some(id)
    }

    fn project_savage_buoy(node: &mut Value, marker: &str) -> bool {
        if node["attach"].array_items().any(|id| id.as_str() == Some(marker)) {
            return false;
        }
        crate::rlv2::rogue_6_mechanics::attach(node, marker);
        true
    }

    fn without_buoy(tags: &Value, marker: &str) -> Option<Vec<Value>> {
        let before = tags.as_array()?;
        let remaining: Vec<_> = before.iter().filter(|id| id.as_str() != Some(marker)).cloned().collect();
        (remaining.len() != before.len()).then_some(remaining)
    }

    pub(in crate::rlv2) fn view_radius(state: &mut PlayerState, pkg: &Package, current: &Value, visiting: bool) -> RuleResult<usize> {
        // The package states that this growth node expands sight; its radii are
        // explicit local rules. Initial visibility and entering a viewpoint differ.
        let frozen = crate::rlv2::development::run_unlocked(state);
        let expanded = crate::rlv2::development::effects::linked(pkg,THEME,frozen.as_ref(),&current["game"],
            crate::rlv2::development::effects::Effect::ExpandedViewpoint,None)>0;
        let local=crate::rlv2::buffs::View::new(THEME).with_package(pkg).with_current(current);
        let count=|phase:&str,key:&str| local.amount(phase,key)
            .filter(|v|v.is_finite() && v.fract()==0.0 && *v>=0.0 && *v<=u16::MAX as f64)
            .map(|v|v as usize).ok_or_else(||RuleError::bad_request(format!("缺少黑流羽瞰点参数：{key}")));
        let mut radius=count("map","viewpoint_radius")?;
        if expanded {radius+=count("map","expanded_viewpoint_bonus")?;}
        if visiting {radius+=count("enterViewpoint","viewpoint_radius_bonus")?;}
        Ok(radius)
    }

    pub(in crate::rlv2) fn nearby<'a>(
        nodes: &'a Map<String, Value>,
        center: &str,
        radius: usize,
    ) -> impl Iterator<Item = &'a String> {
        let center = nodes.get(center).and_then(|node| node_index(&node["pos"]));
        nodes.iter().filter_map(move |(id, node)| {
            let center = center?;
            let pos = node_index(&node["pos"])?;
            let distance = (pos / 100).abs_diff(center / 100) + (pos % 100).abs_diff(center % 100);
            (distance <= radius as u64).then_some(id)
        })
    }

    pub(in crate::rlv2) fn neighbours(node: &Value) -> impl Iterator<Item = String> + '_ {
        node["next"].array_items()
            .filter_map(node_index)
            .map(|id| id.to_string())
    }

    pub(in crate::rlv2) fn tunnel_exit(
        nodes: &Map<String, Value>,
        grid: &Map<String, Value>,
        entry: &str,
    ) -> Option<String> {
        let mut tunnels = nodes.iter().filter_map(|(id, node)| {
            (has_node_index(id, node) && node_kind(node, grid.get(id)?) == Some(TUNNEL)).then_some(id)
        });
        let (a, b) = (tunnels.next()?, tunnels.next()?);
        if tunnels.next().is_some() {
            return None;
        }
        if a == entry {
            Some(b.clone())
        } else if b == entry {
            Some(a.clone())
        } else {
            None
        }
    }

    fn bandit_path(zone_key: &str) -> [&str; 4] {
        ["rlv2", "run", "gridBandits", zone_key]
    }

    pub(in crate::rlv2) fn bandits(state: &mut PlayerState, zone_key: &str) -> Bandits {
        crate::ext::ext_get(state, &bandit_path(zone_key))
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default()
    }

    pub(in crate::rlv2) fn is_wandering_resident(
        state: &mut PlayerState,
        zone: i64,
        node_id: &str,
    ) -> bool {
        let key = zone.to_string();
        let [a, b, c, d] = bandit_path(&key);
        state
            .get_str(&[crate::ext::EXT, a, b, c, d, node_id])
            .is_some()
    }

    fn nodes_mut<'a>(
        map: &'a mut Value,
        module: &'a mut Value,
        zone_key: &str,
    ) -> RuleResult<(&'a mut Map<String, Value>, &'a mut Map<String, Value>)> {
        let zone_id = map["zones"][zone_key]["id"].as_str().or_internal("网格区域缺少 ID")?.to_owned();
        let nodes = map
            .pointer_mut(&format!("/zones/{zone_key}/nodes"))
            .and_then(Value::as_object_mut).or_internal("当前网格区域地图缺失")?;
        let grid = module
            .pointer_mut(&format!("/gridZone/zones/{zone_id}/nodes"))
            .and_then(Value::as_object_mut).or_internal("当前网格区域节点缺失")?;
        Ok((nodes, grid))
    }

    fn reveal_initial_viewpoints(
        nodes: &mut Map<String, Value>,
        grid: &Map<String, Value>,
        radius: usize,
    ) {
        let revealed: BTreeSet<_> = nodes
            .iter()
            .filter(|(id, node)| {
                grid.get(*id).and_then(|cell| node_kind(node, cell)) == Some(RAIN_VIEW)
            })
            .flat_map(|(id, _)| nearby(nodes, id, radius).cloned())
            .collect();
        for id in revealed {
            nodes[&id]["visibility"] = json!(0);
        }
    }

    pub(in crate::rlv2) fn reveal_portal_viewpoints(map_zone: &mut Value, grid_zone: &Value, radius: usize) {
        if let Some((nodes, grid)) = map_zone["nodes"]
            .as_object_mut()
            .zip(grid_zone["nodes"].as_object())
        {
            reveal_initial_viewpoints(nodes, grid, radius);
        }
    }

    fn stage_pool<'a>(detail: &Record<'_>, ids: &'a [&'a str]) -> Vec<&'a str> {
        ids.iter()
            .copied()
            .filter(|id| contains_key(detail, "Stages", id))
            .collect()
    }

    // PRTS r450683 将据点五步内的出生点列为天然空地。
    fn nearby_glades(
        nodes: &Map<String, Value>,
        grid: &Map<String, Value>,
        camps: &[String],
        start: &str,
    ) -> Vec<String> {
        let mut remaining: VecDeque<_> = camps.iter().map(|id| (id.clone(), 0)).collect();
        let mut seen: BTreeSet<_> = camps.iter().cloned().collect();
        let mut glades = BTreeSet::new();
        while let Some((id, distance)) = remaining.pop_front() {
            if distance == 5 {
                continue;
            }
            let Some(node) = nodes.get(&id) else { continue };
            for next in neighbours(node) {
                if !seen.insert(next.clone()) {
                    continue;
                }
                if let Some((node, grid_node)) = nodes.get(&next).zip(grid.get(&next)) {
                    if next != start
                        && node_kind(node, grid_node) == Some(EMPTY_GLADE)
                        && grid_node["state"].as_i64() != Some(2)
                    {
                        glades.insert(next.clone());
                    }
                    remaining.push_back((next, distance + 1));
                }
            }
        }
        glades.into_iter().collect()
    }

    pub(in crate::rlv2) fn initialize_zone_dynamics(
        state: &mut PlayerState,
        pkg: &Package,
        detail: &Record<'_>,
        current: &mut Value,
        zone: i64,
        start: (usize, usize),
        _now: i64,
        recalled: bool,
    ) -> RuleResult {
        let zone_key = zone.to_string();
        let path = bandit_path(&zone_key);
        if crate::ext::ext_get(state, &path).is_some() {
            return Ok(());
        }
        let undead = current["map"]["zones"][&zone_key]["variation"]
            .as_array().is_some_and(|ids| ids.iter().any(|id| id.as_str() == Some("variation_6")));
        let eligible = undead
            || (1001..=1004).contains(&zone)
                && crate::rlv2::rogue_6_difficulty::DifficultyEffects::for_run(pkg, current)
                    .resident_camps();
        let radius = view_radius(state, pkg, current,false)?;
        let root = crate::rlv2::random::RunRandom::load(state)?;
        let mut rng = SeededRng::new(root.derive(crate::rlv2::random::RngDomain::MapContent,
            &[THEME, "residents", &zone_key, &start.0.to_string(), &start.1.to_string(), if recalled { "recalled" } else { "fresh" }]));
        let current = current.as_object_mut().or_internal("当前对局状态无效")?;
        let mut map = current.get("map").cloned().or_internal("当前地图缺失")?;
        let (nodes, grid) = nodes_mut(
            &mut map,
            current.get_mut("module").or_internal("当前模块缺失")?,
            &zone_key,
        )?;
        let camps_pool = stage_pool(detail, CAMP_STAGES);
        let mut camps = Vec::new();
        for (id, node) in nodes.iter_mut() {
            let grid_node = some_or!(grid.get_mut(id), continue);
            match node_kind(node, grid_node) {
                Some(TUNNEL) => {
                    node["visibility"] = json!(0);
                }
                Some(RESIDENT) if eligible && !camps_pool.is_empty() => {
                    let stage = camps_pool[random_index(&mut rng, camps_pool.len())];
                    node["stage"] = json!(stage);
                    grid_node["content"]["savage"] = json!({"stageId": stage});
                    camps.push(id.clone());
                    node["visibility"] = json!(0);
                }
                Some(RESIDENT) => {
                    node["type"] = json!(EMPTY_GLADE);
                    node.as_object_mut().expect("grid map node").remove("stage");
                    grid_node["content"] = json!({});
                }
                _ => {}
            }
        }
        reveal_initial_viewpoints(nodes, grid, radius);
        let stages = stage_pool(detail, BANDIT_STAGES);
        let marker = savage_buoy(pkg);
        let mut occupied = Bandits::new();
        if !camps.is_empty() && !stages.is_empty() {
            let start = format!("{}", start.0 * 100 + start.1);
            let mut glades = nearby_glades(nodes, grid, &camps, &start);
            let limit = if undead {
                6
            } else if recalled {
                random_index(&mut rng, 4)
            } else {
                3
            };
            for _ in 0..limit.min(glades.len()) {
                let index = random_index(&mut rng, glades.len());
                let id = glades.swap_remove(index);
                let stage = stages[random_index(&mut rng, stages.len())];
                grid[&id]["content"]["savage"] = json!({"stageId": stage});
                nodes[&id]["visibility"] = json!(0);
                if let Some(marker) = marker {
                    project_savage_buoy(&mut nodes[&id], marker);
                }
                occupied.insert(id, stage.to_string());
            }
        }
        current.insert("map".into(), map);
        crate::ext::ext_set(state, &path, json!(occupied))?;
        Ok(())
    }

    fn remove_savage_delta(state: &mut PlayerState, module_key: &str, id: &str) -> RuleResult {
        state.remove_value_with_delta(&[
            "rlv2", "current", "module", "gridZone", "zones", module_key, "nodes", id, "content",
            "savage",
        ])?;
        Ok(())
    }

    pub(in crate::rlv2) fn step_bandits(
        state: &mut PlayerState,
        pkg: &Package,
        map: &mut Value,
        module: &mut Value,
        zone_key: &str,
        player_id: &str,
        _now: i64,
        changed: &mut BTreeSet<String>,
    ) -> RuleResult {
        let before = bandits(state, zone_key);
        if before.is_empty() {
            return Ok(());
        }
        let eye = module["weather"]["eye"].as_str().map(str::to_owned);
        let ordinary = zone_key.parse::<i64>().is_ok_and(|zone| (1000..=1005).contains(&zone));
        let module_key = map["zones"][zone_key]["id"].as_str().or_internal("网格区域缺少 ID")?.to_owned();
        let (nodes, grid) = nodes_mut(map, module, zone_key)?;
        let path = ["rlv2", "run", "residentSteps", zone_key];
        let ordinal = crate::ext::ext_get_i64(state, &path).unwrap_or(0);
        crate::ext::ext_set_i64(state, &path, ordinal.checked_add(1).or_internal("居民移动次数溢出")?)?;
        let root = crate::rlv2::random::RunRandom::load(state)?;
        let mut rng = SeededRng::new(root.derive(crate::rlv2::random::RngDomain::Mechanism,
            &[THEME, "resident-walk", zone_key, player_id, &ordinal.to_string()]));
        let mut occupied = before.clone();
        let marker = savage_buoy(pkg);
        for (from, stage) in &before {
            // 不动玩家正在交战的覆盖；其他居民仍可移动。避免同一次响应内删后又加同一投影。
            if from == player_id {
                continue;
            }
            let node = some_or!(nodes.get(from), continue);
            let candidates: BTreeSet<_> = neighbours(node)
                .filter(|id| {
                    id != player_id
                        && !(ordinary && eye.as_deref() == Some(id.as_str()))
                        && !before.contains_key(id)
                        && !occupied.contains_key(id)
                        && nodes.get(id).zip(grid.get(id)).is_some_and(|(node, grid)| {
                            // 不能因驱逐把本层必须通过的终点改成空地。
                            node["zone_end"].as_bool() != Some(true)
                                && grid["state"].as_i64() != Some(2)
                                && node_kind(node, grid)
                                        .is_some_and(|kind| kind != RESIDENT && (kind == EMPTY_GLADE || !is_revisitable(kind)))
                        })
                })
                .collect();
            if candidates.is_empty() {
                continue;
            }
            let index = random_index(&mut rng, candidates.len());
            let to = candidates.into_iter().nth(index).expect("resident target");
            if let Some(content) = grid
                .get_mut(from)
                .and_then(|node| node.get_mut("content"))
                .and_then(Value::as_object_mut)
            {
                content.remove("savage");
            }
            remove_savage_delta(state, &module_key, from)?;
            if let Some(remaining) = marker.and_then(|marker| without_buoy(&nodes[from]["attach"], marker)) {
                if remaining.is_empty() {
                    nodes[from].as_object_mut().expect("validated grid node").remove("attach");
                    state.remove_value_with_delta(&[
                        "rlv2","current","map","zones",zone_key,"nodes",from,"attach",
                    ])?;
                } else {
                    nodes[from]["attach"] = Value::Array(remaining);
                }
            }
            nodes[&to]["visibility"] = json!(0);
            grid[&to]["content"]["savage"] = json!({"stageId": stage});
            occupied.remove(from);
            occupied.insert(to.clone(), stage.clone());
            changed.extend([from.clone(), to]);
        }
        if let Some(marker) = marker {
            for (id, stage) in &occupied {
                if grid.get(id).and_then(|cell| cell.pointer("/content/savage/stageId"))
                    .and_then(Value::as_str) == Some(stage.as_str())
                    && nodes.get_mut(id).is_some_and(|node| project_savage_buoy(node, marker))
                {
                    changed.insert(id.clone());
                }
            }
        }
        crate::ext::ext_set(state, &bandit_path(zone_key), json!(occupied))?;
        Ok(())
    }

    pub(in crate::rlv2) fn settle_resident_victory(
        state: &mut PlayerState,
        pkg: &Package,
        zone: i64,
        node_id: &str,
    ) -> RuleResult<Vec<Value>> {
        let zone_key = zone.to_string();
        let camp = state.get_i64(&[
            "rlv2", "current", "map", "zones", &zone_key, "nodes", node_id, "type",
        ]) == Some(RESIDENT);
        let mut occupied = bandits(state, &zone_key);
        let mut cleared = BTreeSet::new();
        if camp {
            cleared.extend(occupied.keys().cloned());
            occupied.clear();
        } else if !occupied.contains_key(node_id) {
            return Ok(Vec::new());
        } else {
            occupied.remove(node_id);
        }
        cleared.insert(node_id.to_owned());
        let module_key = state.get(&["rlv2", "current", "map", "zones", &zone_key, "id"])
            .and_then(|id| id.as_str().map(str::to_owned)).or_internal("网格区域缺少 ID")?;
        // The battle reducer already runs inside the action transaction.
        for id in &cleared {
            state.set_i64(
                &[
                    "rlv2", "current", "map", "zones", &zone_key, "nodes", id, "type",
                ],
                EMPTY_GLADE,
            )?;
            state.remove_value_with_delta(&[
                "rlv2", "current", "map", "zones", &zone_key, "nodes", id, "stage",
            ])?;
            remove_savage_delta(state, &module_key, id)?;
            if let Some(marker) = savage_buoy(pkg) {
                let path = ["rlv2","current","map","zones",&zone_key,"nodes",id,"attach"];
                if let Some(remaining) = state.get(&path).as_ref().and_then(|tags| without_buoy(tags, marker)) {
                    if remaining.is_empty() {
                        state.remove_value_with_delta(&path)?;
                    } else {
                        state.set_value(&path, Value::Array(remaining))?;
                    }
                }
            }
        }
        crate::ext::ext_set(state, &bandit_path(&zone_key), json!(occupied))?;
        Ok(vec![
            push::empty("rlv2SettleBandit"),
            push::node_change(cleared),
        ])
    }
}

pub(in crate::rlv2) mod quest {
    use crate::rlv2::portal::grid::*;

    const CHOICE_ENUM: &str = "enum__Torappu_RoguelikeGameChoiceType";

    struct Reveal {
        zone: String,
        target: String,
    }

    pub(in crate::rlv2) fn grid_quest_choice_available(
        pkg: &Package, current: &Value, player: &Value, id: &str,
    ) -> Option<bool> {
        plan(pkg, current, player, id).map(|result| result.is_ok())
    }

    pub(in crate::rlv2) fn grid_quest_choice(
        pkg: &Package, current: &mut Value, player: &Value, id: &str,
    ) -> RuleResult<Option<Vec<Value>>> {
        let Some(action) = plan(pkg, current, player, id).transpose()? else {
            return Ok(None);
        };
        let node = &mut current["map"]["zones"][&action.zone]["nodes"][&action.target];
        node["visibility"] = json!(0);
        Ok(Some(vec![push::node_change([action.target])]))
    }

    fn plan(pkg: &Package, current: &Value, player: &Value, id: &str) -> Option<RuleResult<Reveal>> {
        if current["game"]["theme"] != "rogue_6" || !matches!(id,
            "choice_ro6_task1_3" | "choice_ro6_task1_4" | "choice_ro6_task2_3" | "choice_ro6_task2_4")
        {
            return None;
        }
        let detail = pkg.rogue_detail("rogue_6")?;
        let item = detail.dict_record("Choices", id)?;
        match pkg.enum_name(CHOICE_ENUM, item.i64_or_zero("Type"))? {
            "MOVE" => Some(Err(RuleError::bad_request("原包未提供剧情前往的路径或行动力规则"))),
            "VISION" => Some(reveal(&detail, current, player, item.str("Description").unwrap_or_default())
                .or_bad_request("当前区域没有可以明确标记的目标")),
            _ => None,
        }
    }

    fn reveal(detail: &Record<'_>, current: &Value, player: &Value, text: &str) -> Option<Reveal> {
        let (kind, name, nearest) = match text {
            "仅标记地图上最近的“居民”据点，暂不前往" => (RESIDENT, "“居民”据点", true),
            "标记应急助力位置" => (EMERGENCY_AID, "应急助力", false),
            _ => return None,
        };
        if !detail.records("NodeTypeData").any(|row| row.i64_or_zero("Key") == kind
            && row.table("Value").and_then(|value| value.nonempty_str("Name")) == Some(name))
        {
            return None;
        }
        let zone = player["cursor"]["zone"].as_i64()?.to_string();
        let area = &current["map"]["zones"][&zone];
        let nodes = area["nodes"].as_object()?;
        let grid = current["module"]["gridZone"]["zones"][area["id"].as_str()?]["nodes"].as_object()?;
        let cursor = &player["cursor"]["position"];
        let origin = node_index(cursor)?.to_string();
        let (x, y) = cursor["x"].as_i64().zip(cursor["y"].as_i64())?;
        let valid = |id: &str, node: &Value| {
            has_node_index(id, node) && grid.get(id).is_some_and(|cell| cell["show"] != false)
        };
        if !nodes.get(&origin).is_some_and(|node| valid(&origin, node)) {
            return None;
        }
        let mut candidates = Vec::new();
        for (id, node) in nodes {
            if valid(id, node) && node_kind(node, &grid[id]) == Some(kind) {
                candidates.push(id);
            }
        }
        let first = *candidates.first()?;
        let target = if !nearest {
            // This option does not say which camp to choose if there is more than one.
            (candidates.len() == 1).then_some(first)?
        } else {
            let mut distances = BTreeMap::from([(origin.clone(), 0usize)]);
            let mut unvisited = VecDeque::from([origin]);
            while let Some(id) = unvisited.pop_front() {
                let distance = distances[&id] + 1;
                for next in dynamics::neighbours(&nodes[&id]) {
                    if !distances.contains_key(&next) && nodes.get(&next).is_some_and(|node| valid(&next, node)) {
                        distances.insert(next.clone(), distance);
                        unvisited.push_back(next);
                    }
                }
            }
            let mut ranks = Vec::new();
            for id in candidates {
                let pos = &nodes[id]["pos"];
                let (u, v) = pos["x"].as_i64().zip(pos["y"].as_i64())?;
                ranks.push((id, *distances.get(id)?, x.abs_diff(u).saturating_add(y.abs_diff(v))));
            }
            let (id, steps, cells) = *ranks.iter().min_by_key(|(_, steps, _)| *steps)?;
            // Without a native tie-breaker, reveal only a uniquely nearest camp
            // under both the current topology and the grid's distance convention.
            ranks.iter().all(|(other, other_steps, other_cells)| *other == id
                || (*other_steps > steps && *other_cells > cells)).then_some(id)?
        };
        Some(Reveal { zone, target: target.to_string() })
    }
}
