use super::*;
use crate::rlv2::{
    common::{self, RunState},
    event_kind::{BATTLE_ELITE, BATTLE_NORMAL, INCIDENT, UNKNOWN},
    exploration,
    map::{self, MapTopology, NodeCoord, ZoneGraph},
    opening, rogue_3_chaos,
};

fn layer(theme: &str, zone: i64, id: &str) -> Option<i64> {
    let number = id.strip_prefix("zone_")?.split('_').next()?.parse::<i64>().ok()?;
    Some(if theme == "rogue_5" { zone } else { number })
}

fn stages(detail: &Record<'_>, theme: &str, floor: i64, kind: i64) -> Vec<String> {
    let tier = if kind == BATTLE_ELITE { "e" } else { "n" };
    if theme == "rogue_5" {
        return map::rogue_5_battle_pool(detail, floor, tier);
    }
    let n = theme.trim_start_matches("rogue_");
    let mut pool = map::stage_pool(detail, &format!("ro{n}_{tier}_{floor}_"));
    if theme == "rogue_6" {
        pool.retain(|id| !id.ends_with("_dlc1"));
    }
    pool
}

pub(super) fn catalog(current: &Value, pkg: &Package, theme: &str, now: i64, readonly: bool) -> Value {
    let Some(detail) = pkg.rogue_detail(theme) else { return Value::Null };
    let mut result = json!({"zoneNames":{}, "nodeNames":{}, "stageNames":{}});
    for row in detail.records("NodeTypeData") {
        let name = row.table("Value").and_then(|v| v.nonempty_str("Name"));
        if let (Some(kind), Some(name)) = (row.i64("Key"), name) {
            result["nodeNames"][kind.to_string()] = json!(name);
        }
    }
    let zones = &current["map"]["zones"];
    for area in zones.object_values() {
        let id = area["id"].str_or_empty();
        if let Some(name) = detail.dict_record("Zones", id).and_then(|row| row.nonempty_str("Name")) {
            result["zoneNames"][id] = json!(name);
        }
        for node in area["nodes"].object_values() {
            if node["visibility"].i64_or_zero() != 0 || node["type"] == UNKNOWN {
                continue;
            }
            let Some(stage) = node.field_str("stage") else { continue };
            if let Some(name) = detail.dict_record("Stages", stage).and_then(|row| row.nonempty_str("Name")) {
                result["stageNames"][stage] = json!(name);
            }
        }
    }
    if readonly {
        return result;
    }
    let mut grades: Vec<_> = common::mode_grades(&detail, "NORMAL")
        .filter(|(_, row)| common::enrollment_open(&detail, row.str("EnrollId"), now))
        .map(|(grade, _)| grade)
        .collect();
    grades.sort_unstable();
    grades.dedup();
    result["grades"] = json!(grades);
    result["stages"] = json!({});
    let Some(zone) = current["player"]["cursor"].field_i64("zone") else { return result };
    let Some(id) = zones[zone.to_string()].field_str("id") else { return result };
    let Some(floor) = layer(theme, zone, id) else { return result };
    result["zone"] = json!(zone);
    for kind in [BATTLE_NORMAL, BATTLE_ELITE] {
        for stage in stages(&detail, theme, floor, kind) {
            let name = detail.dict_record("Stages", &stage).and_then(|row| row.nonempty_str("Name"));
            result["stages"][kind.to_string()][&stage] = json!(name);
        }
    }
    result
}

