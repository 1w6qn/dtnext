use super::*;

pub(in super::super) struct RoomFootprint {
    pub(super) category: i64,
    rows: i64,
    cols: i64,
}

impl RoomFootprint {
    pub(in super::super) fn read(record: Record<'_>) -> Option<Self> {
        let size = record.table("Size")?;
        Some(Self {
            category: record.i64("Category")?,
            rows: size.i64("Row")?,
            cols: size.i64("Col")?,
        })
    }

    pub(in super::super) fn for_room(package: &Package, room_id: &str) -> Option<Self> {
        Self::read(package.building_room(room_id)?)
    }

    fn accepts(&self, room: &Self) -> bool {
        matches!(self.category, 1 | 2 | 4 | 64)
            && self.category == room.category
            && (1..=self.rows).contains(&room.rows)
            && (1..=self.cols).contains(&room.cols)
    }

    pub(in super::super) fn allows(
        &self, slot: &str, room: &Self, kind: &str, meeting: &str,
    ) -> bool {
        // 会客室和其他功能房共用分类，但其专用大槽位不可挪作他用。
        (slot == meeting) == (kind == "MEETING") && self.accepts(room)
    }
}

/// 房型数量是上限；当前模板布局实际能容纳的宿舍可能更少。
pub(crate) fn maxed_dorm_capacity(package: &Package, layout: &str) -> Option<usize> {
    let room = package.building_room("DORMITORY")?;
    let limit = room.i64("MaxCount")?;
    let footprint = RoomFootprint::read(room)?;
    let slots = package.building_layout(layout)?.list("Slots")?;
    let mut matching = 0;
    for entry in slots.records() {
        let slot = entry.table("Value")?;
        if slot.i64("Category") == Some(footprint.category) && RoomFootprint::read(slot)?.accepts(&footprint) {
            matching += 1;
        }
    }
    Some(usize::try_from(limit).map_or(matching, |limit| matching.min(limit)))
}

pub(super) fn layout_id(state: &mut PlayerState, package: &Package) -> Option<String> {
    if let Some(id) = state.get_str(&["building", "layout"]).filter(|id| !id.is_empty()) {
        return Some(id);
    }
    let mut ids = package.keys(BUILDING_TABLE, "Layouts")?.into_iter();
    let id = ids.next()?;
    ids.next().is_none().then_some(id)
}

pub(super) fn blueprint_allows(state: &mut PlayerState, package: &Package, slot_id: &str, room_id: &str) -> bool {
    let layout_id = some_or!(layout_id(state, package), return false);
    let layout = some_or!(package.building_layout(&layout_id), return false);
    let meeting = some_or!(package.root(BUILDING_TABLE).and_then(|root| root.nonempty_str("MeetingSlotId")), return false);
    let slot = layout.dict_record("Slots", slot_id).and_then(RoomFootprint::read);
    slot.zip(RoomFootprint::for_room(package, room_id))
        .is_some_and(|(slot, room)| slot.allows(slot_id, &room, room_id, meeting))
}

#[derive(Clone, Copy)]
pub(super) struct Layout<'a> {
    slots: &'a Slots,
    reduced: Option<(&'a str, i64)>,
}

impl<'a> Layout<'a> {
    pub(super) fn all(slots: &'a Slots) -> Self {
        Self { slots, reduced: None }
    }

    pub(super) fn reduced(slots: &'a Slots, id: &'a str, target: i64) -> Self {
        Self { slots, reduced: Some((id, target)) }
    }

    fn placed_rooms(self) -> impl Iterator<Item = (std::borrow::Cow<'a, str>, ObjectRow<'a>, i64)> {
        self.slots.entries().filter_map(move |(id, slot)| {
            let room = slot.get_str("roomId")?;
            if matches!(room.as_ref(), "" | "NONE") {
                return None;
            }
            let level = match self.reduced {
                Some((key, 0)) if key == id => return None,
                Some((key, target)) if key == id => target,
                _ => slot.get_i64("level").unwrap_or(1),
            };
            Some((room, slot, level))
        })
    }
}

