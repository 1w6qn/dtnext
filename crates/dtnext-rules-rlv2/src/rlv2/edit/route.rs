use super::*;
fn stage_pool(d: Record<'_>, t: &str, floor: i64) -> Value {
    let prefix = t.replace("rogue_", "ro");
    let mut stages = json!({});
    for (kind, code) in [("1", "n"), ("2", "e")] {
        let stem = format!("{prefix}_{code}_{floor}_");
        for (id, stage) in key_values(d.list("Stages")) {
            if id
                .strip_prefix(&stem)
                .is_some_and(|tail| tail.parse::<u32>().is_ok())
            {
                stages[kind][id] = json!(stage.str("Name").unwrap_or(id));
            }
        }
    }
    stages
}
pub(super) fn catalog(s: &mut PlayerState, d: Record<'_>, t: &str, now: i64) -> Value {
    let grades: Vec<_> = d
        .records("Difficulties")
        .filter(|r| r.i64("ModeDifficulty") == Some(2) && outer::enroll(d, *r, now))
        .map(|r| r.i64_or_zero("Grade"))
        .collect();
    let zone = s.get_i64(&["rlv2", "current", "player", "cursor", "zone"]);
    let stages = map::floor(s)
        .map(|n| stage_pool(d, t, n))
        .unwrap_or_default();
    json!({"zone":zone,"grades":grades,"stages":stages})
}
fn grade(s: &mut PlayerState, p: &Package, now: i64, a: &Value) -> RuleResult {
    let g = a.field_i64("grade").or_bad_request("缺少目标难度")?;
    let game = s
        .get(&["rlv2", "current", "game"])
        .or_internal("本局缺少模式")?;
    RuleError::reject_if(
        game["mode"] != "NORMAL" || game.field_str("activity").is_some_and(|v| !v.is_empty()),
        "仅常规探索可以调整难度",
    )?;
    let t = game["theme"].str_or_empty();
    let d = outer::detail(p, t)?;
    let row = outer::difficulty(d, "NORMAL", g)?;
    RuleError::reject_if(!outer::enroll(d, row, now), "该难度尚未开放")?;
    s.set_i64(&["rlv2", "current", "game", "modeGrade"], g)?;
    s.set_i64(
        &["rlv2", "current", "game", "equivalentGrade"],
        row.i64_or_zero("EquivalentGrade"),
    )?;
    if t == "rogue_3" {
        topic::grant(s, p, now, "CHAOS", "", 0, &mut vec![])?;
    }
    map::project(s, p, true)
}

fn edge(nodes: &mut Value, id: &str, to: &str, op: &str) -> RuleResult {
    let from = nodes[id]["pos"].clone();
    let dest = nodes[to]["pos"].clone();
    RuleError::reject_if(
        !dest.is_object() || nodes[to].get("fts").is_some() || id == to,
        "无法连接该节点",
    )?;
    let dx = dest["x"].i64_or_zero() - from["x"].i64_or_zero();
    RuleError::reject_if(dx != 1 && !(dx == 0 && op == "unlock"), "目标应位于下一列")?;
    let links = nodes[id]["next"]
        .as_array_mut()
        .or_internal("节点缺少连接表")?;
    let same = |v: &Value| v["x"] == dest["x"] && v["y"] == dest["y"];
    let existing = links.iter().position(same);
    match (op, existing) {
        ("connect", None) => links.push(dest),
        ("unlock", Some(i)) if links[i]["key"] == true => {
            links[i]
                .as_object_mut()
                .or_internal("连线无效")?
                .remove("key");
        }
        ("disconnect", Some(i)) => {
            links.remove(i);
            RuleError::reject_if(
                !links
                    .iter()
                    .any(|e| e["key"] != true && e["x"] == dest["x"]),
                "起点必须保留可用的前进路线",
            )?;
            let incoming = nodes.object_values().any(|n| {
                n["pos"]["x"] == from["x"]
                    && n["next"].array_items().any(|e| e["key"] != true && same(e))
            });
            RuleError::reject_if(!incoming, "目标节点必须保留免费入口")?;
        }
        _ => return Err(RuleError::bad_request("连线状态与操作不符")),
    }
    Ok(())
}

pub(super) fn apply(s: &mut PlayerState, p: &Package, now: i64, a: &Value, op: &str) -> RuleResult {
    let player = s
        .get(&["rlv2", "current", "player"])
        .or_internal("缺少探索状态")?;
    RuleError::reject_if(
        player["state"] != "WAIT_MOVE" || player["pending"].array_items().len() > 0,
        "移动阶段才能编辑路线",
    )?;
    if op == "grade" {
        return grade(s, p, now, a);
    }
    let t = runtime::theme(s)?;
    let grid = t == "rogue_6";
    let cursor = &player["cursor"];
    RuleError::reject_if(a["zone"] != cursor["zone"], "地图区域已变化")?;
    let z = cursor["zone"].to_string();
    let path = ["rlv2", "current", "map", "zones", &z, "nodes"];
    let mut nodes = s.get(&path).or_internal("当前区域缺少节点")?;
    let id = a.field_str("node").or_bad_request("缺少节点编号")?;
    let node = nodes.get(id).or_bad_request("节点不存在")?;
    let here = node["pos"] == cursor["position"];
    RuleError::reject_if(
        node["zone_end"] == true
            || !here && node.get("fts").is_some()
            || !grid && node["pos"].field_i64("x") < cursor["position"].field_i64("x"),
        "不能修改已经通过的节点或出口",
    )?;
    if op == "node" {
        let n = a.field_i64("type").or_bad_request("缺少节点类型")?;
        let supported = |kind| matches!(kind, 1 | 2) || kind == 32 && !grid;
        RuleError::reject_if(
            here || !supported(n)
                || !supported(node["type"].i64_or_zero())
                || node["visibility"].i64_or_zero() != 0,
            "该节点不能替换",
        )?;
        if grid {
            let cell = s
                .get(&[
                    "rlv2", "current", "module", "gridZone", "zones", &z, "nodes", id,
                ])
                .or_internal("缺少格子状态")?;
            RuleError::reject_if(
                (cell["state"] != "NOT_REACHED" && cell["state"] != 0)
                    || cell["content"].object_entries().next().is_some(),
                "该格子已有特殊内容",
            )?;
        }
        let mut truth = json!({"type":n});
        nodes[id]["type"] = json!(n);
        if n == 32 {
            nodes[id]
                .as_object_mut()
                .or_internal("节点无效")?
                .remove("stage");
        } else {
            let stage = a.field_str("stage").or_bad_request("请选择关卡")?;
            let pool = stage_pool(outer::detail(p, &t)?, &t, map::floor(s)?);
            RuleError::reject_if(
                pool[n.to_string()].get(stage).is_none(),
                "所选关卡不属于本层",
            )?;
            truth["stage"] = json!(stage);
            nodes[id]["stage"] = json!(stage);
        }
        ext_set(s, &["rlv2", "run", "nodes", &z, id], truth)?;
    } else {
        RuleError::reject_if(grid, "格子区域不支持编辑连线")?;
        edge(&mut nodes, id, a["to"].str_or_empty(), op)?;
    }
    s.set_value(&path, nodes)?;
    map::project(s, p, true)
}
