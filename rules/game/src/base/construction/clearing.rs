use super::layout::layout_id;
use super::*;

#[derive(Debug)]
pub enum CleanRoomReject {
    MissingLayoutData,
    UnknownRoomSlot,
    AlreadyClean,
    FloorLocked,
    Unreachable,
    CannotAfford(BuildReject),
}

#[derive(Clone, Copy)]
struct SlotBounds {
    row: i64,
    col: i64,
    height: i64,
    width: i64,
    elevator: bool,
}

impl SlotBounds {
    fn for_slot(slot: &dtnext_data::Record<'_>) -> Option<Self> {
        let offset = slot.table("Offset")?;
        let size = slot.table("Size")?;
        Some(Self {
            row: offset.i64("Row")?,
            col: offset.i64("Col")?,
            height: size.i64("Row")?,
            width: size.i64("Col")?,
            elevator: matches!(slot.enum_value("Category")?, 8 | 128),
        })
    }

    fn touches(self, other: Self) -> bool {
        let row_end = self.row + self.height;
        let other_row_end = other.row + other.height;
        let col_end = self.col + self.width;
        let other_col_end = other.col + other.width;
        (self.row < other_row_end
            && other.row < row_end
            && (col_end == other.col || other_col_end == self.col))
            || (self.elevator
                && other.elevator
                && self.col == other.col
                && (row_end == other.row || other_row_end == self.row))
    }
}

fn clean_room_plan(
    state: &mut PlayerState,
    package: &Package,
    room_slot_id: &str,
    existing: &Slots,
) -> Result<(BuildCost, i64, Option<&'static str>), CleanRoomReject> {
    use CleanRoomReject::*;
    let root = package.root(BUILDING_TABLE).ok_or(MissingLayoutData)?;
    let layout = package
        .building_layout(&layout_id(state, package).ok_or(MissingLayoutData)?)
        .ok_or(MissingLayoutData)?;
    let slots = layout.list("Slots").ok_or(MissingLayoutData)?;
    let target = layout.dict_record("Slots", room_slot_id)
        .ok_or(UnknownRoomSlot)?;
    if existing.get(room_slot_id).is_some() {
        return Err(AlreadyClean);
    }
    let storey_id = target.str("StoreyId").ok_or(MissingLayoutData)?;
    // Native passage elevators may be attached directly to the control floor.
    // An explicitly empty storey is not the same as a missing authored floor.
    let floor_level = if storey_id.is_empty()
        && target.enum_name("Category", "enum__Torappu_BuildingData_RoomCategory") == Some("ELEVATOR")
    {
        None
    } else {
        Some(
            layout.dict_record("Storeys", storey_id)
                .and_then(|storey| storey.i64("UnlockControlLevel"))
                .ok_or(MissingLayoutData)?,
        )
    };
    let control_id = root.str("ControlSlotId").ok_or(MissingLayoutData)?;
    let level = existing.get(control_id).and_then(completed_level).unwrap_or_default();
    if floor_level.is_some_and(|required| level < required) {
        return Err(FloorLocked);
    }

    let bounds = SlotBounds::for_slot(&target).ok_or(MissingLayoutData)?;
    let cost_id = target.str("CleanCostId").ok_or(MissingLayoutData)?;
    let mut count = 0;
    let mut connected = Vec::new();
    let mut unvisited = Vec::new();
    for (id, slot) in key_values(Some(slots)) {
        if existing.get(id).is_none() {
            continue;
        }
        if slot.str("CleanCostId").ok_or(MissingLayoutData)? == cost_id {
            count += 1;
        }
        let adjacent = SlotBounds::for_slot(&slot).ok_or(MissingLayoutData)?;
        if id == control_id {
            connected.push(adjacent);
        } else {
            unvisited.push(adjacent);
        }
    }
    // 客户端从中枢出发，只沿已清理的槽位判断连通性。
    let mut i = 0;
    while let Some(&current) = connected.get(i) {
        if bounds.touches(current) {
            break;
        }
        unvisited.retain(|other| {
            if current.touches(*other) {
                connected.push(*other);
                false
            } else {
                true
            }
        });
        i += 1;
    }
    if i == connected.len() {
        return Err(Unreachable);
    }

    let cost = layout.dict_record("CleanCosts", cost_id).ok_or(MissingLayoutData)?;
    let tiers = cost.list("Number").ok_or(MissingLayoutData)?;
    let tier = tiers.records()
        .find(|tier| tier.i64("Key") == Some(count))
        .and_then(|tier| tier.table("Value"))
        .ok_or(MissingLayoutData)?;
    let items = build_cost_items(tier).ok_or(MissingLayoutData)?;
    Ok((
        BuildCost {
            items,
            time: 0,
            labor: target.i64("CostLabor").ok_or(MissingLayoutData)?,
        },
        target.i64("ProvideLabor").ok_or(MissingLayoutData)?.max(0),
        passage_room(target.enum_value("Category").ok_or(MissingLayoutData)?),
    ))
}

pub(super) fn passage_room(category: i64) -> Option<&'static str> {
    match category {
        8 | 128 => Some(ELEVATOR_ROOM),
        16 | 256 => Some(CORRIDOR_ROOM),
        _ => None,
    }
}

pub fn clean_room_slot(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    room_slot_id: &str,
) -> RuleResult<Option<CleanRoomReject>> {
    let package = some_or!(package, return Ok(Some(CleanRoomReject::MissingLayoutData)));
    let existing = room_slots(state);
    RuleError::reject_if(existing.is_empty(), "基建尚未解锁")?;
    let (cost, provided, passage) = match clean_room_plan(state, package, room_slot_id, &existing) {
        Ok(plan) => plan,
        Err(reject) => return Ok(Some(reject)),
    };
    let mut staged = state.fork();
    crate::accrue::accrue_building_outputs_to(&mut staged, Some(package), now)?;
    if let Some(shortage) = cost.first_shortage(&mut staged) {
        return Ok(Some(CleanRoomReject::CannotAfford(shortage.into())));
    }
    cost.pay(&mut staged, package, now)?;
    write_cleared_slot(&mut staged, room_slot_id, passage, i64::from(passage.is_some()))?;

    for field in ["value", "maxValue"] {
        let path = ["building", "status", "labor", field];
        let previous = staged.get_i64(&path).unwrap_or(0);
        staged.set_i64(&path, previous.saturating_add(provided))?;
    }
    crate::accrue::refresh_staffing(&mut staged, Some(package), now)?;
    *state = staged;
    Ok(None)
}

pub(super) fn write_cleared_slot(
    state: &mut PlayerState,
    slot: &str,
    room: Option<&str>,
    level: i64,
) -> RuleResult {
    state.set_i64(&["building", "roomSlots", slot, "state"], if room.is_some() { 2 } else { 0 })?;
    state.set_value(&["building", "roomSlots", slot, "roomId"], Value::from(room.unwrap_or("NONE")))?;
    state.set_i64(&["building", "roomSlots", slot, "level"], level)?;
    state.set_value(&["building", "roomSlots", slot, "charInstIds"], Value::Array(Vec::new()))?;
    state.set_i64(&["building", "roomSlots", slot, "completeConstructTime"], -1)?;
    if let Some(room) = room {
        state.set_if_missing(&["building", "rooms", room, slot], || serde_json::json!({}))?;
    }
    Ok(())
}
