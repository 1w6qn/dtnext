use super::{event, lifecycle, random, resource, runtime, scene, shop};
use crate::Context;
use dtnext_rules_core::{ext, prelude::*, tables::RLV2_TABLE};

mod grid;
mod layout;
mod route;
pub use grid::{grid_empty_step, grid_move_to, grid_read_step_zero};
pub(super) use grid::{reveal_grid, walk};

const CURSOR: &[&str] = &["rlv2", "current", "player", "cursor"];
const VISIT: &[&str] = &["rlv2", "run", "visit"];
const RETURN: &[&str] = &["rlv2", "run", "return"];
const FLOOR: &[&str] = &["rlv2", "run", "floor"];

fn details<'a>(p: &'a Package, theme: &str) -> RuleResult<Record<'a>> {
    p.record(RLV2_TABLE, "Details", theme)
        .or_internal("缺少区域数据")
}

pub(super) fn floor(s: &mut PlayerState) -> RuleResult<i64> {
    ext::ext_get_i64(s, FLOOR).or_internal("缺少当前探索层数")
}

fn position_key(pos: &Value) -> RuleResult<String> {
    Ok((pos.field_i64("x").or_bad_request("缺少节点列")? * 100
        + pos.field_i64("y").or_bad_request("缺少节点行")?)
    .to_string())
}

fn cursor(s: &mut PlayerState) -> RuleResult<(String, Value)> {
    let v = s.get(CURSOR).or_internal("缺少探索游标")?;
    Ok((
        v.field_i64("zone").or_internal("缺少游标区域")?.to_string(),
        v["position"].clone(),
    ))
}

fn zone(s: &mut PlayerState, z: &str) -> RuleResult<Value> {
    s.get(&["rlv2", "current", "map", "zones", z])
        .or_internal("当前区域未生成")
}

fn bump(s: &mut PlayerState, path: &[&str], delta: i64) -> RuleResult {
    let value = ext::ext_get_i64(s, path).unwrap_or(0) + delta;
    ext::ext_set_i64(s, path, value)?;
    Ok(())
}

fn append(s: &mut PlayerState, path: &[&str], entry: Value) -> RuleResult {
    let mut list = ext::ext_get(s, path).unwrap_or_else(|| json!([]));
    list.as_array_mut()
        .or_internal("区域记录格式错误")?
        .push(entry);
    ext::ext_set(s, path, list)?;
    Ok(())
}

pub(super) fn enter_first(s: &mut PlayerState, p: &Package, now: i64) -> RuleResult {
    enter(s, p, now, "zone_1", 1, false)
}

pub(super) fn enter_special(s: &mut PlayerState, p: &Package, now: i64, id: &str) -> RuleResult {
    let old_cursor = s.get(CURSOR).or_internal("没有可返回的游标")?;
    let visit = ext::ext_get(s, VISIT);
    let weather = s.get(&["rlv2", "current", "module", "weather"]);
    let steps = s.get(&["rlv2", "current", "module", "gridZone", "stepRemain"]);
    append(
        s,
        RETURN,
        json!({"cursor":old_cursor,"visit":visit,"weather":weather,"steps":steps}),
    )?;
    let n = floor(s)?;
    enter(s, p, now, id, n, true)
}

