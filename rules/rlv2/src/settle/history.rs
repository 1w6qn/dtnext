use super::*;

pub(super) fn bp_entry(before: i64, after: i64) -> Value {
    json!({ "cnt": after - before, "from": before, "to": after })
}

/// 局外本月委托槽位 → mission 列表（结算协议下发 MissionItem 的 id，不是槽位）。
pub(super) fn outer_mission_list(outer: &Value) -> Vec<Value> {
    outer["mission"]["list"].as_array()
        .map(|slots| {
            slots
                .iter()
                .map(|slot| slot.get("mission").cloned().unwrap_or(Value::Null))
                .collect()
        })
        .unwrap_or_default()
}

fn slot_number(key: &str) -> i64 {
    let digits: String = key
        .chars()
        .rev()
        .take_while(char::is_ascii_digit)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    digits.parse().unwrap_or(0)
}

pub(super) fn slot_ids(object: Option<&Value>) -> Vec<String> {
    let map = some_or!(object.and_then(Value::as_object), return Vec::new());
    let mut slots: Vec<&String> = map.keys().collect();
    slots.sort_by_key(|key| slot_number(key));
    slots
        .into_iter()
        .filter_map(|slot| map[slot].field_str("id"))
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .collect()
}

pub(super) fn slot_id_list(object: Option<&Value>) -> Vec<String> {
    match object {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|item| item.field_str("id"))
            .map(str::to_string)
            .collect(),
        other => slot_ids(other),
    }
}

/// 官服 702 的分队占用藏品槽，但 record.relicList 排除分队 ID。
pub(super) fn relic_and_band(inventory: &Value) -> (String, Vec<String>) {
    let relic = inventory.get("relic");
    let mut band = String::new();
    if let Some(map) = relic.and_then(Value::as_object) {
        let mut slots: Vec<&String> = map.keys().collect();
        slots.sort_by_key(|key| slot_number(key));
        for slot in slots {
            let id = some_or!(map[slot].field_str("id"), continue);
            if band.is_empty() && id.split('_').any(|seg| seg == "band") {
                band = id.to_string();
            }
        }
    }
    let relics = slot_ids(relic)
        .into_iter()
        .filter(|id| !is_band_relic(id))
        .collect();
    (band, relics)
}

fn is_band_relic(id: &str) -> bool {
    id.split('_').any(|seg| seg == "band")
}

pub(super) fn trace_zone_order(player: &Value) -> Vec<i64> {
    let mut order = Vec::new();
    // 到达新区域后可以直接放弃。此时游标已移动，行动轨迹还没有该区域的节点。
    for entry in player["trace"].array_items().chain(std::iter::once(&player["cursor"])) {
        if let Some(zone) = entry.field_i64("zone").filter(|&index| index > 0) {
            if !order.contains(&zone) {
                order.push(zone);
            }
        }
    }
    order
}

pub(super) fn trace_node_type(map: &Value, entry: &Value, recorded: Option<i64>) -> i64 {
    recorded.or_else(|| trace_node(map, entry)?.field_i64("type")).unwrap_or(0)
}

fn trace_node<'a>(map: &'a Value, entry: &Value) -> Option<&'a Value> {
    let zone = entry.field_i64("zone")?;
    let x = entry["position"]["x"].i64_or_zero();
    let y = entry["position"]["y"].i64_or_zero();
    let nodes = map
        .get("zones")?
        .get(zone.to_string().as_str())?
        .get("nodes")?;
    if let Some(node) = nodes.get(format!("{}", x * 100 + y).as_str()) {
        return Some(node);
    }
    nodes.as_object()?.values().find(|node| {
        node["pos"]["x"].as_i64() == Some(x)
            && node["pos"]["y"].as_i64() == Some(y)
    })
}

