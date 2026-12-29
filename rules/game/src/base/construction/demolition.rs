use super::*;

fn can_demolish(
    state: &mut PlayerState, package: &Package, slots: &Slots, id: &str, room: &str,
) -> RuleResult<bool> {
    if !room_can_level_down(package, room).or_internal("缺少房间降级配置")?
        || !blueprint_allows(state, package, id, room)
    {
        return Ok(false);
    }
    let balance = power_balance(Layout::all(slots), package)?;
    if power_balance(Layout::reduced(slots, id, 0), package)? < balance.min(0) {
        return Ok(false);
    }
    layout::preserves_dependencies(slots, package, id, 0)
}

fn clear_room(state: &mut PlayerState, id: &str, room: &str) -> RuleResult {
    clearing::write_cleared_slot(state, id, None, 0)?;
    state.remove_value_with_delta(&["building", "rooms", room, id])?;
    let fields: &[&str] = match room {
        "MANUFACTURE" => &["manufactureTime", "presetQueues"],
        "TRADING" => &["pendingTrade", "presetQueues"],
        "POWER" => &["presetQueues"],
        "DORMITORY" => &["dormEntryOrder", "dormSingleLock", "dormComfortBasis"],
        "PRIVATE" => &["dormComfortBasis"],
        _ => &[],
    };
    for field in fields {
        crate::ext::ext_remove(state, &["building", field, id])?;
    }
    Ok(())
}

fn has_manufacture_plan(state: &mut PlayerState, id: &str, contents: &Value) -> bool {
    crate::manufacture::has_manufacture_reservation(state, id)
        || contents["remainSolutionCnt"].i64_or_zero() > 0
        || contents["outputSolutionCnt"].i64_or_zero() > 0
        || contents["formulaId"].as_str().is_some_and(|s| !s.is_empty())
}

fn release_furniture(state: &mut PlayerState, solution: &Value) -> RuleResult {
    for id in crate::furniture::placed_ids(solution).filter(|id| !id.is_empty()) {
        let path = ["building", "furniture", id, "inUse"];
        if let Some(in_use) = state.get_i64(&path).filter(|&count| count > 0) {
            state.set_i64(&path, in_use - 1)?;
        }
    }
    Ok(())
}

pub(super) fn demolish_player_room(
    state: &mut PlayerState, package: &Package, now: i64, slots: &Slots, id: &str, room: &str,
) -> RuleResult<bool> {
    if !can_demolish(state, package, slots, id, room)? {
        return Ok(false);
    }
    let contents = state.get(&["building", "rooms", room, id]).unwrap_or_default();
    match room {
        "MANUFACTURE" if has_manufacture_plan(state, id, &contents) => {
            // 取消排产会同时结算成品、退回未消耗的预留原料并删除预留记录。
            let tables = crate::building_timeline::ProductionTables::load(package);
            let capacity = tables.input_capacity.or_internal("拆除制造站缺少排产上限")?;
            let canceled = crate::change_manufacture_solution(
                state, Some(package), &tables.formulas, id, "", 0, capacity, now,
            )?;
            if !canceled.accepted {
                return Ok(false);
            }
        }
        // 降级响应只返还建材，不能替玩家交付库存订单。
        "TRADING" if contents["stock"].array_items().next().is_some() => return Ok(false),
        "PRIVATE" => {
            crate::set_private_dorm_owner(state, id, Some(crate::housing::EMPTY_CHAR_INST))?;
        }
        _ => {}
    }
    if slots.get(id).is_some_and(|slot| crate::room::occupied_seats(slot).next().is_some())
        && crate::room::assign_char(state, Some(package), now, id, &[])?.reject.is_some()
    {
        return Ok(false);
    }
    release_furniture(state, &contents["diySolution"])?;
    clear_room(state, id, room)?;
    Ok(true)
}

// 管理端只允许拆空置生产设施，不执行玩家的收货和退款。
pub fn demolish_empty_room(
    state: &mut PlayerState, package: Option<&Package>, id: &str,
) -> RuleResult<bool> {
    let Some(package) = package else { return Ok(false) };
    let slots = room_slots(state);
    let Some(slot) = slots.get(id) else { return Ok(false) };
    let room = slot.get_str("roomId");
    let Some(room) = room.as_deref().filter(|room| crate::base_inspection::REMOVABLE.contains(room)) else {
        return Ok(false);
    };
    if slot.get_i64("state") != Some(2) || slot.get_i64("level") != Some(1)
        || crate::room::occupied_seats(slot).next().is_some()
        || !can_demolish(state, package, &slots, id, room)?
    {
        return Ok(false);
    }
    let contents = state.get(&["building", "rooms", room, id]).unwrap_or_default();
    if (room == "MANUFACTURE" && has_manufacture_plan(state, id, &contents)) || (room == "TRADING" && (
        contents["stock"].array_items().next().is_some()
        || contents.pointer("/next/processPoint").and_then(Value::as_f64).unwrap_or(0.0) > 0.0
    )) {
        return Ok(false);
    }
    clear_room(state, id, room)?;
    Ok(true)
}
