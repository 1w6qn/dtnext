//! 自定义（DIY）基建：/building/upgradeDiyLevel。
//!
//! 参考实现（DoctorateTs app/game/modules/building/logic/construction.ts:upgradeDiyLevel）是
//! "简化实现"——不扣任何资源，只把 `event.building` 刷新到下一个 04:00/16:00 重置边界，
//! 让客户端重新拉取基建事件。这里保持同一行为（202 + delta）。

use anyhow::Result;
use dtnext_state::PlayerState;

use crate::furniture::FurnitureIndex;

/// `/building/upgradeDiyLevel` 的结果。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DiyLevelOutcome {
    /// 写入后的 `event.building`。
    pub event_building: i64,
    /// `event.building` 是否真的变了。
    pub changed: bool,
}

/// 刷新 `event.building` 到下一个重置边界（无其它副作用）。
pub fn upgrade_diy_level(state: &mut PlayerState, now: i64) -> Result<DiyLevelOutcome> {
    let boundary = crate::reset::next_daily_boundary(now);
    let changed = state.set_i64(&["event", "building"], boundary)?;
    Ok(DiyLevelOutcome {
        event_building: boundary,
        changed,
    })
}

/// DIY 方案写入结果（changeDiySolution）。
#[derive(Debug, Clone, PartialEq)]
pub struct ChangeDiyOutcome {
    pub applied: bool,
    /// 房间槽位是否真实存在。
    pub room_found: bool,
    pub slot_id: String,
    /// 按方案内家具 Excel 舒适度求和后的房间 comfort（会客室不写）。
    pub comfort: i64,
}

