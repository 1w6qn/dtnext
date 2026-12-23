use super::*;
use dtnext_data::record::key_values;
use std::collections::BTreeSet;

const STEP: &[&str] = &["rlv2", "current", "module", "gridZone", "stepRemain"];
const ZERO: &[&str] = &[
    "rlv2",
    "current",
    "module",
    "gridZone",
    "needConfirmStepZero",
];
const VEHICLE: &[&str] = &["rlv2", "current", "module", "scrap", "activeVehicle"];
const WEATHER: &[&str] = &["rlv2", "current", "module", "weather"];

fn modules(p: &Package) -> RuleResult<Record<'_>> {
    p.record(RLV2_TABLE, "Modules", "rogue_6")
        .or_internal("缺少黑流模块")
}

pub(super) fn enter(
    s: &mut PlayerState,
    p: &Package,
    z: &str,
    area: &Value,
    special: bool,
) -> RuleResult {
    let mut nodes = json!({});
    for (key, node) in area["nodes"].object_entries() {
        let kind = node["type"].i64_or_zero();
        nodes[key] = json!({"state":if key=="2"{"FINISHED"}else{"NOT_REACHED"},"show":matches!(kind,4|8388608|16777216),"content":{}});
        if kind == 134217728 {
            nodes[key]["content"]["savage"] = json!({"stageId":"ro6_s_1"});
        }
    }
    s.set_value(
        &["rlv2", "current", "module", "gridZone", "zones", z],
        json!({"nodes":nodes}),
    )?;
    s.set_value(
        &["rlv2", "current", "player", "cursor", "position"],
        &area["nodes"]["2"]["pos"],
    )?;
    let carry = ext::ext_get_i64(s, &["rlv2", "run", "carrySteps"]).unwrap_or(0);
    ext::ext_remove(s, &["rlv2", "run", "carrySteps"])?;
    let steps = if special { 4 } else { 8 + carry };
    s.set_i64(STEP, steps)?;
    s.set_value(ZERO, json!(false))?;
    let mut weather = Value::Null;
    if !special && floor(s)? > 1 {
        let config = modules(p)?.table("Weather").or_internal("缺少实托邦定义")?;
        let mut select = |field: &str| -> RuleResult<String> {
            let options = key_values(config.list(field))
                .filter(|(_, v)| v.i64_or_zero("Level") <= 1)
                .map(|(id, _)| id)
                .collect::<Vec<_>>();
            let index = random::below(s, "weather", field, options.len())?;
            Ok(options[index].to_owned())
        };
        let main = select("MainWeatherData")?;
        let sub = select("SubWeatherData")?;
        let mut influence = json!({"202":1});
        for edge in area["nodes"]["202"]["next"].array_items() {
            influence[position_key(edge)?] = json!(1);
        }
        weather = json!({"currentMain":main,"currentSub":sub,"effectArea":influence,"weatherStep":0,"eye":"202"});
    }
    s.set_value(WEATHER, weather)?;
    reveal(s, z)
}

pub(crate) fn reveal_grid(current: &mut Value, cursor: &Value) {
    let Some(index) = cursor.field_i64("zone") else {
        return;
    };
    let z = index.to_string();
    let Ok(key) = position_key(&cursor["position"]) else {
        return;
    };
    let mut frontier = vec![key];
    let mut seen = BTreeSet::new();
    while let Some(key) = frontier.pop() {
        if !seen.insert(key.clone()) {
            continue;
        }
        let data = &mut current["module"]["gridZone"]["zones"][&z]["nodes"][&key];
        if !data.is_object() {
            continue;
        }
        data["show"] = json!(true);
        if data["state"] == "NOT_REACHED" {
            continue;
        }
        for edge in current["map"]["zones"][&z]["nodes"][&key]["next"].array_items() {
            if let Ok(k) = position_key(edge) {
                frontier.push(k);
            }
        }
    }
}

fn reveal(s: &mut PlayerState, z: &str) -> RuleResult {
    let path = &["rlv2", "current", "module", "gridZone", "zones", z];
    let mut current =
        json!({"module":{"gridZone":{"zones":{z:s.get(path)}}},"map":{"zones":{z:zone(s,z)?}}});
    let at = s.get(CURSOR).or_internal("没有格点位置")?;
    reveal_grid(&mut current, &at);
    let grid = &current["module"]["gridZone"]["zones"][z];
    let truth = ext::ext_get(s, &["rlv2", "run", "nodes", z]).or_internal("缺少格子内容")?;
    for (key, value) in grid["nodes"].object_entries() {
        if value["show"] == true
            && truth[key]["stage"].is_string()
            && value["state"] == "NOT_REACHED"
        {
            s.set_value(
                &["rlv2", "current", "map", "zones", z, "nodes", key, "stage"],
                &truth[key]["stage"],
            )?;
        }
    }
    s.set_value(path, grid)?;
    Ok(())
}