pub(super) fn apply(state: &mut PlayerState, pkg: &Package, now: i64, action: &Value) -> RuleResult {
    let mut current = common::require_current(state)?;
    let player = &current["player"];
    RuleError::reject_if(
        player["state"] != "WAIT_MOVE" || !common::pending_slice(player).is_empty(),
        "请先完成当前事件，回到地图后再编辑",
    )?;
    let theme = current["game"]["theme"].as_str().or_bad_request("缺少探索主题")?;
    let detail = common::theme_detail(pkg, theme)?;
    if action["op"] == "grade" {
        RuleError::reject_if(current["game"]["mode"] != "NORMAL", "仅常规探索可调整难度")?;
        let grade = action["grade"].as_i64().or_bad_request("难度应为整数")?;
        RuleError::reject_if(!common::difficulty_open(&detail, "NORMAL", grade, now), "当前内容包没有开放此常规难度")?;
        let chaos = theme == "rogue_3";
        current["game"]["modeGrade"] = json!(grade);
        current["game"]["equivalentGrade"] = json!(opening::equivalent_grade(&detail, "NORMAL", grade)?);
        if chaos {
            rogue_3_chaos::initial_threshold(pkg, "NORMAL", grade, None)
                .or_bad_request("缺少目标难度的坍缩等级配置")?;
            rogue_3_chaos::change(state, &mut current, pkg, 0)?;
            state.save_part("module", &current["module"])?;
        }
        return state.save_part("game", &current["game"]);
    }

    let cursor = &player["cursor"];
    let zone = cursor["zone"].as_i64().or_bad_request("当前没有地图")?;
    RuleError::reject_if(action["zone"] != zone, "当前区域已变化")?;
    let key = zone.to_string();
    let floor = &current["map"]["zones"][&key];
    let zone_id = floor["id"].as_str().or_bad_request("缺少当前区域")?;
    let number = layer(theme, zone, zone_id).or_bad_request("特殊区域不支持改图")?;
    let grid = map::topology(theme).or_bad_request("缺少地图规则")? == MapTopology::WalkableGrid;
    let id = action["node"].as_str().or_bad_request("请选择节点")?;
    let nodes = floor["nodes"].as_object().or_bad_request("当前区域没有节点")?;
    let node = nodes.get(id).or_bad_request("节点不存在")?;
    let pos = NodeCoord::parse(&node["pos"]).or_bad_request("缺少节点坐标")?;
    let here = node["pos"] == cursor["position"];
    RuleError::reject_if(
        node["zone_end"] == true
            || (!here && node.get("fts").is_some())
            || (!grid && cursor["position"]["x"].as_i64().is_some_and(|x| pos.x < x)),
        "无法编辑层尾或已经过的节点",
    )?;

    if action["op"] == "node" {
        let old = node["type"].as_i64().or_bad_request("缺少节点类型")?;
        let kind = action["type"].as_i64().or_bad_request("请选择节点类型")?;
        let ordinary = |ty| matches!(ty, BATTLE_NORMAL | BATTLE_ELITE) || (!grid && ty == INCIDENT);
        RuleError::reject_if(
            here || node["visibility"].i64_or_zero() != 0 || !ordinary(old) || !ordinary(kind),
            "仅可替换未访问且可见的普通作战、紧急作战或不期而遇",
        )?;
        if grid {
            let cell = &current["module"]["gridZone"]["zones"][zone_id]["nodes"][id];
            RuleError::reject_if(
                cell["state"] != 0
                    || !cell["content"].as_object().is_some_and(Map::is_empty)
                    || node["stage"].as_str().is_some_and(|s| s.ends_with("_dlc1")),
                "黑流树海仅可修改主图未触发的普通或紧急作战",
            )?;
        }
        let stage = if kind == INCIDENT {
            None
        } else {
            let requested = action["stage"].as_str().or_bad_request("请选择关卡")?;
            RuleError::reject_if(
                !stages(&detail, theme, number, kind).iter().any(|id| id == requested),
                "本层对应作战池中没有此关卡",
            )?;
            Some(requested)
        };
        if let Some(mut shadow) = exploration::truth_zone(state, &key) {
            let real = shadow["nodes"].get_mut(id).or_bad_request("缺少迷雾节点原始数据")?;
            RuleError::reject_if(real["type"] != old, "迷雾节点与公开类型不一致")?;
            let _ = replace(real, kind, stage);
            crate::ext::ext_set(state, &["rlv2", "truth", &key], shadow)?;
        }
        let target = &mut current["map"]["zones"][&key]["nodes"][id];
        for field in replace(target, kind, stage) {
            state.remove_value_with_delta(&["rlv2", "current", "map", "zones", &key, "nodes", id, field])?;
        }
    } else {
        RuleError::reject_if(grid, "黑流树海使用固定网格，不能更改连线")?;
        let next = edit_edges(nodes, id, pos, action)?;
        current["map"]["zones"][&key]["nodes"][id]["next"] = Value::Array(next);
        exploration::refresh_cursor_fog(state, pkg, &mut current)?;
    }
    state.save_part("map", &current["map"])
}

fn replace(node: &mut Value, kind: i64, stage: Option<&str>) -> Vec<&'static str> {
    node["type"] = json!(kind);
    let mut removed = Vec::new();
    if let Some(row) = node.as_object_mut() {
        for key in ["style", "realContent", "scenes", "shop", "stage"] {
            if (key != "stage" || stage.is_none()) && row.remove(key).is_some() {
                removed.push(key);
            }
        }
    }
    if let Some(stage) = stage {
        node["stage"] = json!(stage);
    }
    removed
}

fn edit_edges(nodes: &Map<String, Value>, id: &str, pos: NodeCoord, action: &Value) -> RuleResult<Vec<Value>> {
    let dest = action["to"].as_str().and_then(|key| nodes.get(key)).or_bad_request("目标节点不存在")?;
    let to = NodeCoord::parse(&dest["pos"]).or_bad_request("缺少目标坐标")?;
    let vertical_unlock = action["op"] == "unlock" && to.x == pos.x && pos.y.abs_diff(to.y) == 1;
    RuleError::reject_if(
        (!vertical_unlock && to.x != pos.x + 1) || dest.get("fts").is_some(),
        "仅可编辑通向下一列的路线或解锁相邻纵向通路",
    )?;
    let mut next = nodes[id]["next"].as_array().cloned().or_bad_request("缺少节点连线")?;
    let index = next.iter().position(|edge| NodeCoord::parse(edge) == Some(to));
    match (action["op"].as_str(), index) {
        (Some("connect"), None) => {
            next.push(to.edge(false));
            next.sort_by_key(|edge| (edge["x"].as_i64(), edge["y"].as_i64()));
        }
        (Some("unlock"), Some(i)) if next[i]["key"] == true => next[i] = to.edge(false),
        (Some("disconnect"), Some(i)) => {
            next.remove(i);
            let forward = next.iter().any(|edge| edge["x"] == to.x && edge["key"] != true);
            let incoming = nodes.iter().any(|(key, node)| {
                key != id
                    && node["pos"]["x"] == pos.x
                    && ZoneGraph::edge_to(node, to).is_some_and(|edge| edge["key"] != true)
            });
            RuleError::reject_if(!forward || !incoming, "须保留起点的免费前进路线和目标的免费入口")?;
        }
        _ => return Err(RuleError::bad_request("路线操作无效或连线状态已变化")),
    }
    Ok(next)
}
