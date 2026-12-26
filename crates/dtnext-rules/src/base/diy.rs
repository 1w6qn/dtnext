// 客户端通过 event.building 重拉基建事件，升级 DIY 只需刷新这个时间。

use std::collections::{BTreeMap, BTreeSet};
use dtnext_rules_core::tables::BUILDING_TABLE;
use anyhow::Result;
use dtnext_rules_core::prelude::*;
use crate::furniture::{FurnitureIndex, placed_ids};
pub(crate) use dtnext_rules_base::diy::{clamp_dorm_comfort, completed_dorm_level, effective_dorm_comfort};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DiyLevelOutcome {
    pub event_building: i64,
    pub changed: bool,
}

pub fn upgrade_diy_level(state: &mut PlayerState, now: i64) -> Result<DiyLevelOutcome> {
    let boundary = crate::reset::next_daily_boundary(now);
    let changed = state.set_i64(&["event", "building"], boundary)?;
    Ok(DiyLevelOutcome {
        event_building: boundary,
        changed,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChangeDiyOutcome {
    pub applied: bool,
    pub room_found: bool,
    pub slot_id: String,
    pub comfort: i64,
}

pub fn change_diy_solution(
    state: &mut PlayerState,
    furniture: &FurnitureIndex,
    room_slot_id: &str,
    solution: &Value,
    package: Option<&Package>,
) -> Result<ChangeDiyOutcome> {
    let rejected = || ChangeDiyOutcome {
        applied: false, room_found: false, slot_id: room_slot_id.to_string(), comfort: 0,
    };
    let Some(wanted) = solution_counts(solution) else { return Ok(rejected()); };
    let rooms = state.get(&["building", "rooms"]).unwrap_or_default();
    let mut others = BTreeMap::<String, i64>::new();
    let mut previous = BTreeMap::<String, i64>::new();
    let mut found = false;
    for slots in rooms.object_values() {
        for (slot, room) in slots.object_entries() {
            if slot == room_slot_id { found = true; }
            if let Some(counts) = room.get("diySolution").and_then(solution_counts) {
                let target = if slot == room_slot_id { &mut previous } else { &mut others };
                for (id, count) in counts { *target.entry(id).or_default() += count; }
            }
        }
    }
    if !found { return Ok(rejected()); }
    // count 是持有总数，inUse 与真实布置共同约束跨房间占用；同房间原有家具可复用。
    for (id, count) in &wanted {
        if !furniture.contains(id) { return Ok(rejected()); }
        let owned = state.get_i64_or_zero(&["building", "furniture", id, "count"]);
        let in_use = state.get_i64_or_zero(&["building", "furniture", id, "inUse"]);
        let elsewhere = others.get(id).copied().unwrap_or(0)
            .max(in_use.saturating_sub(previous.get(id).copied().unwrap_or(0)));
        if *count > owned.saturating_sub(elsewhere).max(0) { return Ok(rejected()); }
    }
    if room_slot_id.is_empty() {
        return Ok(rejected());
    }
    let meeting = room_slot_id == "slot_36";
    let room = if meeting {
        "MEETING".to_owned()
    } else {
        some_or!(state.get_str(&["building", "roomSlots", room_slot_id, "roomId"]), return Ok(rejected()))
    };
    if !state.contains(&["building", "rooms", &room, room_slot_id]) {
        return Ok(rejected());
    }
    let comfort = if meeting {
        0
    } else if room == "DORMITORY" {
        let basis = dorm_comfort(furniture, package, &wanted)?;
        let effective = clamp_dorm_comfort(package, completed_dorm_level(state, room_slot_id), basis)?;
        crate::ext::ext_remove(state, &["building", "dormComfortBasis", room_slot_id])?;
        effective
    } else {
        furniture.solution_comfort(solution)
    };
    state.set_value(&["building", "rooms", &room, room_slot_id, "diySolution"], solution)?;
    if !meeting {
        state.set_i64(&["building", "rooms", &room, room_slot_id, "comfort"], comfort)?;
        if let Some(package) = package.filter(|_| comfort > 0) {
            dtnext_rules_core::mission::on_diy_comfort(state, package, comfort)?;
        }
    }
    for id in previous.keys().chain(wanted.keys()).collect::<BTreeSet<_>>() {
        let in_use = others.get(id).copied().unwrap_or(0) + wanted.get(id).copied().unwrap_or(0);
        state.set_i64(&["building", "furniture", id, "inUse"], in_use)?;
    }
    Ok(ChangeDiyOutcome { applied: true, room_found: true, slot_id: room_slot_id.to_owned(), comfort })
}

pub fn change_diy_solution_at(
    state: &mut PlayerState,
    furniture: &FurnitureIndex,
    room_slot_id: &str,
    solution: &Value,
    package: Option<&Package>,
    now: i64,
) -> Result<ChangeDiyOutcome> {
    let room_type = state.get_str(&["building", "roomSlots", room_slot_id, "roomId"]);
    let changes_comfort = room_type.as_deref() == Some("DORMITORY")
        && room_slot_id != "slot_36"
        && state.get_i64_or_zero(&["building", "rooms", "DORMITORY", room_slot_id, "comfort"])
            != clamp_dorm_comfort(
                package,
                completed_dorm_level(state, room_slot_id),
                match solution_counts(solution) {
                    Some(parts) => dorm_comfort(furniture, package, &parts)?,
                    None => return change_diy_solution(state, furniture, room_slot_id, solution, package),
                },
            )?;
    let Some(package) = package.filter(|_| changes_comfort) else {
        return change_diy_solution(state, furniture, room_slot_id, solution, package);
    };
    Ok(crate::construction::apply_timed_change(
        state,
        Some(package),
        now,
        |candidate| {
            change_diy_solution(candidate, furniture, room_slot_id, solution, Some(package))
                .map_err(|error| crate::RuleError::internal(error.to_string()))
        },
        |outcome| outcome.applied,
    )?)
}

fn solution_counts(solution: &Value) -> Option<BTreeMap<String, i64>> {
    let raw = solution.as_object()?;
    let mut counts = BTreeMap::new();
    for field in ["wallPaper", "floor"] {
        if let Some(value) = raw.get(field).filter(|value| !value.is_null()) {
            let id = value.as_str()?;
            if !id.is_empty() { *counts.entry(id.to_string()).or_default() += 1; }
        }
    }
    for field in ["carpet", "other"] {
        if let Some(value) = raw.get(field).filter(|value| !value.is_null()) {
            for item in value.as_array()? {
                let id = item.get("id")?.as_str()?;
                if id.is_empty() { return None; }
                *counts.entry(id.to_string()).or_default() += 1;
            }
        }
    }
    Some(counts)
}
/// 宿舍重复上限只用于氛围分数，实际摆放与占库存仍逐件统计。
fn dorm_comfort(
    furniture: &FurnitureIndex,
    package: Option<&Package>,
    counts: &BTreeMap<String, i64>,
) -> RuleResult<i64> {
    let limit = match package {
        Some(pkg) => pkg.root(BUILDING_TABLE)
            .and_then(|row| row.i64("FurniDuplicationLimit"))
            .filter(|limit| *limit > 0)
            .or_internal("宿舍缺少家具重复计分上限")?,
        None => i64::MAX,
    };
    let groups = furniture.room_group_comfort(counts);
    Ok(counts.iter().fold(groups, |total, (id, &count)| {
        total.saturating_add(furniture.comfort(id).saturating_mul(count.min(limit)))
    }))
}

// 旧档布局不完整时无法重算原始氛围，只能按新上限限制已知值。
pub fn reproject_dorm_comfort(
    state: &mut PlayerState,
    furniture: &FurnitureIndex,
    package: Option<&Package>,
    slot: &str,
) -> RuleResult {
    let (Some(package), Some(level)) = (package, completed_dorm_level(state, slot)) else {
        return Ok(());
    };
    let room = some_or!(state.get(&["building", "rooms", "DORMITORY", slot]), return Ok(()));
    let raw = room.get("diySolution").and_then(|solution| {
        let object = solution.as_object()?;
        if !["wallPaper", "floor", "carpet", "other"].iter().all(|key| object.contains_key(*key)) {
            return None;
        }
        let parts = solution_counts(solution)?;
        parts.keys().all(|id| furniture.contains(id))
            .then(|| dorm_comfort(furniture, Some(package), &parts))
    }).transpose()?;
    let fallback = ["building", "dormComfortBasis", slot];
    let known = crate::ext::ext_get_i64(state, &fallback);
    let path = ["building", "rooms", "DORMITORY", slot, "comfort"];
    let basis = raw.or(known).or_else(|| room["comfort"].as_i64());
    let Some(basis) = basis else { return Ok(()); };
    let effective = clamp_dorm_comfort(Some(package), Some(level), basis)?;
    if raw.is_some() {
        crate::ext::ext_remove(state, &fallback)?;
    } else if known.is_none() && effective < basis {
        crate::ext::ext_set_i64(state, &fallback, basis)?;
    }
    state.set_i64(&path, effective)?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct SavePresetOutcome {
    pub applied: bool,
    pub key: String,
    pub unknown_furniture: Vec<String>,
    pub invalid: bool,
}

/// 客户端按服务端槽位 ID 读取 PlayerBuildingDIYPreset；名称只是可编辑的显示字段。
pub fn save_diy_preset_solution(
    state: &mut PlayerState,
    furniture: &FurnitureIndex,
    payload: &Value,
) -> Result<SavePresetOutcome> {
    let mut out = SavePresetOutcome::default();
    let Some(id) = payload["solutionId"].as_i64().filter(|id| *id >= 0) else {
        out.invalid = true;
        return Ok(out);
    };
    let key = id.to_string();
    out.key = key.clone();
    let Some(raw) = payload["solution"].as_object() else {
        out.invalid = true;
        return Ok(out);
    };

    if !furniture.is_empty() {
        out.unknown_furniture = placed_ids(&payload["solution"])
            .filter(|id| !id.is_empty() && !furniture.contains(id))
            .map(str::to_owned)
            .collect();
        if !out.unknown_furniture.is_empty() {
            return Ok(out);
        }
    }

    let mut clean = Map::new();
    for key in ["wallPaper", "floor"] {
        clean.insert(key.to_owned(), json!(raw.field_str(key)));
    }
    for key in ["carpet", "other"] {
        let items = some_or!(raw.field_array(key), continue);
        let normalized = items.iter().filter_map(|item| {
            let id = item.field_str("id")?;
            let coordinate = &item["coordinate"];
            let mut position = json!({
                "x": coordinate["x"].as_f64().unwrap_or_default(),
                "y": coordinate["y"].as_f64().unwrap_or_default(),
            });
            // 原生方向为 Int32，旧预设可省略。
            if let Some(dir) = coordinate.field_i64("dir").and_then(|value| i32::try_from(value).ok()) {
                position["dir"] = Value::from(dir);
            }
            Some(json!({ "id": id, "coordinate": position }))
        }).collect();
        clean.insert(key.to_owned(), Value::Array(normalized));
    }
    state.set_value(
        &["building", "diyPresetSolutions", &key],
        json!({
            "name": payload["name"].as_str().unwrap_or_default(),
            "roomType": payload["roomType"].as_str().unwrap_or_default(),
            "thumbnail": payload["thumbnail"].as_str().unwrap_or_default(),
            "solution": clean,
        }),
    )?;
    out.applied = true;
    Ok(out)
}