fn spend(s: &mut PlayerState, count: i64) -> RuleResult {
    let left = s.get_i64(STEP).or_bad_request("当前没有行动力记录")? - count;
    RuleError::reject_if(left < 0, "行动力不足")?;
    s.set_i64(STEP, left)?;
    s.set_value(ZERO, json!(left == 0))?;
    bump(s, &["rlv2", "run", "facts", "moveAp"], count)?;
    runtime::count(s, "cntStep", count)?;
    Ok(())
}

fn vehicle(s: &mut PlayerState, p: &Package) -> RuleResult<Option<i64>> {
    let active = s.get(VEHICLE).unwrap_or_default();
    if active["isWalk"] != false {
        return Ok(None);
    }
    let key = active.field_str("instId").or_internal("载具未绑定零件")?;
    let path = &["rlv2", "current", "module", "scrap", "inventory", key];
    let mut item = s.get(path).or_bad_request("当前载具已损毁")?;
    let id = item.field_str("id").or_internal("缺少加工品标识")?;
    let data = modules(p)?
        .table("Scrap")
        .and_then(|r| r.dict_record("MoveScrapData", id))
        .or_internal("缺少加工品规则")?;
    let times = item["useCnt"].i64_or_zero() + 1;
    if times >= data.i64("Count").or_internal("缺少加工品使用次数")?
        || resource::held(s).contains("rogue_6_relic_final_8")
    {
        s.remove_value_with_delta(path)?;
        s.set_value(VEHICLE, json!({"isWalk":true,"instId":null}))?;
    } else {
        item["useCnt"] = json!(times);
        s.set_value(path, item)?;
    }
    Ok(Some(data.i64_or_zero("Step")))
}

fn apply_weather(s: &mut PlayerState, p: &Package, key: &str) -> RuleResult {
    let Some(mut weather) = s.get(WEATHER).filter(Value::is_object) else {
        return Ok(());
    };
    weather["weatherStep"] = json!(weather["weatherStep"].i64_or_zero() + 1);
    if weather["effectArea"].get(key).is_some() {
        match weather["currentSub"].str_or_empty() {
            "rogue_6_subweather_1" => resource::lose(s, p, "rogue_6_gold", 2)?,
            "rogue_6_subweather_2" => resource::lose(s, p, "rogue_6_shield", 1)?,
            "rogue_6_subweather_3" => resource::lose(s, p, "rogue_6_hp", 1)?,
            "rogue_6_subweather_4" => {
                let inv = &["rlv2", "current", "module", "scrap", "inventory"];
                let mut items = s.get(inv).or_internal("缺少零件箱")?;
                for item in items
                    .as_object_mut()
                    .or_internal("零件箱无效")?
                    .values_mut()
                {
                    if item["id"].str_or_empty().starts_with("rogue_6_scrap_G_") {
                        item["value"] = json!(item["value"].i64_or_zero() + 2);
                    }
                }
                s.set_value(inv, items)?;
            }
            _ => {}
        }
    }
    s.set_value(WEATHER, weather)?;
    Ok(())
}

pub(crate) fn walk(s: &mut PlayerState, p: &Package, now: i64, route: &Value) -> RuleResult<Value> {
    RuleError::reject_if(event::first_id(s).is_some(), "当前有未完成的交互")?;
    let limit = s.get_i64_or_zero(&["rlv2", "current", "module", "scrap", "limit"]);
    let carried = s
        .object_keys(&["rlv2", "current", "module", "scrap", "inventory"])
        .unwrap_or_default()
        .len();
    RuleError::reject_if(carried as i64 > limit, "零件超出携带上限")?;
    let (z, _) = cursor(s)?;
    let area = zone(s, &z)?;
    let mut keys = route
        .array_items()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>();
    let target = *keys.last().or_bad_request("格子路径为空")?;
    let mut node = area["nodes"]
        .get(target)
        .or_bad_request("格子不存在")?
        .clone();
    let price = vehicle(s, p)?;
    if price.is_some() {
        keys = vec![target];
    }
    for key in keys {
        spend(s, price.unwrap_or(1))?;
        apply_weather(s, p, key)?;
        if key != target {
            s.set_value(
                &["rlv2", "current", "player", "cursor", "position"],
                &area["nodes"][key]["pos"],
            )?;
        }
    }
    if let Some(stage) = ext::ext_get_str(s, &["rlv2", "run", "nodes", &z, target, "stage"])
        .filter(|_| node["type"] != 268435456)
    {
        node["stage"] = json!(stage);
        s.set_value(
            &[
                "rlv2", "current", "map", "zones", &z, "nodes", target, "stage",
            ],
            &node["stage"],
        )?;
    }
    visit(s, p, now, &z, target, &node)?;
    let state = if matches!(node["type"].i64_or_zero(), 4096 | 2097152 | 33554432) {
        "RECURSIVE"
    } else {
        "FINISHED"
    };
    s.set_value(
        &[
            "rlv2", "current", "module", "gridZone", "zones", &z, "nodes", target, "state",
        ],
        json!(state),
    )?;
    reveal(s, &z)?;
    Ok(node)
}