fn enter(
    s: &mut PlayerState,
    p: &Package,
    now: i64,
    id: &str,
    n: i64,
    special: bool,
) -> RuleResult {
    let theme = runtime::theme(s)?;
    let seq = &["rlv2", "run", "lastZone"];
    let index = ext::ext_get_i64(s, seq).unwrap_or(
        if matches!(theme.as_str(), "rogue_4" | "rogue_5" | "rogue_6") {
            1000
        } else {
            0
        },
    ) + 1;
    ext::ext_set_i64(s, seq, index)?;
    let z = index.to_string();
    let (area, truth) = layout::create(s, p, &theme, id, index, n, special)?;
    ext::ext_set(s, &["rlv2", "run", "nodes", &z], truth)?;
    ext::ext_set_i64(s, FLOOR, n)?;
    ext::ext_remove(s, VISIT)?;
    s.set_value(&["rlv2", "current", "map", "zones", &z], &area)?;
    s.set_value(CURSOR, json!({"zone":index,"position":null}))?;
    append(
        s,
        &["rlv2", "run", "record", "zones"],
        json!({"zoneId":id,"index":index,"variation":area["variation"]}),
    )?;
    if theme == "rogue_6" {
        grid::enter(s, p, &z, &area, special)?;
    } else {
        if id.starts_with("zone_sky_") {
            let mut sky = json!({"id":id,"ap":7,"nodes":{},"mapExPad":{"left":0,"right":0}});
            for (key, node) in area["nodes"].object_entries() {
                let kind = match node["type"].i64_or_zero() {
                    1 => 2,
                    2 => 512,
                    4096 => 32,
                    512 => 16,
                    1024 => 64,
                    128 => 128,
                    _ => 8,
                };
                sky["nodes"][key] = json!({"state":if node["pos"]["x"]==0{"UNLOCK"}else{"LOCK"},"type":kind,"battleProgress":[]});
            }
            s.set_value(&["rlv2", "current", "module", "sky", "zones", &z], sky)?;
        }
        project(s, p, true)?;
    }
    if !special {
        if theme == "rogue_3" && n > 1 {
            resource::grant(s, p, now, "rogue_3_chaos", 3, "zone", &mut vec![])?;
        }
        lifecycle::on_zone_enter(s, p, now)?;
    }
    Ok(())
}

pub(super) fn project(s: &mut PlayerState, p: &Package, stages: bool) -> RuleResult {
    let (z, pos) = cursor(s)?;
    let theme = runtime::theme(s)?;
    if theme == "rogue_6" {
        return Ok(());
    }
    let mut area = zone(s, &z)?;
    let n = floor(s)?;
    let mut truth =
        ext::ext_get(s, &["rlv2", "run", "nodes", &z]).or_internal("缺少区域节点内容")?;
    let vision = s.get_i64_or_zero(&["rlv2", "current", "module", "vision", "value"]);
    let hidden = theme == "rogue_3" && area["type"] != "SP";
    let reach = if hidden && vision > 0 {
        p.record(RLV2_TABLE, "Modules", &theme)
            .and_then(|m| m.table("Vision"))
            .and_then(|v| {
                v.records("VisionDatas")
                    .find(|r| r.i64("Key") == Some(vision.min(6)))
            })
            .and_then(|r| r.table("Value"))
            .and_then(|v| v.i64("DividedDis"))
            .or_internal("缺少抗干扰指数视野范围")?
    } else {
        0
    };
    let next = if pos.is_null() {
        Value::Null
    } else {
        area["nodes"][position_key(&pos)?]["next"].clone()
    };
    let x = pos.field_i64("x").unwrap_or(-1);
    let boss = if n >= 5 && area["type"] != "SP" {
        Some(route::evaluate(s, details(p, &theme)?, &theme, n)?.boss)
    } else {
        None
    };
    for (key, node) in area["nodes"].as_object_mut().or_internal("地图缺少节点")? {
        if node.get("fts").is_some() {
            continue;
        }
        let column = node["pos"]["x"].i64_or_zero();
        let reachable = if pos.is_null() {
            column == 0
        } else {
            next.array_items()
                .any(|q| q["x"] == node["pos"]["x"] && q["y"] == node["pos"]["y"])
        };
        let kind = truth[key]["type"].i64_or_zero();
        if let Some(stage) = boss.as_ref().filter(|_| kind == 4) {
            truth[key]["stage"] = json!(stage);
        }
        let visible = !hidden
            || kind == 4
            || column < x + reach
            || node["attach"].array_items().next().is_some();
        if hidden {
            node["visibility"] = json!(if visible {
                0
            } else if matches!(kind, 1 | 2) {
                2
            } else {
                1
            });
        }
        node["type"] = if visible { json!(kind) } else { json!(256) };
        if hidden && kind == 2 && !truth[key]["stage"].str_or_empty().contains("_e_") {
            truth[key]["stage"] = json!(layout::choose_stage(
                s,
                details(p, &theme)?,
                &theme,
                n,
                kind,
                key,
                &[]
            )?);
        }
        if visible && (kind == 4 || stages && reachable) && truth[key]["stage"].is_string() {
            node["stage"] = truth[key]["stage"].clone();
        } else if !visible {
            node.as_object_mut()
                .or_internal("节点无效")?
                .remove("stage");
        }
    }
    ext::ext_set(s, &["rlv2", "run", "nodes", &z], truth)?;
    s.set_value(&["rlv2", "current", "map", "zones", &z], area)?;
    Ok(())
}

