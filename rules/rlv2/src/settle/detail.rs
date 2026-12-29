use super::history::{relic_and_band, trace_node_type};
use super::*;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;

pub(in super::super) fn record_opening(state: &mut PlayerState, inventory: &Value, group: &str) -> RuleResult {
    let (_, relics) = relic_and_band(inventory);
    crate::ext::ext_set(state, &["rlv2", "run", "initialRecruitGroup"], json!(group))?;
    crate::ext::ext_set(state, &["rlv2", "run", "initial", "relics"], json!(relics))?;
    Ok(())
}

pub(in super::super) fn record_recruit(
    state: &mut PlayerState,
    theme: &str,
    player: &Value,
    ticket: &Value,
    result: &Value,
    cost: i64,
) -> RuleResult {
    let upgrade = result["isUpgrade"] == true;
    let initial = statistics::record_recruit(state, ticket, result, cost);
    if Topic::parse(theme)
        .is_some_and(|topic| !topic.profile().settlement.summary.trace_recruit_record)
    {
        return Ok(());
    }
    let (key, entry) = if upgrade {
        ("upgrades", json!({"charId":result["charId"], "cost":cost}))
    } else {
        ("recruits", json!({"charId":result["charId"], "type":result["type"], "cost":cost}))
    };
    let index;
    let path: &[&str] = if initial {
        &["rlv2", "run", "initial", key]
    } else {
        let Some(step) = player["trace"].as_array().and_then(|trace| trace.len().checked_sub(1)) else {
            return Ok(());
        };
        index = step.to_string();
        &["rlv2", "run", "steps", &index, key]
    };
    let mut entries: Vec<Value> = crate::ext::ext_read(state, path)?.unwrap_or_default();
    entries.push(entry);
    crate::ext::ext_write(state, path, &entries)?;
    Ok(())
}

pub(in super::super) fn record_scene(
    state: &mut PlayerState, current: &Value, scene: &Value, choice: &str,
) -> RuleResult {
    let Some(index) = crate::ending_details::current_step(current) else { return Ok(()) };
    let index = index.to_string();
    let path = &["rlv2", "run", "steps", &index, "scenes", "list"];
    let mut list: Vec<Value> = crate::ext::ext_read(state, path)?.unwrap_or_default();
    list.push(json!({
        "id": scene["id"], "choices": scene["choices"],
        "choiceAdditional": scene["choiceAdditional"], "choice": choice,
    }));
    crate::ext::ext_write(state, path, &list)?;
    let kind_path = &["rlv2", "run", "steps", &index, "type"];
    if crate::ext::ext_get_i64(state, kind_path).is_none() {
        if let Some(kind) = crate::cursor_node(current).and_then(|cursor| cursor.node.field_i64("type")) {
            crate::ext::ext_set_i64(state, kind_path, kind)?;
        }
    }
    Ok(())
}

pub(in super::super) fn record_bank(
    state: &mut PlayerState, current: &Value, bank: &Value, put: i64, withdrawn: i64,
) -> RuleResult {
    let Some(index) = crate::ending_details::current_step(current) else { return Ok(()) };
    let index = index.to_string();
    let path = &["rlv2", "run", "steps", &index, "bank"];
    let prior = crate::ext::ext_get(state, path).unwrap_or_default();
    crate::ext::ext_set(state, path, json!({
        "bankPut": prior["bankPut"].i64_or_zero() + put,
        "bankWithdraw": prior["bankWithdraw"].i64_or_zero() + withdrawn,
        "bankCurrent": bank["current"],
        "bankRecord": bank["record"],
    }))?;
    Ok(())
}

