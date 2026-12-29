use super::layout::touch_max_level;
use super::*;

pub fn room_max_level(package: &Package, room_id: &str) -> Option<i64> {
    let room = package.building_room(room_id)?;
    Some(room.list("Phases")?.len() as i64)
}

pub fn room_can_level_down(package: &Package, room_id: &str) -> Option<bool> {
    package.building_room(room_id)?.bool("CanLevelDown")
}

pub fn upgrade_room(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    room_slot_id: &str,
    target_level: i64,
) -> RuleResult<UpgradeOutcome> {
    let slots = room_slots(state);
    let Some(slot) = slots.get(room_slot_id).filter(ObjectRow::is_object) else {
        tracing::warn!(slot = room_slot_id, "upgradeRoom: unknown room slot");
        return UpgradeOutcome::new(0, Some(UpgradeReject::UnknownRoomSlot));
    };
    let room_id = slot.get_str("roomId").unwrap_or_default();
    let room_id = room_id.as_ref();
    let current_level = slot.get_i64("level").unwrap_or(1).max(1);
    let rejected = |reason| UpgradeOutcome::new(current_level, Some(reason));
    if slot.get_i64("state") != Some(2) {
        return rejected(UpgradeReject::NotBuilt);
    }
    if room_id.is_empty() {
        tracing::warn!(slot = room_slot_id, "upgradeRoom: slot has no room");
        return rejected(UpgradeReject::NoRoom);
    }
    if room_id == "TRAINING"
        && matches!(
            state.get_i64(&["building", "rooms", "TRAINING", room_slot_id, "trainee", "state"]),
            Some(1 | 2)
        )
    {
        return rejected(UpgradeReject::TrainingBusy);
    }
    let Some(package) = package else {
        tracing::warn!(room = room_id, "upgradeRoom: no content package, rejecting");
        return rejected(UpgradeReject::UnknownPhase { target: target_level.max(1) });
    };
    let expected = current_level.saturating_add(1);
    let max_level = room_max_level(package, room_id).or_internal("升级房间缺少等级配置")?;
    if target_level != expected || target_level > max_level {
        return rejected(UpgradeReject::InvalidTarget { target: target_level, expected });
    }
    let Some(phase) = room_phase(package, room_id, target_level) else {
        tracing::warn!(room = room_id, target = target_level, "upgradeRoom: unknown phase");
        return rejected(UpgradeReject::UnknownPhase { target: target_level });
    };
    let count = count_room_id(&slots, room_id, None);
    if let Some(reason) = phase.check(state, package, &slots, count, room_id, current_level)? {
        reason.warn(room_slot_id, room_id, Some(target_level));
        return rejected(reason.into());
    }

    phase.build_cost.pay(state, package, now)?;
    state.set_i64(&["building", "roomSlots", room_slot_id, "level"], target_level)?;
    state.set_i64(&["building", "roomSlots", room_slot_id, "state"], 1)?;
    set_finish_time(state, room_slot_id, now, &phase.build_cost)?;
    tracing::info!(
        slot = room_slot_id,
        room = room_id,
        from = current_level,
        to = target_level,
        "upgradeRoom: upgraded"
    );
    UpgradeOutcome::new(target_level, None)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompleteOutcome {
    pub completed: Vec<String>,
    pub event_building: i64,
}

fn construction_due(slot: ObjectRow<'_>, now: i64) -> bool {
    slot.get_i64("state") == Some(1)
        && slot.get_i64("completeConstructTime").is_some_and(|finish| finish <= now)
}

// PC 2.7.91 可能将施工等级加一后回传，实际等级以槽位的已付费记录为准。
pub fn complete_upgrade_room_targeted(
    state: &mut PlayerState,
    package: Option<&Package>,
    room_slot_id: &str,
    target_level: i64,
    now: i64,
) -> RuleResult<CompleteOutcome> {
    let unchanged = CompleteOutcome {
        completed: Vec::new(),
        event_building: state.get_i64_or_zero(&["event", "building"]),
    };
    let layout = room_slots(state);
    let slot = some_or!(layout.get(room_slot_id), return Ok(unchanged));
    let room_id = some_or!(slot.get_str("roomId").filter(|id| !id.is_empty()), return Ok(unchanged));
    let level = some_or!(slot.get_i64("level").filter(|n| *n > 0), return Ok(unchanged));
    if (target_level != level && Some(target_level) != level.checked_add(1)) || !construction_due(slot, now) {
        return Ok(unchanged);
    }
    state.set_i64(&["building", "roomSlots", room_slot_id, "state"], 2)?;
    touch_max_level(state, &room_id, level)?;
    if let Some(package) = package {
        write_manufacture_capacity(state, package, &room_id, room_slot_id, level)?;
        if room_id == "MEETING" && level == 1 {
            crate::clue::initialize_collection(state, package, room_slot_id, now)?;
        }
    }
    let event_building = crate::reset::next_daily_boundary(now);
    state.set_i64(&["event", "building"], event_building)?;
    tracing::info!(
        slot = room_slot_id, room = %room_id, target_level,
        event_building, "completeUpgradeRoom: completed target"
    );
    Ok(CompleteOutcome { completed: vec![room_slot_id.to_owned()], event_building })
}