pub(super) fn arrive(s: &mut PlayerState, p: &Package, now: i64, to: &Value) -> RuleResult<Value> {
    RuleError::reject_if(
        event::first_id(s).is_some() || event::phase(s)? != event::Phase::Explore,
        "当前不能移动",
    )?;
    let (z, from) = cursor(s)?;
    let key = position_key(to)?;
    let area = zone(s, &z)?;
    let node = area["nodes"]
        .get(&key)
        .or_bad_request("该区域没有目标节点")?;
    if area["id"].str_or_empty().starts_with("zone_sky_") {
        let path = &["rlv2", "current", "module", "sky", "zones", &z, "ap"];
        let ap = s.get_i64(path).or_internal("特殊区行动点缺失")?;
        RuleError::reject_if(ap <= 0, "特殊区行动点不足")?;
        s.set_i64(path, ap - 1)?;
    }
    if !from.is_null() {
        let old = position_key(&from)?;
        let edge = area["nodes"][old]["next"]
            .array_items()
            .find(|edge| edge["x"] == to["x"] && edge["y"] == to["y"])
            .or_bad_request("目的地不在当前路线")?;
        if edge["key"] == true {
            let constants = resource::detail(s, p)?
                .table("GameConst")
                .or_internal("缺少解锁规则")?;
            resource::pay(
                s,
                p,
                constants
                    .nonempty_str("UnlockRouteItemId")
                    .or_internal("缺少路线消耗")?,
                constants
                    .i64("UnlockRouteItemCount")
                    .or_internal("缺少路线消耗数量")?,
            )?;
        }
    } else {
        RuleError::reject_if(to["x"] != 0, "请选择入口节点")?;
    }
    RuleError::reject_if(node.get("fts").is_some(), "该节点已访问")?;
    let mut node = node.clone();
    if node["type"] == 256 {
        let truth =
            ext::ext_get(s, &["rlv2", "run", "nodes", &z, &key]).or_internal("缺少待揭示的节点")?;
        node["type"] = truth["type"].clone();
        node["visibility"] = json!(0);
        if truth["stage"].is_string() {
            node["stage"] = truth["stage"].clone();
        }
        s.set_value(
            &["rlv2", "current", "map", "zones", &z, "nodes", &key],
            &node,
        )?;
    }
    visit(s, p, now, &z, &key, &node)?;
    project(s, p, false)?;
    Ok(node)
}

fn visit(
    s: &mut PlayerState,
    p: &Package,
    now: i64,
    z: &str,
    key: &str,
    node: &Value,
) -> RuleResult {
    let mut current = s.get(CURSOR).or_internal("缺少游标")?;
    current["position"] = node["pos"].clone();
    s.set_value(CURSOR, &current)?;
    let trace_path = &["rlv2", "current", "player", "trace"];
    let mut trace = s.get(trace_path).unwrap_or_else(|| json!([]));
    let log = trace.as_array_mut().or_internal("轨迹无效")?;
    log.push(current);
    let visit_id = log.len();
    s.set_value(trace_path, trace)?;
    s.set_i64(
        &["rlv2", "current", "map", "zones", z, "nodes", key, "fts"],
        now,
    )?;
    ext::ext_set(
        s,
        VISIT,
        json!({"zone":z,"node":key,"id":visit_id,"type":node["type"],"exit":node["zone_end"]==true}),
    )?;
    let kind = node["type"].i64_or_zero();
    let name = p
        .enum_name("enum__Torappu_RoguelikeEventType", kind)
        .map(str::to_owned)
        .unwrap_or_else(|| kind.to_string());
    runtime::count(s, "cntArrivedNode", 1)?;
    scene::mission::arrived(s, kind)?;
    bump(
        s,
        &["rlv2", "run", "record", "cntArrivedNodeType", &name],
        1,
    )?;
    bump(s, &["rlv2", "run", "facts", "nodes", &name], 1)?;
    if ext::ext_get(s, RETURN).is_some_and(|r| r.array_items().next().is_some()) {
        bump(s, &["rlv2", "run", "facts", "spZoneSteps"], 1)?;
    }
    super::settle::refresh_inner(s, p)
}

