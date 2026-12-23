use super::{effect, event, map, outer, recruit, resource, runtime, topic};
use dtnext_data::record::key_values;
use dtnext_rules_core::{character::*, ext::*, prelude::*, tables::RLV2_TABLE};
mod operators;
mod route;

fn editable(s: &mut PlayerState) -> RuleResult {
    RuleError::reject_if(
        s.contains(&[EXT, "rlv2", "battle"])
            || matches!(event::phase(s)?, event::Phase::Settle | event::Phase::NoRun),
        "战中或待结算时无法编辑探索",
    )
}
fn section(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "RELIC" => "relic",
        "RECRUIT_TICKET" | "UPGRADE_TICKET" | "CUSTOM_TICKET" => "recruit",
        "ACTIVE_TOOL" => "trap",
        "EXPLORE_TOOL" => "exploreTool",
        "KEY_POINT" | "DIVINATION_KIT" => "consumable",
        "COPPER" => "copper",
        _ => return None,
    })
}
pub fn catalog(s: &mut PlayerState, p: &Package, t: &str, now: i64) -> Value {
    let mut out =
        json!({"battle":s.contains(&[EXT,"rlv2","battle"]),"items":{},"operators":{},"route":{}});
    let Ok(d) = outer::detail(p, t) else {
        return out;
    };
    for (id, item) in key_values(d.list("Items")) {
        let Some(key) = resource::item_type(d, id).ok().and_then(section) else {
            continue;
        };
        out["items"][key][id] = json!(item.str("Name").unwrap_or(id));
    }
    if let Some(copper) = p
        .record(RLV2_TABLE, "Modules", t)
        .and_then(|m| m.table("Copper"))
    {
        for (id, row) in key_values(copper.list("CopperData")) {
            out["items"]["copper"][id] = json!(row.str("Name").unwrap_or(id));
        }
    }
    out["operators"] = operators::catalog(s, p);
    out["route"] = route::catalog(s, d, t, now);
    out
}