pub(super) fn complete(s: &mut PlayerState, p: &Package, now: i64, visit: &Value) -> RuleResult {
    let z = visit["zone"].str_or_empty();
    let key = visit["node"].str_or_empty();
    let kind = visit["type"].i64_or_zero();
    if visit["exit"] == true {
        let steps = s.get_i64_or_zero(STEP);
        if kind == 16777216 {
            ext::ext_set_i64(s, &["rlv2", "run", "carrySteps"], steps)?;
        }
        if matches!(kind, 4 | 8388608) {
            let hope = resource::detail(s, p)?
                .table("GameConst")
                .and_then(|v| v.nonempty_str("PopulationItemId"))
                .or_internal("缺少希望物品")?;
            resource::grant(s, p, now, hope, steps, "zone", &mut vec![])?;
        }
    } else if !matches!(kind, 4096 | 2097152 | 33554432) {
        s.set_i64(
            &["rlv2", "current", "map", "zones", z, "nodes", key, "type"],
            268435456,
        )?;
        s.remove_value_with_delta(&["rlv2", "current", "map", "zones", z, "nodes", key, "stage"])?;
        ext::ext_set(
            s,
            &["rlv2", "run", "nodes", z, key],
            json!({"type":268435456}),
        )?;
    }
    Ok(())
}

pub fn grid_move_to(
    s: &mut PlayerState,
    p: &Context<'_>,
    now: i64,
    route: &Value,
) -> RuleResult<Vec<Value>> {
    let node = walk(s, p, now, route)?;
    if node["type"] == 4194304 {
        let n = floor(s)?;
        enter_special(s, p, now, &format!("zone_portal_normal_{n}_1"))?;
    } else {
        interact(s, p, now, &node)?;
    }
    Ok(vec![])
}

pub fn grid_empty_step(s: &mut PlayerState, p: &Package, _now: i64) -> RuleResult<Vec<Value>> {
    let (_, pos) = cursor(s)?;
    spend(s, 1)?;
    apply_weather(s, p, &position_key(&pos)?)?;
    Ok(vec![])
}

pub fn grid_read_step_zero(s: &mut PlayerState, p: &Package, now: i64) -> RuleResult<Vec<Value>> {
    if s.get(ZERO) != Some(json!(true)) {
        return Ok(vec![]);
    }
    s.set_value(ZERO, json!(false))?;
    let (z, _) = cursor(s)?;
    let area = zone(s, &z)?;
    if area["type"] == "SP" {
        return_to_origin(s, p, now)?;
        return Ok(vec![]);
    }
    let truth = ext::ext_get(s, &["rlv2", "run", "nodes", &z]).or_internal("缺少追猎层数据")?;
    let stage = if let Some(boss) = truth.object_values().find(|v| v["type"] == 4) {
        let base = boss["stage"].str_or_empty();
        let chase = format!("{base}_b");
        if resource::detail(s, p)?
            .dict_record("Stages", &chase)
            .is_some()
        {
            chase
        } else {
            base.to_owned()
        }
    } else {
        let pool = dtnext_data::record::key_values(resource::detail(s, p)?.list("Stages"))
            .filter_map(|(id, _)| id.starts_with("ro6_c_").then_some(id))
            .collect::<Vec<_>>();
        pool[random::below(s, "chase", &z, pool.len())?].to_owned()
    };
    ext::ext_set(s, VISIT, json!({"zone":z,"exit":true,"type":0}))?;
    super::super::battle::queue(s, &stage, "chase")?;
    Ok(vec![])
}
