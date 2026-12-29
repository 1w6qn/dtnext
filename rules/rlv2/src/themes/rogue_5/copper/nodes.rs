use super::*;

fn reroll_coin(pkg: &Package, current: &Value) -> Option<(String, i64)> {
    let module = document(pkg, "Copper")?;
    let coins = records(&module, "CopperData");
    let bag = current.pointer("/module/copper/bag")?.as_object()?;
    let mut normal = None;
    bag.iter().find_map(|(slot, item)| {
        if !drawn(item) || item["countDown"].i64_or_zero() <= 0 {
            return None;
        }
        let coin = coins.get(item["id"].as_str()?)?;
        coin_buffs(pkg, coin).into_iter().find_map(|buff| {
            if buff.key == "copper_gain_count_down" && buff.text("trig_type").as_deref() == Some("TAKE_OUT") {
                normal.get_or_insert((slot.clone(), 0));
            }
            if buff.key != "set_force_reroll_type_copper" {
                return None;
            }
            let kind = match buff.text("node_type").as_deref()? {
                "EXPEDITION" => EV_EXPEDITION,
                "BATTLE_SHOP" => EV_BATTLE_SHOP,
                "PORTAL" => EV_PORTAL,
                _ => return None,
            };
            Some((slot.clone(), kind))
        })
    }).or(normal)
}

fn rerollable(node: &Value, target_type: i64) -> bool {
    let kind = node["type"].i64_or_zero();
    matches!(kind, 1 | 2 | 16 | 32 | 1024 | 2048)
        && kind != target_type
        && node["fts"].i64_or_zero() == 0
        && node["zone_end"].as_bool() != Some(true)
}

pub(super) fn project_node_refresh(pkg: &Package, current: &mut Value) {
    let zone = current["player"]["cursor"]["zone"].i64_or_zero()
        .to_string();
    if current["map"]["zones"][&zone]["type"].as_str() == Some("SP") {
        return;
    }
    let target = reroll_coin(pkg, current).map(|(_, kind)| kind);
    let Some(nodes) = current
        .pointer_mut(&format!("/map/zones/{zone}/nodes"))
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    for node in nodes.values_mut() {
        node["refresh"] = json!({"usedCount": 0, "count": i64::from(target.is_some_and(|kind| rerollable(node, kind))), "cost": 0});
    }
}

fn link_vertical_neighbors(nodes: &mut Value, node: &str, x: i64, y: i64) {
    let Some(nodes) = nodes.as_object_mut() else { return };
    let mut neighbors = Vec::new();
    for other in nodes.values_mut() {
        let Some(row) = other["pos"]["y"].as_i64() else { continue };
        if other["pos"]["x"] == x && row.abs_diff(y) == 1 && other["zone_end"] != true {
            neighbors.push(row);
            link_vertical_edge(other, x, y);
        }
    }
    if let Some(target) = nodes.get_mut(node) {
        for row in neighbors {
            link_vertical_edge(target, x, row);
        }
    }
}

fn link_vertical_edge(node: &mut Value, x: i64, y: i64) {
    let Some(edges) = node["next"].as_array_mut() else { return };
    if let Some(edge) = edges.iter_mut().find(|edge| edge["x"] == x && edge["y"] == y) {
        edge["key"] = json!(true);
    } else {
        edges.push(json!({"x": x, "y": y, "key": true}));
        edges.sort_by_key(|edge| (edge["x"].as_i64(), edge["y"].as_i64()));
    }
}