pub fn normalize(s: &mut PlayerState, p: &Package, old: &Value, new: &mut Value) -> RuleResult {
    editable(s)?;
    let mut allowed = old.clone();
    for key in [
        "/player/property/level",
        "/player/property/exp",
        "/player/property/hp/current",
        "/player/property/hp/max",
        "/player/property/shield",
        "/player/property/gold",
        "/player/property/population/max",
        "/player/property/capacity",
        "/module/san/sanity",
        "/module/dice/count",
        "/module/vision/value",
        "/module/chaos/value",
        "/module/fragment/limitWeight",
        "/module/disaster/disperseStep",
        "/module/gridZone/stepRemain",
        "/module/scrap/limit",
    ] {
        if old.pointer(key) == new.pointer(key) {
            continue;
        }
        let value = new
            .pointer(key)
            .and_then(Value::as_i64)
            .filter(|v| (0..=i32::MAX as i64).contains(v))
            .or_bad_request("局内资源超出有效范围")?;
        *allowed.pointer_mut(key).or_bad_request("本局没有该资源")? = json!(value);
    }
    RuleError::reject_if(allowed != *new, "请通过局内操作编辑物品、干员和地图")?;
    let modules = &mut new["module"];
    for (key, field, kind) in [
        ("san", "sanity", "SAN_POINT"),
        ("vision", "value", "VISION"),
        ("chaos", "value", "CHAOS"),
    ] {
        let before = old["module"][key][field].i64_or_zero();
        let after = modules[key][field].i64_or_zero();
        if before == after {
            continue;
        }
        topic::grant(s, p, 0, kind, "", after - before, &mut vec![])?;
        modules[key] = s
            .get(&["rlv2", "current", "module", key])
            .or_internal("资源模块缺失")?;
        RuleError::reject_if(modules[key][field] != after, "超出本局资源上限")?;
    }
    if modules["fragment"]["limitWeight"] != old["module"]["fragment"]["limitWeight"] {
        let frag = &mut modules["fragment"];
        frag["overWeight"] = json!(frag["limitWeight"].i64_or_zero() * 3 / 2);
    }
    if modules["gridZone"]["stepRemain"] != old["module"]["gridZone"]["stepRemain"] {
        modules["gridZone"]["needConfirmStepZero"] = json!(modules["gridZone"]["stepRemain"] == 0);
    }
    if modules["vision"] != old["module"]["vision"] {
        new["map"] = s
            .get(&["rlv2", "current", "map"])
            .or_internal("缺少本局地图")?;
    }
    Ok(())
}
pub fn apply(s: &mut PlayerState, p: &Package, now: i64, a: &Value) -> RuleResult {
    editable(s)?;
    let op = a.field_str("op").or_bad_request("缺少局内操作类型")?;
    match a.field_str("kind") {
        Some("operators") => operators::apply(s, p, a, op),
        Some("route") => route::apply(s, p, now, a, op),
        Some("items") => items(s, p, now, a, op),
        _ => Err(RuleError::bad_request("不支持的局内操作")),
    }
}
fn items(s: &mut PlayerState, p: &Package, now: i64, a: &Value, op: &str) -> RuleResult {
    let id = a["id"].str_or_empty();
    let key = a["section"].str_or_empty();
    let slot = a["slot"].str_or_empty();
    let t = runtime::theme(s)?;
    let d = outer::detail(p, &t)?;
    if key == "copper" && op == "replace" {
        let path = ["rlv2", "current", "module", "copper", "bag", slot];
        let mut coin = s.get(&path).or_bad_request("钱盒中没有该通宝")?;
        p.record(RLV2_TABLE, "Modules", &t)
            .and_then(|m| m.table("Copper"))
            .and_then(|r| r.dict_record("CopperData", id))
            .or_bad_request("通宝不存在")?;
        RuleError::reject_if(coin["isDrawn"] == true, "已投出的通宝不能替换")?;
        coin["id"] = json!(id);
        coin["layer"] = json!(0);
        coin["countDown"] = json!(0);
        coin["ts"] = json!(now);
        s.set_value(&path, coin)?;
        return Ok(());
    }
    RuleError::reject_if(
        section(resource::item_type(d, id)?) != Some(key),
        "物品与所属分类不符",
    )?;
    let path = ["rlv2", "current", "inventory", key, slot];
    if op == "remove" {
        if key == "trap" {
            RuleError::reject_if(
                s.get_str(&["rlv2", "current", "inventory", "trap", "id"])
                    .as_deref()
                    != Some(id),
                "战术道具不匹配",
            )?;
            s.set_value(&["rlv2", "current", "inventory", "trap"], Value::Null)?;
            return Ok(());
        }
        let item = s.get(&path).or_bad_request("物品实例不存在")?;
        RuleError::reject_if(
            if key == "consumable" {
                slot != id
            } else {
                item["id"] != id
            },
            "物品实例已变化",
        )?;
        if key == "recruit" {
            if item["state"] == 1 {
                recruit::close_recruit_ticket(s, p, slot)?;
            } else {
                RuleError::reject_if(item["state"] != 0, "招募券已结束")?;
                s.set_i64(&["rlv2", "current", "inventory", key, slot, "state"], 2)?;
                if let Some(mut q) = ext_get(s, &["rlv2", "run", "queuedTickets"]) {
                    if let Some(list) = q.as_array_mut() {
                        list.retain(|v| v != slot);
                    }
                    ext_set(s, &["rlv2", "run", "queuedTickets"], q)?;
                }
            }
        } else {
            s.remove_value_with_delta(&path)?;
            if key == "relic" {
                effect::refresh_layers(s, p)?;
            }
        }
        return Ok(());
    }
    if matches!(key, "exploreTool" | "consumable") && matches!(op, "add" | "set") {
        let count = a
            .field_i64("count")
            .filter(|v| (1..=i32::MAX as i64).contains(v))
            .or_bad_request("持有数量无效")?;
        if key == "consumable" {
            s.set_i64(&["rlv2", "current", "inventory", key, id], count)?;
        } else {
            let index = if op == "add" {
                resource::next_instance(s, "tool")?
            } else {
                RuleError::reject_if(s.get(&path).is_none_or(|v| v["id"] != id), "探索工具已变化")?;
                slot.to_owned()
            };
            s.set_value(
                &["rlv2", "current", "inventory", key, &index],
                json!({"id":id,"ts":now,"count":count}),
            )?;
        }
        return Ok(());
    }
    RuleError::reject_if(op != "add" || key == "copper", "不支持的物品操作")?;
    resource::grant(s, p, now, id, 1, "operator", &mut vec![])
}