pub fn move_to(s: &mut PlayerState, p: &Context<'_>, now: i64, to: &Value) -> RuleResult {
    let node = arrive(s, p, now, to)?;
    interact(s, p, now, &node)
}

fn interact(s: &mut PlayerState, p: &Package, now: i64, node: &Value) -> RuleResult {
    match node["type"].i64_or_zero() {
        8 | 4096 | 2097152 | 33554432 => shop::open(s, p, now),
        1 | 2 | 4 | 134217728 => Err(RuleError::bad_request("作战节点需要提交编队")),
        1048576 => {
            let zone = format!("zone_sky_{}", random::below(s, "sky", "zone", 3)? + 1);
            enter_special(s, p, now, &zone)
        }
        8388608 | 16777216 | 268435456 | 67108864 => finish_visit(s, p, now).map(drop),
        kind => scene::open(s, p, now, kind),
    }
}

pub(super) fn final_ending(
    s: &mut PlayerState,
    p: &Package,
    stage: &str,
) -> RuleResult<Option<String>> {
    let n = floor(s)?;
    let (z, _) = cursor(s)?;
    if n < 5 || zone(s, &z)?["type"] == "SP" {
        return Ok(None);
    }
    let theme = runtime::theme(s)?;
    let dest = route::evaluate(s, details(p, &theme)?, &theme, n)?;
    let end = (n > 5 || dest.extension.is_none())
        && (stage == dest.boss || stage.starts_with(&format!("{}_", dest.boss)));
    Ok(end.then_some(dest.ending))
}

pub(super) fn finish_visit(s: &mut PlayerState, p: &Package, now: i64) -> RuleResult<Vec<Value>> {
    if event::first_id(s).is_some() {
        return Ok(vec![]);
    }
    let Some(visit) = ext::ext_get(s, VISIT) else {
        return Ok(vec![]);
    };
    let z = visit.field_str("zone").or_internal("访问没有对应区域")?;
    let area = zone(s, z)?;
    let id = area.field_str("id").or_internal("缺少区域标识")?;
    ext::ext_remove(s, VISIT)?;
    if runtime::theme(s)? == "rogue_6" {
        grid::complete(s, p, now, &visit)?;
    }
    if visit["exit"] != true {
        if id.starts_with("zone_sky_") {
            let key = visit["node"].str_or_empty();
            s.set_value(
                &[
                    "rlv2", "current", "module", "sky", "zones", z, "nodes", key, "state",
                ],
                json!("FINISH"),
            )?;
            for edge in area["nodes"][key]["next"].array_items() {
                let next = position_key(edge)?;
                s.set_value(
                    &[
                        "rlv2", "current", "module", "sky", "zones", z, "nodes", &next, "state",
                    ],
                    json!("UNLOCK"),
                )?;
            }
        }
        project(s, p, true)?;
    } else if area["type"] == "SP" {
        return_to_origin(s, p, now)?;
    } else {
        let n = floor(s)?;
        let theme = runtime::theme(s)?;
        passed(s, id)?;
        let next = if n < 5 {
            format!("zone_{}", n + 1)
        } else {
            route::evaluate(s, details(p, &theme)?, &theme, n)?
                .extension
                .or_internal("首领战未确定结局")?
                .to_owned()
        };
        enter(s, p, now, &next, n + 1, false)?;
    }
    Ok(vec![])
}