pub(super) fn occupied_count(slots: &Slots) -> i64 {
    Layout::all(slots).placed_rooms().count() as i64
}

// 电梯和走廊等房型以负数表示不限数量。
pub(super) fn room_max_count(package: &Package, room_id: &str) -> RuleResult<Option<i64>> {
    let max = package.building_room(room_id)
        .or_internal("内容包缺少房间配置")?
        .require_i64("MaxCount")?;
    Ok((max >= 0).then_some(max))
}

pub(super) fn count_room_id(slots: &Slots, room_id: &str, exclude: Option<&str>) -> i64 {
    slots.entries().filter(|(key, slot)| {
        exclude != Some(*key) && slot.get_str("roomId").as_deref() == Some(room_id)
    }).count() as i64
}

pub(super) fn power_balance(layout: Layout<'_>, package: &Package) -> RuleResult<i64> {
    layout.placed_rooms().map(|(room, _, level)| {
        electricity(package, &room, level.max(1))
    }).sum()
}

fn count_of_type(layout: Layout<'_>, ty: i64, need_level: i64) -> i64 {
    layout.placed_rooms()
        .filter(|(room, _, _)| room_type_flag(room.as_ref()).is_some_and(|flag| flag & ty != 0))
        .filter(|(_, slot, level)| {
            completed_slot_level(slot.get_i64_or_zero("state"), *level) >= need_level.max(1)
        })
        .count() as i64
}

// Number 按房间数匹配门槛。Type 是 RoomType 组合位掩码，例如 CONTROL#2 的 11902。
pub(super) fn unlock_satisfied(
    layout: Layout<'_>,
    package: &Package,
    cond_id: &str,
    room_count: i64,
) -> RuleResult<bool> {
    let cond = package.record(BUILDING_TABLE, ROOM_UNLOCK_CONDS_CONTAINER, cond_id)
        .or_internal("内容包缺少房间解锁条件")?;
    let numbers = cond.list("Number").or_internal("房间解锁条件缺少数量档位")?;
    let Some(entry) = numbers.find_by_i64("Key", room_count) else { return Ok(false) };
    let item = entry.table("Value").or_internal("房间解锁档位无效")?;
    let ty = item.enum_value("Type").or_internal("房间解锁条件缺少房间类型")?;
    Ok(count_of_type(layout, ty, item.require_i64("Level")?) >= item.require_i64("Count")?)
}

pub(super) fn preserves_dependencies(
    slots: &Slots, package: &Package, id: &str, target: i64,
) -> RuleResult<bool> {
    let before = Layout::all(slots);
    let after = Layout::reduced(slots, id, target);
    for (key, slot) in slots.entries() {
        let Some(kind) = slot.get_str("roomId") else { continue };
        let kind = kind.as_ref();
        if matches!(kind, "" | "NONE" | ELEVATOR_ROOM | CORRIDOR_ROOM) {
            continue;
        }
        let cond = slot.get_i64("level").and_then(|level| phase_record(package, kind, level))
            .and_then(|phase| phase.nonempty_str("UnlockCondId"))
            .or_internal("降级检查缺少房间解锁条件")?;
        let count = count_room_id(slots, kind, None);
        // 当前房间必须可以重建。其他房间仅检查本次变更会破坏的依赖。
        if key == id {
            if !unlock_satisfied(after, package, cond, count)? {
                return Ok(false);
            }
        } else {
            let remaining = if target == 0 { count_room_id(slots, kind, Some(id)) } else { count };
            if !unlock_satisfied(after, package, cond, remaining)?
                && unlock_satisfied(before, package, cond, count)?
            {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// 维护 `dnExt.building.maxLevelReached[roomId]`（曾达等级，降级不回退；旧存档惰性创建）。
pub(super) fn touch_max_level(state: &mut PlayerState, room_id: &str, level: i64) -> RuleResult {
    let path = ["building", "maxLevelReached", room_id];
    if ext_get_i64(state, &path).unwrap_or(0) < level {
        ext_set_i64(state, &path, level)?;
    }
    Ok(())
}
