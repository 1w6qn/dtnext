use super::clearing::{passage_room, write_cleared_slot};
use super::layout::{layout_id, touch_max_level};
use super::*;

pub(crate) fn seed_maxed_slots(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    let root = package.root(BUILDING_TABLE).or_internal("满配基建缺少基建表")?;
    let control = root.require_str("ControlSlotId")?;
    let layout = layout_id(state, package).or_internal("满配基建缺少唯一原生房间布局")?;
    let slots = package.building_layout(&layout)
        .and_then(|row| row.list("Slots"))
        .or_internal("满配基建缺少房间槽位")?;
    let max_control = room_max_level(package, "CONTROL")
        .filter(|level| *level > 0).or_internal("满配基建缺少控制中枢等级")?;
    RuleError::internal_if(
        !key_values(Some(slots)).any(|(id, _)| id == control),
        "满配基建缺少控制中枢槽位",
    )?;
    if state.object_len(&["building", "roomSlots"]) != Some(0)
        || state.contains(&["building", "status", "labor"])
    {
        return Err(RuleError::internal("满配基建只能用于全新模板"));
    }
    state.set_value(&["building", "layout"], Value::String(layout))?;
    let mut capacity = root.require_i64("InitMaxLabor")?.max(0);
    for (id, slot) in key_values(Some(slots)) {
        if id == control {
            write_cleared_slot(state, id, Some("CONTROL"), max_control)?;
            touch_max_level(state, "CONTROL", max_control)?;
        } else {
            let passage = passage_room(slot.enum_value("Category").or_internal("满配基建缺少槽位分类")?);
            write_cleared_slot(state, id, passage, i64::from(passage.is_some()))?;
            capacity = capacity.saturating_add(slot.require_i64("ProvideLabor")?.max(0));
        }
    }
    state.set_value(&["building", "status", "labor"], serde_json::json!({
        "value":capacity,"maxValue":capacity,"lastUpdateTime":now,"buffSpeed":0,"processPoint":0.0,
    }))?;
    Ok(())
}

pub(crate) fn build_new_maxed_base(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    let root = package.root(BUILDING_TABLE).or_internal("满配基建缺少基建表")?;
    let meeting = root.str("MeetingSlotId").or_internal("满配基建缺少会客室布局锚点")?;
    let plan = plan_maxed_base_layout(state, package, meeting)?;

    // 仅新建模板可模拟跨日恢复无人机，建材仍需实际扣除。
    let max_labor = state.get_i64_or_zero(&["building", "status", "labor", "maxValue"]);
    for (room, slot) in plan {
        let max_level = room_max_level(package, room).or_internal("满配基建缺少房间等级")?;
        for level in 1..=max_level {
            let phase = room_phase(package, room, level)
                .ok_or_else(|| RuleError::internal(format!("满配基建缺少房间阶段：{room} {level}")))?;
            state.set_i64(&LABOR, max_labor)?;
            let started = now.saturating_sub(phase.build_cost.time.max(1));
            let rejected = if level == 1 {
                let outcome = build_room(state, Some(package), &slot, room, started)?;
                if outcome.built { None } else { Some(format!("{:?}", outcome.reject)) }
            } else {
                let outcome = upgrade_room(state, Some(package), started, &slot, level)?;
                if outcome.upgraded { None } else { Some(format!("{:?}", outcome.reject)) }
            };
            if let Some(rejected) = rejected {
                return Err(RuleError::internal(format!(
                    "满配基建不能建造 {slot}/{room} Lv.{level}：{rejected}"
                )));
            }
            if complete_upgrade_room_targeted(state, Some(package), &slot, level, now)?.completed.len() != 1 {
                return Err(RuleError::internal(format!("满配基建未完工 {slot}/{room} Lv.{level}")));
            }
        }
    }
    state.set_i64(&LABOR, max_labor)?;
    Ok(())
}

fn plan_maxed_base_layout(
    state: &mut PlayerState,
    package: &Package,
    meeting: &str,
) -> RuleResult<Vec<(&'static str, String)>> {
    let mut empty: Vec<_> = room_slots(state).entries().filter_map(|(id, slot)| {
        (slot.get_i64("state") == Some(0) && slot.get_str("roomId").as_deref() == Some("NONE"))
            .then(|| id.to_owned())
    }).collect();
    let layout_id = layout_id(state, package).or_internal("满配基建缺少唯一原生房间布局")?;
    let layout = package.building_layout(&layout_id)
        .and_then(|layout| layout.list("Slots")).or_internal("满配基建缺少原生房间布局")?;
    let mut footprints = std::collections::BTreeMap::new();
    let mut order = std::collections::BTreeMap::new();
    for (i, (id, slot)) in key_values(Some(layout)).enumerate() {
        footprints.entry(id).or_insert_with(|| RoomFootprint::read(slot));
        let Some(offset) = slot.table("Offset") else { continue };
        if let (Some(row), Some(col)) = (offset.i64("Row"), offset.i64("Col")) {
            order.insert(id, (std::cmp::Reverse(row), col, i));
        }
    }
    empty.sort_by_key(|id| {
        let rank = order.get(id.as_str()).copied();
        (rank.is_none(), rank)
    });
    let mut take = |room: &str, limit: usize| -> Vec<String> {
        let mut selected = Vec::new();
        let Some(required) = RoomFootprint::for_room(package, room) else { return selected; };
        empty.retain(|id| {
            if selected.len() < limit && (id == meeting) == (room == "MEETING")
                && footprints.get(id.as_str()).and_then(Option::as_ref)
                    .is_some_and(|slot| slot.accepts(&required))
            {
                selected.push(id.clone());
                false
            } else {
                true
            }
        });
        selected
    };
    let cap = |room: &str| -> RuleResult<usize> {
        Ok(match room_max_count(package, room)? {
            Some(count) => count as usize,
            None => usize::MAX,
        })
    };
    let mut plan = Vec::<(&str, String)>::new();
    for id in take("POWER", cap("POWER")?) { plan.push(("POWER", id)); }
    // 制造站和贸易站共用槽位，交替安排后才能建造依赖它们的设施。
    let (mut manufacture, mut trading) = (0, 0);
    loop {
        let mut added = false;
        for (room, count) in [("MANUFACTURE", &mut manufacture), ("TRADING", &mut trading)] {
            if *count >= cap(room)? { continue; }
            if let Some(id) = take(room, 1).pop() {
                plan.push((room, id));
                *count += 1;
                added = true;
            }
        }
        if !added { break; }
    }
    for room in ["WORKSHOP", "MEETING", "HIRE", "TRAINING", "RECYCLE", "DORMITORY", "PRIVATE"] {
        let entries = take(room, cap(room)?);
        if entries.is_empty() && room_max_level(package, room).or_internal("满配基建缺少房间等级")? > 0 {
            return Err(RuleError::internal(format!("满配基建无可用蓝图：{room}")));
        }
        for id in entries { plan.push((room, id)); }
    }
    Ok(plan)
}