pub(super) fn record_zone(state: &mut PlayerState, map: &Value, zone: i64) -> Value {
    let key = zone.to_string();
    let saved;
    let zone_value = if let Some(current) = map["zones"].get(&key) {
        current
    } else {
        saved = crate::ext::ext_get(state, &["rlv2", "run", "gridPortalZones", &key]).unwrap_or_default();
        &saved
    };
    json!({
        "index": zone_value.get("index").and_then(Value::as_i64).unwrap_or(zone),
        "zoneId": zone_value
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| format!("zone_{zone}")),
        "variation": zone_value.get("variation").cloned().unwrap_or_else(|| json!([])),
    })
}

pub(super) fn collect_troop_chars(troop: &Value) -> Vec<Value> {
    let chars = some_or!(troop.field_object("chars"), return Vec::new());
    let mut slots: Vec<&String> = chars.keys().collect();
    slots.sort_by_key(|key| slot_number(key));
    slots
        .into_iter()
        .map(|slot| {
            let char = &chars[slot];
            json!({
                "instId": char
                    .get("instId")
                    .map(value_text)
                    .unwrap_or_else(|| slot.clone()),
                "charId": char.get("charId").and_then(Value::as_str).unwrap_or(""),
                "type": char.get("type").and_then(Value::as_str).unwrap_or("NORMAL"),
                "upgradePhase": char.get("upgradePhase").and_then(Value::as_i64).unwrap_or(0),
                "evolvePhase": char.get("evolvePhase").and_then(Value::as_i64).unwrap_or(0),
                "level": char.get("level").and_then(Value::as_i64).unwrap_or(1),
            })
        })
        .collect()
}

fn value_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        _ => String::new(),
    }
}

pub(super) fn inner_mission_fields(player: &Value) -> (bool, Value) {
    // 702 抓包：player.innerMission 是数组 [{tmpl, progress}]，brief.innerMission=true、
    // innerMissionProcess 取首个委托的 progress。
    match player.get("innerMission") {
        Some(Value::Array(items)) if !items.is_empty() => {
            let progress = items[0]
                .get("progress")
                .cloned()
                .or_else(|| player.get("innerMissionProcess").cloned())
                .unwrap_or(Value::Null);
            (true, progress)
        }
        Some(Value::Object(mission)) if !mission.is_empty() => (
            true,
            mission.get("progress").cloned().unwrap_or(Value::Null),
        ),
        Some(Value::Bool(true)) => (
            true,
            player
                .get("innerMissionProcess")
                .cloned()
                .unwrap_or(Value::Null),
        ),
        _ => (false, Value::Null),
    }
}

/// player.nodeMission → 官方 record.nodeMission（`{任务 id: state}` 映射；702 抓包）。
/// 已是映射形状的存档原样保留；缺失给空映射。
pub(super) fn node_mission_map(player: &Value) -> Value {
    let Some(mission) = player.get("nodeMission") else {
        return json!({});
    };
    if let (Some(id), Some(state)) = (
        mission.field_str("id"),
        mission.get("state"),
    ) {
        let mut map = Map::new();
        map.insert(id.to_string(), state.clone());
        return Value::Object(map);
    }
    match mission {
        Value::Object(_) => mission.clone(),
        _ => json!({}),
    }
}

/// rogue_2 charBuff：编队干员身上的 mutation 列表（charBuff 数组）按编队序去重
/// （264 抓包 record.charBuff=["rogue_2_mutation_2"]，706 为空）。
pub(super) fn char_buff_list(troop: &Value) -> Vec<String> {
    let chars = some_or!(troop.field_object("chars"), return Vec::new());
    let mut slots: Vec<&String> = chars.keys().collect();
    slots.sort_by_key(|key| slot_number(key));
    let mut out: Vec<String> = Vec::new();
    for slot in slots {
        let buffs = some_or!(chars[slot].field_array("charBuff"), continue);
        for buff in buffs {
            let Some(id) = buff.as_str() else { continue };
            if !id.is_empty() && !out.iter().any(|seen| seen == id) {
                out.push(id.to_string());
            }
        }
    }
    out
}