/// detailStr 使用 zlib 未压缩块。
pub(super) fn build_detail_str(
    state: &mut PlayerState,
    theme: &str,
    brief: &Value,
    record: &Value,
) -> RuleResult<String> {
    let troop_chars = record
        .get("troopChars")
        .cloned()
        .unwrap_or_else(|| json!([]));
    let mut object = Map::new();
    object.insert("brief".into(), brief.clone());
    object.insert("troopChars".into(), troop_chars);
    let profile = Topic::parse(theme).ok_or_else(invalid)?.profile();
    if !profile.settlement.hooks.history(state, brief, record, &mut object) {
        let current = state.get(&["rlv2", "current"]).ok_or_else(common::no_run)?;
        let trace = current["player"]["trace"].as_array().map(Vec::as_slice).unwrap_or_default();
        let map = &current["map"];
        let initial = crate::ext::ext_get(state, &["rlv2", "run", "initial"]).unwrap_or_default();
        let group = crate::ext::ext_get(state, &["rlv2", "run", "initialRecruitGroup"]);
        object.insert(
            "initial".into(),
            json!({
                "mode": brief["mode"],
                "band": brief["band"],
                "relics": initial["relics"].as_array().map(Vec::as_slice).unwrap_or_default(),
                "support": initial["support"].str_or_empty(),
                "recruitSet": group,
                "recruits": initial["recruits"].as_array().map(Vec::as_slice).unwrap_or_default(),
                "upgrades": initial["upgrades"].as_array().map(Vec::as_slice).unwrap_or_default(),
            }),
        );
        let success = brief.field_i64("success").unwrap_or(0);
        let end_zone = brief.field_str("endZoneId")
            .unwrap_or_default();
        let end_index = current["player"]["cursor"].field_i64("zone")
            .filter(|index| map["zones"][index.to_string()]["id"] == end_zone);
        let history = crate::ext::ext_get(state, &["rlv2", "run", "steps"]).unwrap_or_default();
        let purchases = crate::ending_details::step_purchases(state)?;
        let mut zones = Vec::new();
        let order = trace_zone_order(&current["player"]);
        for (zone, base) in order.into_iter().zip(record["zones"].array_items()) {
            let zone_id = base.field_str("zoneId")
                .unwrap_or_default()
                .to_string();
            let is_end = !end_zone.is_empty() && zone_id == end_zone
                && end_index.is_none_or(|index| index == zone);
            let entries: Vec<_> = trace
                .iter()
                .enumerate()
                .filter(|(_, entry)| entry.field_i64("zone") == Some(zone))
                .collect();
            let last = entries.len().saturating_sub(1);
            let steps: Vec<Value> = entries
                .into_iter()
                .enumerate()
                .map(|(index, (trace_index, entry))| {
                    let x = entry["position"]["x"].i64_or_zero();
                    let y = entry["position"]["y"].i64_or_zero();
                    let key = trace_index.to_string();
                    let detail = &history[&key];
                    let node_type = trace_node_type(map, entry, detail.field_i64("type"));
                    let failed_tail = success != 1 && is_end && index == last;
                    let mut step = json!({
                        "index": format!("{}", x * 100 + y),
                        "position": { "x": x, "y": y },
                        "type": node_type,
                        "pass": !failed_tail,
                    });
                    for key in ["battle", "recruits", "upgrades", "scenes"] {
                        if let Some(value) = detail.get(key) {
                            step[key] = value.clone();
                        }
                    }
                    use crate::event_kind::{BATTLE_SHOP, SHOP, SECRET_SHOP, EMERGENCY_AID};
                    if matches!(node_type, BATTLE_SHOP | SHOP | SECRET_SHOP | EMERGENCY_AID)
                        || purchases.contains_key(&key) || detail.get("bank").is_some()
                    {
                        let mut shop = detail.get("bank").cloned().unwrap_or_else(|| json!({
                            "bankPut": 0, "bankWithdraw": 0, "bankCurrent": -1, "bankRecord": -1,
                        }));
                        let buys = purchases.get(&key).map(Vec::as_slice).unwrap_or_default();
                        shop["buys"] = json!(buys);
                        step["shop"] = shop;
                    }
                    step
                })
                .collect();
            zones.push(json!({
                "index": base.get("index").cloned().unwrap_or(json!(zone)),
                "zoneId": zone_id,
                "variation": base.get("variation").cloned().unwrap_or_else(|| json!([])),
                "pass": !is_end,
                "steps": steps,
                "snapRecruits": [],
                "snapSettleCover": [],
            }));
        }
        object.insert("zones".into(), Value::Array(zones));
    }
    let bytes = serde_json::to_vec(&object)?;
    Ok(BASE64.encode(zlib_stored(&bytes)))
}

fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 16);
    out.push(0x78);
    out.push(0x01);
    let mut offset = 0usize;
    if data.is_empty() {
        out.extend_from_slice(&[0x01, 0x00, 0x00, 0xff, 0xff]);
    }
    while offset < data.len() {
        let chunk = (data.len() - offset).min(0xffff);
        let last = offset + chunk == data.len();
        out.push(if last { 0x01 } else { 0x00 });
        let len = chunk as u16;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(&data[offset..offset + chunk]);
        offset += chunk;
    }
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

fn adler32(data: &[u8]) -> u32 {
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for byte in data {
        a = (a + u32::from(*byte)) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}
