use crate::portal::grid::*;

const CHOICE_ENUM: &str = "enum__Torappu_RoguelikeGameChoiceType";

struct Reveal {
    zone: String,
    target: String,
    travel: bool,
}

pub(crate) fn grid_quest_choice_available(
    pkg: &Package, current: &Value, player: &Value, id: &str,
) -> Option<bool> {
    plan(pkg, current, player, id).map(|result| result.is_ok())
}

pub(crate) fn grid_quest_choice(
    state: &mut PlayerState, pkg: &crate::Context<'_>, current: &mut Value, player: &Value,
    id: &str, now: i64,
) -> RuleResult<(Vec<Value>, bool)> {
    let action = plan(pkg, current, player, id).transpose()?
        .or_bad_request("原包没有该剧情的前往或标记规则")?;
    if action.travel {
        state.save_part("player", player)?;
        state.save_present(current, &["map", "inventory", "module"])?;
        return Ok((route::quest_move(state, pkg, now, &action.target)?, true));
    }
    let node = &mut current["map"]["zones"][&action.zone]["nodes"][&action.target];
    node["visibility"] = json!(0);
    Ok((vec![push::node_change([action.target])], false))
}

fn plan(pkg: &Package, current: &Value, player: &Value, id: &str) -> Option<RuleResult<Reveal>> {
    if current["game"]["theme"] != "rogue_6" || !matches!(id,
        "choice_ro6_task1_3" | "choice_ro6_task1_4" | "choice_ro6_task2_3" | "choice_ro6_task2_4")
    {
        return None;
    }
    let detail = pkg.rogue_detail("rogue_6")?;
    let item = detail.dict_record("Choices", id)?;
    let travel = match item.enum_name("Type", CHOICE_ENUM)? {
        "MOVE" => true,
        "VISION" => false,
        _ => return None,
    };
    Some(item.require_str("Description").and_then(|text| {
        if travel && scrap::overloaded(current) {
            return Err(RuleError::bad_request("零件箱超载，无法移动"));
        }
        reveal(&detail, current, player, text, travel).or_bad_request("当前区域没有可前往或标记的目标")
    }))
}

fn reveal(detail: &Record<'_>, current: &Value, player: &Value, text: &str, travel: bool) -> Option<Reveal> {
    let (kind, name) = match (travel, text) {
        (true, "立即前往最近的“居民”据点") | (false, "仅标记地图上最近的“居民”据点，暂不前往") => (RESIDENT, "“居民”据点"),
        (true, "前往应急助力") | (false, "标记应急助力位置") => (EMERGENCY_AID, "应急助力"),
        _ => return None,
    };
    let node_type = detail.list("NodeTypeData")?.find_by_i64("Key", kind)?.table("Value")?;
    if node_type.nonempty_str("Name") != Some(name) {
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
    let (_, _, target) = distances.into_iter().filter_map(|(id, steps)| {
        let node = &nodes[&id];
        let cell = &grid[&id];
        if steps == 0 || node_kind(node, cell) != Some(kind)
            || cell["state"] == GRID_FINISHED || node.get("fts").is_some()
        {
            return None;
        }
        let pos = &node["pos"];
        let (u, v) = pos["x"].as_i64().zip(pos["y"].as_i64())?;
        Some((steps, x.abs_diff(u).saturating_add(y.abs_diff(v)), id))
    }).min()?;
    Some(Reveal { zone, target, travel })
}