pub(crate) fn reroll_node(
    state: &mut PlayerState,
    pkg: &Package,
    node: &str,
) -> RuleResult<bool> {
    let mut candidate = state.fork();
    let mut current = some_or!(candidate.get(&["rlv2", "current"]), return Ok(false));
    let player = &current["player"];
    if player["state"].as_str() != Some("WAIT_MOVE")
        || !player["pending"].as_array().is_some_and(Vec::is_empty)
    {
        return Ok(false);
    }
    let floor = player["cursor"]["zone"].i64_or_zero();
    let zone = floor.to_string();
    let (slot, kind) = some_or!(reroll_coin(pkg, &current), return Ok(false));
    let map = &current["map"]["zones"][&zone];
    if map["type"].as_str() == Some("SP") {
        return Ok(false);
    }
    let nodes = some_or!(map["nodes"].as_object(), return Ok(false));
    let target = some_or!(nodes.get(node).filter(|node| rerollable(node, kind)), return Ok(false));
    let from = &player["cursor"]["position"];
    let x = target["pos"]["x"].i64_or_zero();
    let y = target["pos"]["y"].i64_or_zero();
    let entry = nodes
        .values()
        .filter_map(|node| node["pos"]["x"].as_i64())
        .min()
        .unwrap_or(0);
    if crate::exploration::check_reachable(
        nodes, from, x, y, entry, crate::exploration::copper_vertical(pkg, &current),
    ).is_err() {
        return Ok(false);
    }
    let mut rng = SeededRng::new(random::draw(
        &mut candidate, &current, "copper-refresh", &format!("{zone}|{node}|{slot}"),
    )?);
    let detail = pkg.rogue_detail(THEME).or_internal("界园主题缺失")?;
    let (kind, stage) = if kind == 0 {
        use crate::event_kind::*;
        let groups = map["id"].as_str()
            .and_then(|zone_id| detail.dict_record("RollNodeData", zone_id))
            .and_then(|row| row.list("Groups"));
        let mut kinds: Vec<_> = dtnext_data::record::rows(groups)
            .filter_map(|entry| entry.table("Value")?.i64("NodeType"))
            .collect();
        if kinds.is_empty() {
            kinds.extend([BATTLE_NORMAL, BATTLE_ELITE, INCIDENT, REST, SACRIFICE, EXPEDITION]);
        }
        let mut choices = Vec::new();
        for kind in kinds {
            if target["type"].as_i64() == Some(kind) { continue }
            let stage = match kind {
                BATTLE_NORMAL | BATTLE_ELITE => {
                    let difficulty = if kind == BATTLE_NORMAL { "n" } else { "e" };
                    let pool = crate::map::rogue_5_battle_pool(&detail, floor, difficulty);
                    if pool.is_empty() { continue }
                    Some(pool[rng_below(&mut rng, pool.len())].clone())
                }
                INCIDENT | REST | SACRIFICE | EXPEDITION => None,
                _ => continue,
            };
            choices.push((kind, stage));
        }
        if choices.is_empty() { return Ok(false) }
        choices.swap_remove(rng_below(&mut rng, choices.len()))
    } else {
        (kind, None)
    };
    let stage = if kind == EV_BATTLE_SHOP {
        crate::map::shop_stage(&crate::catalog::loaded(pkg)?.columns, &detail, THEME, floor)
    } else {
        stage
    };
    let target = &mut current["map"]["zones"][&zone]["nodes"][node];
    target["type"] = json!(kind);
    if let Some(stage) = stage {
        target["stage"] = json!(stage);
    } else if target.as_object_mut().and_then(|obj| obj.remove("stage")).is_some() {
        candidate.remove_value_with_delta(&["rlv2", "current", "map", "zones", &zone, "nodes", node, "stage"])?;
    }
    if matches!(kind, EV_BATTLE_SHOP | EV_PORTAL) {
        let options = rogue_5_mechanics::floor_options(&mut candidate, pkg);
        if (kind == EV_BATTLE_SHOP && options.merchant_paths)
            || (kind == EV_PORTAL && x > 0 && options.winding_paths)
        {
            link_vertical_neighbors(&mut current["map"]["zones"][&zone]["nodes"], node, x, y);
        }
    }
    let coin = &mut current["module"]["copper"]["bag"][slot];
    coin["countDown"] = json!(coin["countDown"].as_i64().unwrap_or(1).saturating_sub(1));
    project_node_refresh(pkg, &mut current);
    candidate.save_part("map", current["map"].take())?;
    candidate.save_part("module", current["module"].take())?;
    *state = candidate;
    Ok(true)
}

pub(super) fn advance_layer(item: &mut Value, buff: &RelicBuff) {
    let old = item["layer"].i64_or_zero();
    let delta = buff.num("delta").unwrap_or(1.) as i64;
    let min = buff.num("min").unwrap_or_default() as i64;
    let max = buff.num("max").unwrap_or_default() as i64;
    item["layer"] = json!(old.saturating_add(delta).max(min).min(max));
}

pub(crate) fn finish_node(
    state: &mut PlayerState, pkg: &Package, current: &mut Value, player: &mut Value, battle: bool,
) {
    super::super::battle::finish_band_node(state, pkg, current, player, battle);
    let Some(module) = document(pkg, "Copper") else { return };
    let coins = records(&module, "CopperData");
    let zone = player["cursor"]["zone"].i64_or_zero().to_string();
    let key = if current["map"]["zones"][zone]["type"] == "SP" { "node_sky" } else { "node" };
    let Some(bag) = current["module"]["copper"]["bag"].as_object_mut() else { return };
    for item in bag.values_mut() {
        let Some(coin) = item["id"].as_str().and_then(|id| coins.get(id)) else { continue };
        for buff in coin_buffs(pkg, coin) {
            if buff.text(key).as_deref() != Some(if battle { "BAT" } else { "NOBAT" }) {
                continue;
            }
            match buff.key.as_str() {
                "copper_unlock_layer" if buff.text("trig_layer").as_deref() == Some("NODE_FINISH") => {
                    advance_layer(item, &buff);
                }
                "node_finish_cost" if drawn(item) && buff.text("id").as_deref() == Some("rogue_5_hpmax") => {
                    let hp = &mut player["property"]["hp"]["max"];
                    *hp = json!((hp.as_i64().unwrap_or(1) - buff.num("count").unwrap_or(1.) as i64).max(1));
                    clamp_hp_current(player);
                }
                _ => {}
            }
        }
    }
}
