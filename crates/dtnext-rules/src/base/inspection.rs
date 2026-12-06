//! Read-only room cards from the committed base and, when available, its layout catalog.
use super::construction as rules;
use dtnext_data::Package;
use serde_json::{json, Value};
use std::collections::BTreeSet;

const LAYOUTS: &str = "Layouts";
const ROOM_TYPES: &[&str] = &[
    "CONTROL", "POWER", "MANUFACTURE", "TRADING", "DORMITORY", "MEETING",
    "HIRE", "WORKSHOP", "TRAINING", "PRIVATE", "RECYCLE", "SHOP",
];
pub const REMOVABLE: &[&str] = &["MANUFACTURE", "POWER", "TRADING"];

pub fn project(building: &Value, package: Option<&Package>) -> Value {
    let Some(building) = building.as_object().filter(|b| !b.is_empty()) else {
        return json!({"initialized": false, "rooms": []});
    };
    let empty = Value::Null;
    let get = |field: &str| building.get(field).unwrap_or(&empty);
    let slots = get("roomSlots").as_object();
    let layout = package.and_then(|pkg| pkg.record(
        rules::BUILDING_TABLE, LAYOUTS, get("layout").as_str().unwrap_or("v0"),
    ));
    let blueprint = layout.as_ref().and_then(|layout| layout.list("Slots"))
        .into_iter().flat_map(|data| {
            (0..data.len()).filter_map(move |i| {
                let slot = data.table(i)?.table("Value")?;
                Some((slot.str("Id")?.to_owned(), slot))
            })
        }).collect::<std::collections::BTreeMap<_, _>>();
    let room_types = ROOM_TYPES.iter().filter_map(|id| {
        let room = package?.record(rules::BUILDING_TABLE, rules::ROOMS_CONTAINER, id)?;
        let size = room.table("Size")?;
        Some((*id, room.i64("Category")?, size.i64("Row")?, size.i64("Col")?))
    }).collect::<Vec<_>>();
    let ids = blueprint.keys().chain(slots.into_iter().flatten().map(|(id, _)| id))
        .collect::<BTreeSet<_>>();
    let mut rows = Vec::new();
    let mut power: Option<i64> = package.map(|_| 0);
    for id in ids.into_iter().take(128) {
        let slot = slots.and_then(|slots| slots.get(id));
        let meta = blueprint.get(id);
        let state = slot.and_then(|s| s["state"].as_i64()).unwrap_or(-1);
        let level = slot.and_then(|s| s["level"].as_i64()).unwrap_or(0);
        let room_id = slot.and_then(|s| s["roomId"].as_str()).unwrap_or("NONE");
        let staff = slot.and_then(|s| s["charInstIds"].as_array()).into_iter().flatten()
            .filter_map(Value::as_i64).filter(|id| *id > 0).take(16).collect::<Vec<_>>();
        let completion = slot.and_then(|s| s["completeConstructTime"].as_i64()).filter(|time| *time > 0);
        let choices = if state == 0 {
            meta.and_then(|slot| {
                let category = slot.i64("Category")?;
                let size = slot.table("Size")?;
                let row = size.i64("Row")?;
                let col = size.i64("Col")?;
                Some(room_types.iter().filter_map(|(id, cat, r, c)| {
                    (matches!(category, 1 | 2 | 4 | 64) && *cat == category
                        && *r > 0 && *r <= row && *c > 0 && *c <= col).then_some(*id)
                }).collect::<Vec<_>>())
            }).unwrap_or_default()
        } else { Vec::new() };
        let floor = meta.and_then(|slot| slot.str("StoreyId"));
        let position = meta.and_then(|slot| slot.table("Offset"));
        let current_phase = package.and_then(|pkg| rules::room_phase(pkg, room_id, level));
        if let Some(p) = power.as_mut() {
            *p = p.saturating_add(current_phase.as_ref().map_or(0, |row| row.electricity));
        }
        rows.push(json!({
            "id": id, "roomId": room_id, "state": state, "level": level, "staff": staff,
            "floor": floor, "row": position.as_ref().and_then(|pos| pos.i64("Row")),
            "col": position.as_ref().and_then(|pos| pos.i64("Col")),
            "completion": completion,
            "choices": choices,
            "maxLevel": package.map(|pkg| rules::room_max_level(pkg, room_id)),
            "degradable": package.is_some_and(|pkg| rules::room_can_level_down(pkg, room_id)),
            "demolishable": package.is_some() && state == 2 && level == 1
                && staff.is_empty() && REMOVABLE.contains(&room_id),
            "electricity": current_phase.map(|p| p.electricity),
        }));
    }
    rows.sort_by(|a,b| {
        (a["row"].as_i64().unwrap_or(i64::MAX), a["col"].as_i64().unwrap_or(i64::MAX), a["id"].as_str())
        .cmp(&(b["row"].as_i64().unwrap_or(i64::MAX), b["col"].as_i64().unwrap_or(i64::MAX), b["id"].as_str()))
    });
    json!({
        "initialized": true, "rooms": rows, "hasLayout": layout.is_some(),
        "drones": get("status").pointer("/labor/value").and_then(Value::as_i64),
        "droneMax": get("status").pointer("/labor/maxValue").and_then(Value::as_i64),
        "power": power,
    })
}
