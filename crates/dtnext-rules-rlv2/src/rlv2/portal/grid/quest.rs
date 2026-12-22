use super::*;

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
