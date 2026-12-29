use super::layout::touch_max_level;
use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DegradeReject {
    UnknownRoomSlot,
    NoRoom,
    AtMinLevel,
    NotDegradable,
    PowerShortage {
        balance: i64,
        old_electricity: i64,
        new_electricity: i64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DegradeOutcome {
    pub degraded: bool,
    pub reject: Option<DegradeReject>,
    pub level: i64,
}

fn seats_available_from(slot: ObjectRow<'_>, from: usize) -> bool {
    slot.get_value("charInstIds").unwrap_or_default().array_items().skip(from).all(|id| id.as_i64().is_some_and(|id| id <= 0))
}

pub fn degrade_room_with_refund(
    state: &mut PlayerState, package: Option<&Package>, now: i64,
    room_slot_id: &str, expected_level: Option<i64>,
) -> RuleResult<(bool, Vec<crate::RewardBundle>)> {
    let rejected = || Ok((false, Vec::new()));
    let package = some_or!(package, return rejected());
    let layout = room_slots(state);
    let slot = some_or!(layout.get(room_slot_id), return rejected());
    // 2.7.91 的 targetLevel 实际携带当前等级，用它拒绝过期或重复的降级请求。
    let level = some_or!(slot.get_i64("level"), return rejected());
    if Some(level) != expected_level || level <= 1 || slot.get_i64("state") != Some(2) {
        return rejected();
    }
    let room_id = some_or!(slot.get_str("roomId"), return rejected());
    let room_id = room_id.as_ref();
    let phase = some_or!(room_phase(package, room_id, level), return rejected());
    let capacity = crate::room::room_capacity(package, room_id, level - 1)
        .or_internal("房间降级缺少目标等级席位数")?;
    if !seats_available_from(slot, capacity.max(0) as usize) {
        return rejected();
    }
    let rewards = phase.build_cost.items.into_iter().map(|item| {
        let ty = package.enum_name(dtnext_data::enums::ITEM_TYPE, item.ty)
            .or_internal("房间降级缺少返还材料类型")?;
        Ok(RewardBundle::new(item.id, item.count, ty))
    }).collect::<RuleResult<Vec<_>>>()?;
    if !degrade_room(state, Some(package), room_slot_id)?.degraded {
        return rejected();
    }
    touch_max_level(state, room_id, level)?;
    Ok((true, crate::grant_rewards(state, Some(package), now, &rewards)?))
}

pub fn degrade_room(
    state: &mut PlayerState,
    package: Option<&Package>,
    room_slot_id: &str,
) -> RuleResult<DegradeOutcome> {
    let slots = room_slots(state);
    let rejected = |level, reason| Ok(DegradeOutcome { degraded: false, reject: Some(reason), level });
    let Some(slot) = slots.get(room_slot_id).filter(ObjectRow::is_object) else {
        tracing::warn!(slot = room_slot_id, "degradeRoom: unknown room slot");
        return rejected(0, DegradeReject::UnknownRoomSlot);
    };
    let room_id = slot.get_str("roomId").unwrap_or_default();
    let room_id = room_id.as_ref();
    let level = slot.get_i64("level").unwrap_or(1).max(1);
    if room_id.is_empty() {
        return rejected(level, DegradeReject::NoRoom);
    }
    if level <= 1 {
        return rejected(level, DegradeReject::AtMinLevel);
    }
    let target = level - 1;
    if let Some(package) = package {
        if !room_can_level_down(package, room_id).or_internal("缺少房间降级配置")? {
            tracing::warn!(slot = room_slot_id, room = room_id, "degradeRoom: not degradable");
            return rejected(level, DegradeReject::NotDegradable);
        }
        let old_electricity = electricity(package, room_id, level)?;
        let new_electricity = electricity(package, room_id, target)?;
        if new_electricity < old_electricity {
            if let Some(balance) = shortage_balance(&slots, package, old_electricity, new_electricity)? {
                let reason = DegradeReject::PowerShortage { balance, old_electricity, new_electricity };
                tracing::warn!(
                    slot = room_slot_id, room = room_id, balance, old_electricity, new_electricity,
                    "degradeRoom: power shortage"
                );
                return rejected(level, reason);
            }
        }
    }
    state.set_i64(&["building", "roomSlots", room_slot_id, "level"], target)?;
    state.set_i64(&["building", "roomSlots", room_slot_id, "state"], 2)?;
    if let Some(package) = package {
        write_manufacture_capacity(state, package, room_id, room_slot_id, target)?;
    }
    tracing::info!(
        slot = room_slot_id,
        room = room_id,
        from = level,
        to = target,
        "degradeRoom: degraded"
    );
    Ok(DegradeOutcome {
        degraded: true,
        reject: None,
        level: target,
    })
}

// 仅管理端可将空置的一级生产设施拆回已清理的槽位。
pub fn demolish_empty_room(
    state: &mut PlayerState,
    package: Option<&Package>,
    id: &str,
) -> RuleResult<bool> {
    let Some(package) = package else { return Ok(false); };
    let slots = room_slots(state);
    let Some(slot) = slots.get(id) else { return Ok(false); };
    let room = slot.get_str("roomId");
    let Some(room) = room.as_deref().filter(|room| super::super::inspection::REMOVABLE.contains(room)) else {
        return Ok(false);
    };
    if slot.get_i64("state") != Some(2) || slot.get_i64("level") != Some(1)
        || !seats_available_from(slot, 0)
        || !room_can_level_down(package, room).or_internal("缺少房间降级配置")?
        || !blueprint_allows(state, package, id, room)
    {
        return Ok(false);
    }
    let path = ["building", "rooms", room, id];
    let contents = state.get(&path).unwrap_or_default();
    if (room == "MANUFACTURE" && (
        super::super::manufacture::has_manufacture_reservation(state, id)
        || contents["remainSolutionCnt"].i64_or_zero() > 0
        || contents["outputSolutionCnt"].i64_or_zero() > 0
        || contents["formulaId"].as_str().is_some_and(|s| !s.is_empty())
    )) || (room == "TRADING" && (
        contents["stock"].as_array().is_some_and(|entries| !entries.is_empty())
        || contents.pointer("/next/processPoint").and_then(Value::as_f64).unwrap_or(0.0) > 0.0
    )) {
        return Ok(false);
    }
    let before = Layout::all(&slots);
    let after = Layout { excluded: Some(id), ..before };
    let before_power = power_balance(before, package)?;
    if power_balance(after, package)? < before_power.min(0) {
        return Ok(false);
    }
    // 拆除不能让其他房间原先已满足的解锁条件失效。
    for (_, slot) in after.entries() {
        let Some(kind) = slot.get_str("roomId") else { continue };
        let kind = kind.as_ref();
        // 电梯和走廊随地块清理启用，没有可建房间的数量解锁表。
        if matches!(kind, "" | "NONE" | ELEVATOR_ROOM | CORRIDOR_ROOM) {
            continue;
        }
        let phase = slot.get_i64("level").and_then(|level| room_phase(package, kind, level))
            .or_internal("拆除检查缺少房间阶段")?;
        let count = count_room_id(&slots, kind, None);
        if unlock_satisfied(before, package, &phase.unlock_cond_id, count)?
            && !unlock_satisfied(after, package, &phase.unlock_cond_id, count)?
        {
            return Ok(false);
        }
    }
    for (key, value) in [("state", 0), ("level", 0), ("completeConstructTime", -1)] {
        state.set_i64(&["building", "roomSlots", id, key], value)?;
    }
    state.set_value(&["building", "roomSlots", id, "roomId"], Value::from("NONE"))?;
    state.set_value(&["building", "roomSlots", id, "charInstIds"], Value::Array(Vec::new()))?;
    state.remove_value_with_delta(&path)?;
    Ok(true)
}