pub(super) fn passed(s: &mut PlayerState, id: &str) -> RuleResult {
    append(s, &["rlv2", "run", "passedZones"], json!(id))?;
    bump(s, &["rlv2", "run", "facts", "zones", id], 1)
}

fn return_to_origin(s: &mut PlayerState, p: &Package, now: i64) -> RuleResult {
    let (z, _) = cursor(s)?;
    let area = zone(s, &z)?;
    passed(s, area.field_str("id").or_internal("特殊区没有定义")?)?;
    let mut stack = ext::ext_get(s, RETURN).or_bad_request("未进入特殊区域")?;
    let origin = stack
        .as_array_mut()
        .and_then(Vec::pop)
        .or_bad_request("没有可返回的区域")?;
    ext::ext_set(s, RETURN, stack)?;
    s.set_value(CURSOR, &origin["cursor"])?;
    if !origin["weather"].is_null() {
        s.set_value(
            &["rlv2", "current", "module", "weather"],
            &origin["weather"],
        )?;
    }
    if !origin["steps"].is_null() {
        s.set_value(
            &["rlv2", "current", "module", "gridZone", "stepRemain"],
            &origin["steps"],
        )?;
    }
    ext::ext_remove(s, VISIT)?;
    if !origin["visit"].is_null() {
        ext::ext_set(s, VISIT, origin["visit"].clone())?;
        finish_visit(s, p, now)?;
    }
    Ok(())
}

pub fn leave_special_zone(s: &mut PlayerState, p: &Context<'_>, now: i64) -> RuleResult {
    RuleError::reject_if(event::first_id(s).is_some(), "请先完成当前节点")?;
    return_to_origin(s, p, now)
}

pub fn confirm_zone_reward(s: &mut PlayerState, item_type: &str) -> RuleResult<bool> {
    Ok(s.remove_value_with_delta(&["rlv2", "current", "player", "zoneReward", item_type])?)
}

pub fn read_ending_change(s: &mut PlayerState) -> RuleResult<bool> {
    let path = &["rlv2", "current", "player", "chgEnding"];
    if s.get(path) != Some(json!(true)) {
        return Ok(false);
    }
    Ok(s.set_value(path, json!(false))?)
}

pub fn reroll_node(s: &mut PlayerState, p: &Package, _now: i64, key: &str) -> RuleResult<bool> {
    let (z, _) = cursor(s)?;
    let theme = runtime::theme(s)?;
    let detail = details(p, &theme)?;
    let area = zone(s, &z)?;
    let node = &area["nodes"][key];
    let mut refresh = node["refresh"].clone();
    RuleError::reject_if(
        refresh.is_null() || node.get("fts").is_some(),
        "当前节点不可刷新",
    )?;
    let cost = refresh
        .field_i64("cost")
        .or_internal("未发布节点刷新价格")?;
    let id = detail
        .table("GameConst")
        .and_then(|c| c.nonempty_str("RefreshNodeItemId"))
        .or_internal("缺少节点刷新消耗")?;
    resource::pay(s, p, id, cost)?;
    let mut candidates = layout::pool(detail, area["id"].str_or_empty(), &theme);
    candidates.retain(|&k| node["type"] != k);
    let kind = candidates[random::below(s, "reroll", key, candidates.len())?];
    let mut replacement = json!({"type":kind});
    if matches!(kind, 1 | 2) {
        let n = floor(s)?;
        replacement["stage"] = json!(layout::choose_stage(s, detail, &theme, n, kind, key, &[])?);
    }
    refresh["count"] = json!(refresh["count"].i64_or_zero() + 1);
    refresh["cost"] = json!(cost + 1);
    s.set_value(
        &[
            "rlv2", "current", "map", "zones", &z, "nodes", key, "refresh",
        ],
        refresh,
    )?;
    s.remove_value_with_delta(&["rlv2", "current", "map", "zones", &z, "nodes", key, "stage"])?;
    ext::ext_set(s, &["rlv2", "run", "nodes", &z, key], replacement)?;
    project(s, p, true)?;
    Ok(true)
}