/// 写入房间 / 会客室的 diySolution，并按家具 Excel 重算舒适度。
///
/// 对齐 DoctorateTs app/game/modules/building/logic/manufacture.ts:changeDiySolution：
/// - slot_36 是会客室，直接写 rooms.MEETING.slot_36.diySolution 且不重算 comfort；
/// - 其余槽位按 roomSlots[slotId].roomId 找房间类型，写 diySolution 与 comfort
///   （墙纸/地板/地毯/其它家具的 comfort 求和）；
/// - 槽位不存在 / solution 不是对象 → 200/202 + 空 delta。
pub fn change_diy_solution(
    state: &mut PlayerState,
    furniture: &FurnitureIndex,
    room_slot_id: &str,
    solution: &serde_json::Value,
    package: Option<&dtnext_data::Package>,
) -> Result<ChangeDiyOutcome> {
    use std::collections::BTreeMap;
    let rejected = || ChangeDiyOutcome {
        applied: false, room_found: false, slot_id: room_slot_id.to_string(), comfort: 0,
    };
    let Some(wanted) = solution_counts(solution) else { return Ok(rejected()); };
    let rooms = state.get(&["building", "rooms"]).unwrap_or_default();
    let mut others = BTreeMap::<String, i64>::new();
    let mut previous = BTreeMap::<String, i64>::new();
    let mut found = false;
    for slots in rooms.as_object().into_iter().flat_map(|rooms| rooms.values()) {
        for (slot, room) in slots.as_object().into_iter().flatten() {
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
        let owned = state.get_i64(&["building", "furniture", id, "count"]).unwrap_or(0);
        let in_use = state.get_i64(&["building", "furniture", id, "inUse"]).unwrap_or(0);
        let elsewhere = others.get(id).copied().unwrap_or(0)
            .max(in_use.saturating_sub(previous.get(id).copied().unwrap_or(0)));
        if *count > owned.saturating_sub(elsewhere).max(0) { return Ok(rejected()); }
    }
    let out = apply_diy_solution(state, furniture, room_slot_id, solution, package)?;
    if out.applied {
        for id in previous.keys().chain(wanted.keys()).collect::<std::collections::BTreeSet<_>>() {
            let in_use = others.get(id).copied().unwrap_or(0) + wanted.get(id).copied().unwrap_or(0);
            state.set_i64(&["building", "furniture", id, "inUse"], in_use)?;
        }
    }
    Ok(out)
}

/// 先按旧宿舍氛围结算，再应用新方案并刷新受氛围影响的基建投影。
pub fn change_diy_solution_at(
    state: &mut PlayerState,
    furniture: &FurnitureIndex,
    room_slot_id: &str,
    solution: &serde_json::Value,
    package: Option<&dtnext_data::Package>,
    now: i64,
) -> Result<ChangeDiyOutcome> {
    let room_type = state.get_str(&["building", "roomSlots", room_slot_id, "roomId"]);
    let changes_comfort = room_type.as_deref() == Some("DORMITORY")
        && room_slot_id != "slot_36"
        && state
            .get_i64(&["building", "rooms", "DORMITORY", room_slot_id, "comfort"])
            .unwrap_or(0)
            != clamp_dorm_comfort(
                package,
                completed_dorm_level(state, room_slot_id),
                solution_comfort(furniture, package, solution, true),
            );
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

fn solution_counts(solution: &serde_json::Value) -> Option<std::collections::BTreeMap<String, i64>> {
    let raw = solution.as_object()?;
    let mut counts = std::collections::BTreeMap::new();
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
fn solution_comfort(
    furniture: &FurnitureIndex,
    package: Option<&dtnext_data::Package>,
    solution: &serde_json::Value,
    is_dorm: bool,
) -> i64 {
    if is_dorm {
        let limit = package
            .and_then(|pkg| {
                pkg.root_record(crate::furniture::BUILDING_TABLE, "clz_Torappu_BuildingData")
            })
            .and_then(|row| row.i64("FurniDuplicationLimit"))
            .filter(|limit| *limit > 0)
            .unwrap_or(i64::MAX);
        if let Some(counts) = solution_counts(solution) {
            let groups = furniture.room_group_comfort(&counts);
            return counts.into_iter().fold(groups, |total, (id, count)| {
                total.saturating_add(furniture.comfort(&id).saturating_mul(count.min(limit)))
            });
        }
    }
    furniture.solution_comfort(solution)
}

pub(crate) fn completed_dorm_level(state: &mut PlayerState, slot: &str) -> Option<i64> {
    let path = ["building", "roomSlots", slot];
    let room = state.get(&path)?;
    if room["roomId"].as_str() != Some("DORMITORY") {
        return None;
    }
    Some(crate::construction::completed_slot_level(
        room["state"].as_i64()?,
        room["level"].as_i64()?,
    ))
}

fn clamp_dorm_comfort(
    package: Option<&dtnext_data::Package>,
    level: Option<i64>,
    raw: i64,
) -> i64 {
    let raw = raw.max(0);
    let (Some(package), Some(level)) = (package, level) else {
        return raw;
    };
    if level == 0 {
        return 0;
    }
    let limit = usize::try_from(level - 1).ok().and_then(|index| {
        package
            .root_record(crate::furniture::BUILDING_TABLE, "clz_Torappu_BuildingData")?
            .table("DormData")?
            .list("Phases")?
            .table(index)?
            .i64("DecorationLimit")
            .filter(|limit| *limit > 0)
    });
    limit.map_or(raw, |limit| raw.min(limit))
}

/// 客户端的 comfort 已是有效值。读时也为仍含旧超限值的活档封顶，
/// 不写入存档，也不改已发放的奖励。
pub(crate) fn effective_dorm_comfort(
    state: &mut PlayerState,
    package: Option<&dtnext_data::Package>,
    slot: &str,
) -> i64 {
    let stored = state
        .get_i64(&["building", "rooms", "DORMITORY", slot, "comfort"])
        .unwrap_or(0);
    clamp_dorm_comfort(package, completed_dorm_level(state, slot), stored)
}

/// 仅真实施工状态变更后重投影。缺少完整布局的旧档不能从空物件猜原始分；
/// 保留已知数值的来源，仅在能力上限改变时限幅，而且不改任何家具。
pub fn reproject_dorm_comfort(
    state: &mut PlayerState,
    furniture: &FurnitureIndex,
    package: Option<&dtnext_data::Package>,
    slot: &str,
) -> Result<(), crate::RuleError> {
    let (Some(package), Some(level)) = (package, completed_dorm_level(state, slot)) else {
        return Ok(());
    };
    let Some(room) = state.get(&["building", "rooms", "DORMITORY", slot]) else {
        return Ok(());
    };
    let raw = room.get("diySolution").and_then(|solution| {
        let object = solution.as_object()?;
        if !["wallPaper", "floor", "carpet", "other"].iter().all(|key| object.contains_key(*key)) {
            return None;
        }
        let parts = solution_counts(solution)?;
        parts.keys().all(|id| furniture.contains(id))
            .then(|| solution_comfort(furniture, Some(package), solution, true))
    });
    let fallback = ["building", "dormComfortBasis", slot];
    let known = crate::ext::ext_get_i64(state, &fallback);
    let path = ["building", "rooms", "DORMITORY", slot, "comfort"];
    let basis = raw.or(known).or_else(|| room["comfort"].as_i64());
    let Some(basis) = basis else { return Ok(()); };
    let effective = clamp_dorm_comfort(Some(package), Some(level), basis);
    if raw.is_some() {
        let _ = crate::ext::ext_remove(state, &fallback)?;
    } else if known.is_none() && effective < basis {
        crate::ext::ext_set_i64(state, &fallback, basis)?;
    }
    state.set_i64(&path, effective)?;
    Ok(())
}

fn apply_diy_solution(
    state: &mut PlayerState,
    furniture: &FurnitureIndex,
    room_slot_id: &str,
    solution: &serde_json::Value,
    package: Option<&dtnext_data::Package>,
) -> Result<ChangeDiyOutcome> {
    let mut out = ChangeDiyOutcome {
        applied: false,
        room_found: false,
        slot_id: room_slot_id.to_string(),
        comfort: 0,
    };
    if !solution.is_object() || room_slot_id.is_empty() {
        return Ok(out);
    }
    if room_slot_id == "slot_36" {
        let meeting = state.get(&["building", "rooms", "MEETING", room_slot_id]);
        if meeting.is_none() {
            return Ok(out);
        }
        state.set_value(
            &["building", "rooms", "MEETING", room_slot_id, "diySolution"],
            solution.clone(),
        )?;
        out.applied = true;
        out.room_found = true;
        return Ok(out);
    }
    let Some(room_type) = state
        .get(&["building", "roomSlots", room_slot_id, "roomId"])
        .and_then(|value| value.as_str().map(str::to_string))
    else {
        return Ok(out);
    };
    if state
        .get(&["building", "rooms", &room_type, room_slot_id])
        .is_none()
    {
        return Ok(out);
    }
    let mut comfort = solution_comfort(furniture, package, solution, room_type == "DORMITORY");
    if room_type == "DORMITORY" {
        comfort = clamp_dorm_comfort(package, completed_dorm_level(state, room_slot_id), comfort);
        crate::ext::ext_remove(state, &["building", "dormComfortBasis", room_slot_id])?;
    }
    state.set_value(
        &["building", "rooms", &room_type, room_slot_id, "diySolution"],
        solution.clone(),
    )?;
    state.set_i64(
        &["building", "rooms", &room_type, room_slot_id, "comfort"],
        comfort,
    )?;
    out.applied = true;
    out.room_found = true;
    out.comfort = comfort;
    // 任务事件：DIY 布置（参考实现 misc.ts 在写档后 emit DiyComfort；会客室 slot_36 不计）。
    if comfort > 0 {
        if let Some(package) = package {
            let _ = crate::mission::on_diy_comfort(state, package, comfort);
        }
    }
    Ok(out)
}

/// DIY 预设方案保存结果（saveDiyPresetSolution）。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SavePresetOutcome {
    pub applied: bool,
    /// 写入 building.diyPresetSolutions 的数字槽位键。
    pub key: String,
    /// 方案里命中不到家具表的家具 id（fail-closed：非空时整次写入被拒）。
    pub unknown_furniture: Vec<String>,
    /// 方案是否格式非法（不是对象）。
    pub invalid: bool,
}

/// 客户端按服务端槽位 ID 读取 PlayerBuildingDIYPreset；名称只是可编辑的显示字段。
pub fn save_diy_preset_solution(
    state: &mut PlayerState,
    furniture: &FurnitureIndex,
    payload: &serde_json::Value,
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

    let mut unknown = Vec::new();
    let mut check_id = |value: Option<&serde_json::Value>| {
        if let Some(id) = value.and_then(serde_json::Value::as_str) {
            if !id.is_empty() && !furniture.is_empty() && !furniture.contains(id) {
                unknown.push(id.to_string());
            }
        }
    };
    check_id(raw.get("wallPaper"));
    check_id(raw.get("floor"));
    for field in ["carpet", "other"] {
        if let Some(list) = raw.get(field).and_then(serde_json::Value::as_array) {
            for item in list {
                check_id(item.get("id"));
            }
        }
    }
    if !unknown.is_empty() {
        out.unknown_furniture = unknown;
        return Ok(out);
    }

    let mutate_list = |value: Option<&serde_json::Value>| -> Option<serde_json::Value> {
        let list = value?.as_array()?;
        let mut clean = Vec::with_capacity(list.len());
        for item in list {
            let Some(id) = item.get("id").and_then(serde_json::Value::as_str) else {
                continue;
            };
            let coordinate = item
                .get("coordinate")
                .and_then(serde_json::Value::as_object)
                .cloned()
                .unwrap_or_default();
            let x = coordinate
                .get("x")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0);
            let y = coordinate
                .get("y")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0);
            let mut position = serde_json::json!({ "x": x, "y": y });
            // Native presets use an Int32 direction; legacy presets can omit it.
            if let Some(dir) = coordinate
                .get("dir")
                .and_then(serde_json::Value::as_i64)
                .and_then(|value| i32::try_from(value).ok())
            {
                position["dir"] = serde_json::Value::from(dir);
            }
            clean.push(serde_json::json!({
                "id": id,
                "coordinate": position,
            }));
        }
        Some(serde_json::Value::Array(clean))
    };
    let wall_paper = raw
        .get("wallPaper")
        .and_then(serde_json::Value::as_str)
        .map(|value| serde_json::Value::String(value.to_string()))
        .unwrap_or(serde_json::Value::Null);
    let floor = raw
        .get("floor")
        .and_then(serde_json::Value::as_str)
        .map(|value| serde_json::Value::String(value.to_string()))
        .unwrap_or(serde_json::Value::Null);
    let mut clean = serde_json::Map::new();
    clean.insert("wallPaper".to_string(), wall_paper);
    clean.insert("floor".to_string(), floor);
    if let Some(list) = mutate_list(raw.get("carpet")) {
        clean.insert("carpet".to_string(), list);
    }
    if let Some(list) = mutate_list(raw.get("other")) {
        clean.insert("other".to_string(), list);
    }
    state.set_value(
        &["building", "diyPresetSolutions", &key],
        serde_json::json!({
            "name": payload["name"].as_str().unwrap_or_default(),
            "roomType": payload["roomType"].as_str().unwrap_or_default(),
            "thumbnail": payload["thumbnail"].as_str().unwrap_or_default(),
            "solution": clean,
        }),
    )?;
    out.applied = true;
    Ok(out)
}
