use super::layout::touch_max_level;
use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DegradeReject {
    UnknownRoomSlot,
    NoRoom,
    AtMinLevel,
    NotDegradable,
    SeatsOccupied,
    Dependency,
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
    if Some(level) != expected_level || level < 1 || slot.get_i64("state") != Some(2) {
        return rejected();
    }
    let room_id = some_or!(slot.get_str("roomId"), return rejected());
    let room_id = room_id.as_ref();
    let phase = some_or!(room_phase(package, room_id, level), return rejected());
    // 客户端拆除面板按当前阶段的 BuildCost.Items 列出建材，不返还 Labor 或清理费用。
    let rewards = phase.build_cost.items.into_iter().map(|item| {
        let ty = package.enum_name(dtnext_data::enums::ITEM_TYPE, item.ty)
            .or_internal("房间降级缺少返还材料类型")?;
        Ok(RewardBundle::new(item.id, item.count, ty))
    }).collect::<RuleResult<Vec<_>>>()?;
    let mut staged = state.fork();
    let applied = if level == 1 {
        demolition::demolish_player_room(&mut staged, package, now, &layout, room_slot_id, room_id)?
    } else {
        degrade_room(&mut staged, Some(package), room_slot_id)?.degraded
    };
    if !applied {
        return rejected();
    }
    touch_max_level(&mut staged, room_id, level)?;
    let payback = crate::grant_rewards(&mut staged, Some(package), now, &rewards)?;
    *state = staged;
    Ok((true, payback))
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
        let capacity = room_seat_count(package, room_id, target)?;
        if crate::room::occupied_seats(slot).any(|(seat, _)| seat >= capacity) {
            return rejected(level, DegradeReject::SeatsOccupied);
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
        if !layout::preserves_dependencies(&slots, package, room_slot_id, target)? {
            return rejected(level, DegradeReject::Dependency);
        }
    }
    state.set_i64(&["building", "roomSlots", room_slot_id, "level"], target)?;
    state.set_i64(&["building", "roomSlots", room_slot_id, "state"], 2)?;
    if let Some(package) = package {
        write_room_capacity(state, package, room_id, room_slot_id, target)?;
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
