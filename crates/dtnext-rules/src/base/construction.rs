use dtnext_data::{Package, Record};
use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE};
use dtnext_state::PlayerState;
use serde_json::Value;

use crate::ext::{ext_get_i64, ext_set_i64};
use crate::RuleError;

/// 房间布局变更前按旧速率结算；拒绝操作不提交候选态。
pub fn apply_timed_change<T>(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    change: impl FnOnce(&mut PlayerState) -> Result<T, RuleError>,
    applied: impl FnOnce(&T) -> bool,
) -> Result<T, RuleError> {
    let (Some(package), Some(clock)) = (package, crate::accrue::building_clock(state)) else {
        return change(state);
    };
    let mut prepared = state.fork();
    crate::accrue::accrue_building_outputs_to(&mut prepared, Some(package), now)?;
    let outcome = change(&mut prepared)?;
    if applied(&outcome) {
        crate::accrue::refresh_staffing(&mut prepared, Some(package), now.max(clock))?;
        *state = prepared;
    }
    Ok(outcome)
}

pub use dtnext_rules_base::construction::*;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildCostItem {
    pub id: String,
    pub ty: i64,
    pub count: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildCost {
    pub items: Vec<BuildCostItem>,
    /// 建造耗时（秒）；官方数据常为 0，此时按 1 秒计时。
    pub time: i64,
    pub labor: i64,
}

impl BuildCost {
    fn materials(&self) -> impl Iterator<Item = (&str, bool, i64)> {
        self.items.iter().map(|item| (item.id.as_str(), item.ty == ITEM_TYPE_GOLD, item.count))
    }

    fn first_shortage(&self, state: &mut PlayerState) -> Option<(&str, i64, i64)> {
        if let Some(shortage) = dtnext_rules_core::item::first_shortage(state, self.materials()) {
            return Some(shortage);
        }
        if self.labor > 0 {
            let have = state.get_i64(&["building", "status", "labor", "value"]).unwrap_or(0);
            if have < self.labor {
                return Some(("labor", self.labor, have));
            }
        }
        None
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoomPhase {
    /// 相位电量：POWER 为正（发电），其余为负（耗电）。
    pub electricity: i64,
    pub unlock_cond_id: String,
    pub build_cost: BuildCost,
}

fn phase_record<'a>(package: &'a Package, room_id: &str, level: i64) -> Option<Record<'a>> {
    if level < 1 {
        return None;
    }
    let room = package.record(BUILDING_TABLE, ROOMS_CONTAINER, room_id)?;
    room.list("Phases")?.table((level - 1) as usize)
}

fn electricity(package: &Package, room_id: &str, level: i64) -> i64 {
    phase_record(package, room_id, level)
        .and_then(|phase| phase.i64("Electricity"))
        .unwrap_or(0)
}

pub fn room_phase(package: &Package, room_id: &str, level: i64) -> Option<RoomPhase> {
    let phase = phase_record(package, room_id, level)?;
    let build_cost = match phase.table("BuildCost") {
        Some(cost) => BuildCost {
            items: cost.records("Items").map(|item| BuildCostItem {
                id: item.str("Id").unwrap_or_default().to_owned(),
                ty: item.i64("Type").unwrap_or(0),
                count: item.i64("Count").unwrap_or(0),
            }).collect(),
            time: cost.i64("Time").unwrap_or(0),
            labor: cost.i64("Labor").unwrap_or(0),
        },
        None => BuildCost::default(),
    };
    Some(RoomPhase {
        electricity: phase.i64("Electricity").unwrap_or(0),
        unlock_cond_id: phase.str("UnlockCondId").unwrap_or_default().to_string(),
        build_cost,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuildReject {
    SlotNotEmpty,
    InvalidBlueprint,
    UnknownRoomSlot,
    UnknownRoom,
    UnlockUnsatisfied { cond_id: String },
    CannotAfford { id: String, need: i64, have: i64 },
    PowerShortage {
        balance: i64,
        old_electricity: i64,
        new_electricity: i64,
    },
    RoomLimit { max: i64 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildRoomOutcome {
    pub built: bool,
    pub reject: Option<BuildReject>,
    pub room_count: i64,
}

pub fn build_room(
    state: &mut PlayerState,
    package: Option<&Package>,
    room_slot_id: &str,
    room_id: &str,
    now: i64,
) -> Result<BuildRoomOutcome, RuleError> {
    let slots = slots(state);
    let room_count_before = occupied_count(&slots);
    let rejected = |reason| Ok(BuildRoomOutcome {
        built: false,
        reject: Some(reason),
        room_count: room_count_before,
    });
    let Some(slot) = slots.get(room_slot_id).and_then(Value::as_object) else {
        tracing::warn!(slot = room_slot_id, "buildRoom: unknown room slot");
        return rejected(BuildReject::UnknownRoomSlot);
    };
    let old_room_id = slot.get("roomId").and_then(Value::as_str).unwrap_or_default();
    let old_level = slot.get("level").and_then(Value::as_i64).unwrap_or(1);

    let Some(package) = package else {
        tracing::warn!(room = room_id, "buildRoom: no content package, rejecting");
        return rejected(BuildReject::UnknownRoom);
    };
    let Some(phase) = room_phase(package, room_id, 1) else {
        tracing::warn!(room = room_id, "buildRoom: unknown room type");
        return rejected(BuildReject::UnknownRoom);
    };

    if slot["state"].as_i64() != Some(0) || !matches!(old_room_id, "" | "NONE") {
        return rejected(BuildReject::SlotNotEmpty);
    }
    if !blueprint_allows(state, package, room_slot_id, room_id) {
        return rejected(BuildReject::InvalidBlueprint);
    }

    let existing = count_room_id(&slots, room_id, Some(room_slot_id));
    if let Some(max) = room_max_count(package, room_id) {
        if existing >= max {
            tracing::warn!(
                slot = room_slot_id,
                room = room_id,
                existing,
                max,
                "buildRoom: room type count limit reached"
            );
            return rejected(BuildReject::RoomLimit { max });
        }
    }

    if !unlock_satisfied(&slots, package, &phase.unlock_cond_id, existing + 1) {
        tracing::warn!(
            slot = room_slot_id,
            room = room_id,
            cond = %phase.unlock_cond_id,
            "buildRoom: unlock condition not satisfied"
        );
        return rejected(BuildReject::UnlockUnsatisfied { cond_id: phase.unlock_cond_id });
    }

    if let Some((id, need, have)) = phase.build_cost.first_shortage(state) {
        tracing::warn!(
            slot = room_slot_id,
            room = room_id,
            id, need, have,
            "buildRoom: cannot afford"
        );
        return rejected(BuildReject::CannotAfford { id: id.to_owned(), need, have });
    }

    let old_electricity = if old_room_id.is_empty() {
        0
    } else {
        electricity(package, old_room_id, old_level)
    };
    let new_electricity = phase.electricity;
    let balance = power_balance(&slots, package);
    if balance - old_electricity + new_electricity < 0 {
        tracing::warn!(
            slot = room_slot_id,
            room = room_id,
            balance,
            old_electricity,
            new_electricity,
            "buildRoom: power shortage"
        );
        return rejected(BuildReject::PowerShortage { balance, old_electricity, new_electricity });
    }

    apply_cost(state, package, now, &phase.build_cost)?;
    state.set_i64(&["building", "roomSlots", room_slot_id, "state"], 1)?;
    state.set_value(
        &["building", "roomSlots", room_slot_id, "roomId"],
        Value::String(room_id.to_string()),
    )?;
    state.set_i64(&["building", "roomSlots", room_slot_id, "level"], 1)?;
    let timer = now.saturating_add(phase.build_cost.time.max(1));
    state.set_i64(
        &[
            "building",
            "roomSlots",
            room_slot_id,
            "completeConstructTime",
        ],
        timer,
    )?;
    // 不把导入档中遗留的旧设施队列当成本次新建的设施状态。
    let room = ["building", "rooms", room_id, room_slot_id];
    if let Some(fields) = state.object_keys(&room) {
        for field in fields {
            if field != "state" {
                state.remove_value_with_delta(&["building", "rooms", room_id, room_slot_id, &field])?;
            }
        }
        state.set_i64(&["building", "rooms", room_id, room_slot_id, "state"], 1)?;
    }
    ensure_room_object(state, room_id, room_slot_id)?;
    write_manufacture_capacity(state, package, room_id, room_slot_id, 1)?;

    let room_count = room_count_before + 1;
    tracing::info!(
        slot = room_slot_id,
        room = room_id,
        timer,
        room_count,
        "buildRoom: built"
    );
    Ok(BuildRoomOutcome {
        built: true,
        reject: None,
        room_count,
    })
}

pub(super) struct RoomFootprint {
    category: i64,
    rows: i64,
    cols: i64,
}

impl RoomFootprint {
    pub(super) fn read(record: Record<'_>) -> Option<Self> {
        let size = record.table("Size")?;
        Some(Self {
            category: record.i64("Category")?,
            rows: size.i64("Row")?,
            cols: size.i64("Col")?,
        })
    }

    pub(super) fn for_room(package: &Package, room_id: &str) -> Option<Self> {
        Self::read(package.record(BUILDING_TABLE, ROOMS_CONTAINER, room_id)?)
    }

    pub(super) fn accepts(&self, room: &Self) -> bool {
        matches!(self.category, 1 | 2 | 4 | 64)
            && self.category == room.category
            && (1..=self.rows).contains(&room.rows)
            && (1..=self.cols).contains(&room.cols)
    }
}

fn layout_id(state: &mut PlayerState) -> String {
    state.get_str(&["building", "layout"]).unwrap_or_else(|| "v0".into())
}

fn blueprint_allows(state: &mut PlayerState, package: &Package, slot_id: &str, room_id: &str) -> bool {
    let Some(layout) = package.record(BUILDING_TABLE, "Layouts", &layout_id(state)) else {
        return false;
    };
    let slot = layout.records("Slots")
        .filter_map(|entry| entry.table("Value"))
        .find(|slot| slot.str("Id") == Some(slot_id))
        .and_then(RoomFootprint::read);
    slot.zip(RoomFootprint::for_room(package, room_id))
        .is_some_and(|(slot, room)| slot.accepts(&room))
}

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
            row: offset.i64("Row").unwrap_or(0),
            col: offset.i64("Col").unwrap_or(0),
            height: size.i64("Row")?,
            width: size.i64("Col")?,
            elevator: matches!(slot.i64("Category"), Some(8 | 128)),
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
    existing: &serde_json::Map<String, Value>,
) -> Result<(BuildCost, i64, Option<&'static str>), CleanRoomReject> {
    use CleanRoomReject::*;
    let root = package
        .root_record(BUILDING_TABLE, "clz_Torappu_BuildingData")
        .ok_or(MissingLayoutData)?;
    let layout = package
        .record(BUILDING_TABLE, "Layouts", &layout_id(state))
        .ok_or(MissingLayoutData)?;
    let slots = layout.list("Slots").ok_or(MissingLayoutData)?;
    let entries = slots.records().filter_map(|entry| entry.table("Value"));
    let target = entries.clone()
        .find(|slot| slot.str("Id") == Some(room_slot_id))
        .ok_or(UnknownRoomSlot)?;
    if existing.contains_key(room_slot_id) {
        return Err(AlreadyClean);
    }
    let storey_id = target.str("StoreyId").ok_or(MissingLayoutData)?;
    let storeys = layout.list("Storeys").ok_or(MissingLayoutData)?;
    // Native passage elevators may be attached directly to the control floor.
    // An explicitly empty storey is not the same as a missing authored floor.
    let floor_level = if storey_id.is_empty()
        && target.i64("Category").and_then(|category| {
            package.enum_name("enum__Torappu_BuildingData_RoomCategory", category)
        }) == Some("ELEVATOR")
    {
        None
    } else {
        Some(
            storeys.records()
                .filter_map(|entry| entry.table("Value"))
                .find(|storey| storey.str("Id") == Some(storey_id))
                .and_then(|storey| storey.i64("UnlockControlLevel"))
                .ok_or(MissingLayoutData)?,
        )
    };
    let control_id = root.str("ControlSlotId").ok_or(MissingLayoutData)?;
    let level = existing.get(control_id).map_or(0, |slot| {
        completed_slot_level(slot["state"].as_i64().unwrap_or(0), slot["level"].as_i64().unwrap_or(0))
    });
    if floor_level.is_some_and(|required| level < required) {
        return Err(FloorLocked);
    }

    let bounds = SlotBounds::for_slot(&target).ok_or(MissingLayoutData)?;
    let cost_id = target.str("CleanCostId").ok_or(MissingLayoutData)?;
    let mut count = 0;
    let mut connected = Vec::new();
    let mut unvisited = Vec::new();
    for slot in entries {
        let Some(id) = slot.str("Id").filter(|id| existing.contains_key(*id)) else {
            continue;
        };
        if slot.str("CleanCostId") == Some(cost_id) {
            count += 1;
        }
        if let Some(adjacent) = SlotBounds::for_slot(&slot) {
            if id == control_id {
                connected.push(adjacent);
            } else {
                unvisited.push(adjacent);
            }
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

    let costs = layout.list("CleanCosts").ok_or(MissingLayoutData)?;
    let cost = costs.records()
        .filter_map(|entry| entry.table("Value"))
        .find(|cost| cost.str("Id") == Some(cost_id))
        .ok_or(MissingLayoutData)?;
    let tiers = cost.list("Number").ok_or(MissingLayoutData)?;
    let tier = tiers.records()
        .find(|tier| tier.i64("Key").unwrap_or(0) == count)
        .and_then(|tier| tier.table("Value"))
        .ok_or(MissingLayoutData)?;
    let mut items = Vec::new();
    if let Some(list) = tier.list("Items") {
        for i in 0..list.len() {
            let item = list.table(i).ok_or(MissingLayoutData)?;
            items.push(BuildCostItem {
                id: item.str("Id").ok_or(MissingLayoutData)?.into(),
                ty: item.i64("Type").ok_or(MissingLayoutData)?,
                count: item.i64("Count").ok_or(MissingLayoutData)?,
            });
        }
    }
    Ok((
        BuildCost {
            items,
            time: 0,
            labor: target.i64("CostLabor").unwrap_or(0),
        },
        target.i64("ProvideLabor").unwrap_or(0).max(0),
        passage_room(target.i64("Category")),
    ))
}

fn passage_room(category: Option<i64>) -> Option<&'static str> {
    match category {
        Some(8 | 128) => Some(ELEVATOR_ROOM),
        Some(16 | 256) => Some(CORRIDOR_ROOM),
        _ => None,
    }
}

pub fn clean_room_slot(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    room_slot_id: &str,
) -> Result<Option<CleanRoomReject>, RuleError> {
    let Some(package) = package else {
        return Ok(Some(CleanRoomReject::MissingLayoutData));
    };
    let existing = slots(state);
    let (cost, provided, passage) = match clean_room_plan(state, package, room_slot_id, &existing) {
        Ok(plan) => plan,
        Err(reject) => return Ok(Some(reject)),
    };
    let mut staged = state.fork();
    crate::accrue::accrue_building_outputs_to(&mut staged, Some(package), now)?;
    if let Some((id, need, have)) = cost.first_shortage(&mut staged) {
        return Ok(Some(CleanRoomReject::CannotAfford(BuildReject::CannotAfford {
            id: id.to_owned(), need, have,
        })));
    }
    apply_cost(&mut staged, package, now, &cost)?;

    write_cleared_slot(&mut staged, room_slot_id, passage, i64::from(passage.is_some()))?;

    for field in ["value", "maxValue"] {
        let path = ["building", "status", "labor", field];
        let previous = staged.get_i64(&path).unwrap_or(0);
        staged.set_i64(&path, previous.saturating_add(provided))?;
    }
    *state = staged;
    Ok(None)
}

fn write_cleared_slot(
    state: &mut PlayerState,
    slot: &str,
    room: Option<&str>,
    level: i64,
) -> Result<(), RuleError> {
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

const FIRST_BASE_RULE_DATA: &str = "building-first-unlock";
const FIRST_BASE_RULE_BUNDLED: &[u8] =
    include_bytes!("../../../../data/rule-data/building-first-unlock.json");
const FIRST_CONTROL_LEVEL: u8 = 1;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FirstBaseRule {
    content_hash: String,
    stage_id: String,
    default_layout: String,
    initial_level: std::num::NonZeroU8,
    sources: Vec<String>,
}

fn control_slot_id(package: &Package) -> Option<&str> {
    package.root_record(BUILDING_TABLE, "clz_Torappu_BuildingData")?
        .str("ControlSlotId")
        .filter(|id| !id.is_empty())
}

fn layout_has_unique_control(package: &Package, layout: &str, control: &str) -> bool {
    let Some(slots) = package.record(BUILDING_TABLE, "Layouts", layout)
        .filter(|row| row.str("Id") == Some(layout))
        .and_then(|row| row.list("Slots"))
    else {
        return false;
    };
    slots.records()
        .filter(|row| {
            row.str("Key") == Some(control)
                && row.table("Value").and_then(|slot| slot.str("Id")) == Some(control)
        })
        .take(2).count() == 1
}

fn first_base_rule(package: &Package) -> std::sync::Arc<Result<Option<FirstBaseRule>, RuleError>> {
    package.cached_projection(|| {
        let bytes = package.rule_data(FIRST_BASE_RULE_DATA).unwrap_or(FIRST_BASE_RULE_BUNDLED);
        let rule: FirstBaseRule = dtnext_json::from_slice(bytes)
            .map_err(|error| RuleError::internal(format!("invalid building-first-unlock: {error}")))?;
        if rule.content_hash.len() != 64
            || !rule.content_hash.bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            || rule.stage_id.trim().is_empty()
            || rule.default_layout.trim().is_empty()
            || rule.initial_level.get() != FIRST_CONTROL_LEVEL
            || !rule.sources.iter().any(|source| !source.trim().is_empty())
        {
            return Err(RuleError::internal(
                "building-first-unlock requires a canonical package hash, stage, layout, first phase and source",
            ));
        }
        if rule.content_hash != package.content_hash {
            return Ok(None);
        }
        let native_stage = package
            .record(STAGE_TABLE, STAGES_CONTAINER, &rule.stage_id)
            .is_some_and(|stage| {
                stage.pos() != 0
                    && stage.str("StageId") == Some(rule.stage_id.as_str())
                    && !stage.bool("IsStoryOnly").unwrap_or_default()
                    && package.enum_name("enum__Torappu_StageType", stage.i64("StageType").unwrap_or_default())
                        == Some("MAIN")
            });
        let first_phase = room_phase(package, "CONTROL", i64::from(rule.initial_level.get()));
        if !native_stage || first_phase.is_none()
            || !control_slot_id(package)
                .is_some_and(|slot| layout_has_unique_control(package, &rule.default_layout, slot))
        {
            return Err(RuleError::internal(
                "building-first-unlock does not match the native stage or control-room layout",
            ));
        }
        Ok(Some(rule))
    })
}

/// Validate and cache the startup policy before a first clear can consume its trigger.
pub fn validate_first_base_rule(package: &Package) -> Result<(), RuleError> {
    first_base_rule(package).as_ref().as_ref().map(|_| ()).map_err(Clone::clone)
}

pub(crate) fn initialize_first_base(
    state: &mut PlayerState, package: &Package, stage_id: &str, now: i64,
) -> Result<(), RuleError> {
    let policy = first_base_rule(package);
    let Some(rule) = policy.as_ref().as_ref().map_err(Clone::clone)? else {
        return Ok(());
    };
    if rule.stage_id != stage_id
        || !crate::onboarding_phase::started(state)
        || state.object_len(&["building", "roomSlots"]) != Some(0)
        || !state.object_rows(&["building", "rooms"])
            .is_some_and(|mut rooms| rooms.all(|(_, room)| room.field_count() == Some(0)))
    {
        return Ok(());
    }
    let Some(control) = control_slot_id(package) else {
        return Ok(());
    };
    let configured_layout = state.get(&["building", "layout"]);
    let layout = match configured_layout.as_ref() {
        None => rule.default_layout.as_str(),
        Some(Value::String(layout)) if !layout.trim().is_empty() => layout.as_str(),
        _ => return Ok(()),
    };
    if layout != rule.default_layout && !layout_has_unique_control(package, layout, control) {
        return Ok(());
    }
    let level = i64::from(rule.initial_level.get());
    write_cleared_slot(state, control, Some("CONTROL"), level)?;
    if now > 0 && !state.contains(&["building", "status", "labor"]) {
        // 只建立恢复锚，避免给导入档额外补充无人机。
        state.set_value(
            &["building", "status", "labor"],
            serde_json::json!({"lastUpdateTime": now, "processPoint": 0}),
        )?;
    }
    touch_max_level(state, "CONTROL", level)
}

pub(crate) fn seed_maxed_slots(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let Some(root) = package.root_record(BUILDING_TABLE, "clz_Torappu_BuildingData") else {
        return Ok(());
    };
    let Some(control) = root.str("ControlSlotId") else {
        return Ok(());
    };
    let layout = layout_id(state);
    let Some(slots) = package.record(BUILDING_TABLE, "Layouts", &layout)
        .and_then(|row| row.list("Slots"))
    else {
        return Ok(());
    };
    let rows = slots.records().filter_map(|entry| entry.table("Value"));
    let max_control = room_max_level(package, "CONTROL");
    if max_control <= 0 || !rows.clone().any(|slot| slot.str("Id") == Some(control)) {
        return Ok(());
    }
    if state.object_len(&["building", "roomSlots"]) != Some(0)
        || state.contains(&["building", "status", "labor"])
    {
        return Err(RuleError::internal("满配基建只能用于全新模板"));
    }
    state.set_value(&["building", "layout"], Value::String(layout))?;
    let mut capacity = root.i64("InitMaxLabor").unwrap_or(0).max(0);
    for slot in rows {
        let Some(id) = slot.str("Id").filter(|id| !id.is_empty()) else {
            continue;
        };
        if id == control {
            write_cleared_slot(state, id, Some("CONTROL"), max_control)?;
            touch_max_level(state, "CONTROL", max_control)?;
        } else {
            let passage = passage_room(slot.i64("Category"));
            write_cleared_slot(state, id, passage, i64::from(passage.is_some()))?;
            capacity = capacity.saturating_add(slot.i64("ProvideLabor").unwrap_or(0).max(0));
        }
    }
    state.set_value(&["building", "status", "labor"], serde_json::json!({
        "value":capacity,"maxValue":capacity,"lastUpdateTime":now,"buffSpeed":0,"processPoint":0.0,
    }))?;
    Ok(())
}

pub(crate) fn build_new_maxed_base(
    state: &mut PlayerState, package: &Package, now: i64,
) -> Result<(), RuleError> {
    let Some(root) = package.root_record(BUILDING_TABLE, "clz_Torappu_BuildingData") else {
        return Ok(());
    };
    let Some(meeting) = root.str("MeetingSlotId") else {
        return Err(RuleError::internal("满配基建缺少会客室布局锚点"));
    };
    let plan = plan_maxed_base_layout(state, package, meeting)?;

    // 仅新建模板可模拟跨日恢复无人机，建材仍需实际扣除。
    let labor = ["building", "status", "labor", "value"];
    let max_labor = state.get_i64(&["building", "status", "labor", "maxValue"]).unwrap_or(0);
    for (room, slot) in plan {
        for level in 1..=room_max_level(package, room) {
            let phase = room_phase(package, room, level)
                .ok_or_else(|| RuleError::internal(format!("满配基建缺少房间阶段：{room} {level}")))?;
            state.set_i64(&labor, max_labor)?;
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
    state.set_i64(&labor, max_labor)?;
    Ok(())
}

fn plan_maxed_base_layout(
    state: &mut PlayerState,
    package: &Package,
    meeting: &str,
) -> Result<Vec<(&'static str, String)>, RuleError> {
    let mut empty: Vec<_> = slots(state).into_iter().filter_map(|(id, slot)| {
        (slot["state"].as_i64() == Some(0) && slot["roomId"].as_str() == Some("NONE"))
            .then_some(id)
    }).collect();
    let layout = package.record(BUILDING_TABLE, "Layouts", &layout_id(state))
        .and_then(|layout| layout.list("Slots"))
        .ok_or_else(|| RuleError::internal("满配基建缺少原生房间布局"))?;
    let mut footprints = std::collections::BTreeMap::new();
    let mut order = std::collections::BTreeMap::new();
    for (i, slot) in layout.records().filter_map(|entry| entry.table("Value")).enumerate() {
        let Some(id) = slot.str("Id") else { continue };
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
    let cap = |room: &str| room_max_count(package, room)
        .and_then(|count| usize::try_from(count).ok()).unwrap_or(usize::MAX);
    let mut plan = Vec::<(&str, String)>::new();
    for id in take("POWER", cap("POWER")) { plan.push(("POWER", id)); }
    // 制造站和贸易站共用槽位，交替安排后才能建造依赖它们的设施。
    let (mut manufacture, mut trading) = (0, 0);
    loop {
        let mut added = false;
        for (room, count) in [("MANUFACTURE", &mut manufacture), ("TRADING", &mut trading)] {
            if *count >= cap(room) { continue; }
            if let Some(id) = take(room, 1).pop() {
                plan.push((room, id));
                *count += 1;
                added = true;
            }
        }
        if !added { break; }
    }
    for room in ["WORKSHOP", "MEETING", "HIRE", "TRAINING", "RECYCLE", "DORMITORY", "PRIVATE"] {
        let entries = take(room, cap(room));
        if entries.is_empty() && room_max_level(package, room) > 0 {
            return Err(RuleError::internal(format!("满配基建无可用蓝图：{room}")));
        }
        for id in entries { plan.push((room, id)); }
    }
    Ok(plan)
}

fn slots(state: &mut PlayerState) -> serde_json::Map<String, Value> {
    match state.get(&["building", "roomSlots"]) {
        Some(Value::Object(slots)) => slots,
        _ => Default::default(),
    }
}

fn occupied_count(slots: &serde_json::Map<String, Value>) -> i64 {
    slots
        .values()
        .filter(|slot| {
            slot.get("roomId")
                .and_then(Value::as_str)
                .is_some_and(|room_id| !room_id.is_empty() && room_id != "NONE")
        })
        .count() as i64
}

// 电梯和走廊等房型以负数表示不限数量。
fn room_max_count(package: &Package, room_id: &str) -> Option<i64> {
    let max = package
        .record(BUILDING_TABLE, ROOMS_CONTAINER, room_id)?
        .i64("MaxCount")?;
    (max > 0).then_some(max)
}

fn count_room_id(
    slots: &serde_json::Map<String, Value>,
    room_id: &str,
    exclude: Option<&str>,
) -> i64 {
    slots
        .iter()
        .filter(|(slot_id, slot)| {
            if exclude.is_some_and(|skip| skip == slot_id.as_str()) {
                return false;
            }
            slot.get("roomId").and_then(Value::as_str) == Some(room_id)
        })
        .count() as i64
}

fn power_balance(slots: &serde_json::Map<String, Value>, package: &Package) -> i64 {
    let mut balance = 0;
    for slot in slots.values() {
        let Some(room_id) = slot.get("roomId").and_then(Value::as_str) else {
            continue;
        };
        if room_id.is_empty() {
            continue;
        }
        let level = slot.get("level").and_then(Value::as_i64).unwrap_or(1);
        balance += electricity(package, room_id, level.max(1));
    }
    balance
}

fn count_of_type(slots: &serde_json::Map<String, Value>, ty: i64, need_level: i64) -> i64 {
    let mut count = 0;
    for slot in slots.values() {
        let Some(room_id) = slot.get("roomId").and_then(Value::as_str) else {
            continue;
        };
        if room_id.is_empty() {
            continue;
        }
        let Some(flag) = room_type_flag(room_id) else {
            continue;
        };
        if flag & ty == 0 {
            continue;
        }
        let level = slot.get("level").and_then(Value::as_i64).unwrap_or(1);
        let level = completed_slot_level(slot["state"].as_i64().unwrap_or_default(), level);
        if level < 1 {
            continue;
        }
        if level >= need_level {
            count += 1;
        }
    }
    count
}

// Number 按房间数匹配门槛。Type 是 RoomType 组合位掩码，例如 CONTROL#2 的 11902。
fn unlock_satisfied(
    slots: &serde_json::Map<String, Value>,
    package: &Package,
    cond_id: &str,
    room_count: i64,
) -> bool {
    if cond_id.is_empty() {
        return true;
    }
    let Some(cond) = package.record(BUILDING_TABLE, ROOM_UNLOCK_CONDS_CONTAINER, cond_id) else {
        return true;
    };
    let Some(numbers) = cond.list("Number") else {
        return true;
    };
    for index in 0..numbers.len() {
        let Some(entry) = numbers.table(index) else {
            continue;
        };
        if entry.i64("Key") != Some(room_count) {
            continue;
        }
        let Some(item) = entry.table("Value") else {
            continue;
        };
        let room_type_mask = item.i64("Type").unwrap_or(0);
        let need_level = item.i64("Level").unwrap_or(0);
        let need_count = item.i64("Count").unwrap_or(0);
        return count_of_type(slots, room_type_mask, need_level) >= need_count;
    }
    false
}

fn apply_cost(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    cost: &BuildCost,
) -> Result<(), RuleError> {
    dtnext_rules_core::item::pay_materials(state, Some((package, now)), cost.materials())?;
    if cost.labor > 0 {
        let labor = state
            .get_i64(&["building", "status", "labor", "value"])
            .unwrap_or(0);
        state.set_i64(
            &["building", "status", "labor", "value"],
            (labor - cost.labor).max(0),
        )?;
    }
    Ok(())
}

/// 维护 `dnExt.building.maxLevelReached[roomId]`（曾达等级，降级不回退；旧存档惰性创建）。
fn touch_max_level(state: &mut PlayerState, room_id: &str, level: i64) -> Result<(), RuleError> {
    let path = ["building", "maxLevelReached", room_id];
    if ext_get_i64(state, &path).unwrap_or(0) < level {
        ext_set_i64(state, &path, level)?;
    }
    Ok(())
}

fn empty_training_runtime() -> Value {
    serde_json::json!({
        "state": 1,
        "trainer": {"charInstId": -1, "state": 0},
        "trainee": {"charInstId": -1, "processPoint": -1, "speed": 1, "state": 0, "targetSkill": -1},
        "buff": {"speed": 0, "reduceTimeBd": {"activated": false, "cnt": 0}}
    })
}

pub fn repair_empty_training_room(state: &mut PlayerState) -> Result<bool, RuleError> {
    let layout = slots(state);
    let mut matches = layout.iter().filter(|(_, room)| room["roomId"] == "TRAINING");
    let Some((slot, row)) = matches.next() else { return Ok(false) };
    if matches.next().is_some() || row["state"] != 2
        || !row["level"].as_i64().is_some_and(|level| level > 0)
        || !row["charInstIds"].as_array().is_some_and(|ids| ids.iter().all(|id| id.as_i64() == Some(-1)))
    {
        return Ok(false);
    }
    let path = ["building", "rooms", "TRAINING", slot.as_str()];
    let Some(Value::Object(mut runtime)) = state.get(&path) else { return Ok(false) };
    if runtime.get("state").and_then(Value::as_i64) != Some(1)
        || runtime.keys().any(|key| !matches!(key.as_str(), "state" | "trainer" | "trainee" | "buff"))
    {
        return Ok(false);
    }
    let template = empty_training_runtime();
    for key in ["trainer", "trainee"] {
        if runtime.get(key).is_some_and(|present| present != &template[key]) {
            return Ok(false);
        }
    }
    if let Some(buff) = runtime.get("buff") {
        let Some(buff) = buff.as_object() else { return Ok(false) };
        if buff.get("speed").and_then(Value::as_f64) != Some(0.0)
            || buff.keys().any(|key| !matches!(key.as_str(), "speed" | "reduceTimeBd"))
            || buff.get("reduceTimeBd").is_some_and(|present| present != &template["buff"]["reduceTimeBd"])
        {
            return Ok(false);
        }
    }
    for key in ["trainer", "trainee", "buff"] {
        runtime.entry(key).or_insert_with(|| template[key].clone());
    }
    runtime.get_mut("buff").and_then(Value::as_object_mut)
        .expect("neutral training buff").entry("reduceTimeBd")
        .or_insert_with(|| template["buff"]["reduceTimeBd"].clone());
    Ok(state.set_value(&path, Value::Object(runtime))?)
}

fn ensure_room_object(
    state: &mut PlayerState,
    room_id: &str,
    room_slot_id: &str,
) -> Result<(), RuleError> {
    let path = ["building", "rooms", room_id, room_slot_id];
    if matches!(room_id, "TRAINING" | "TRADING") {
        if state.get(&path).is_none_or(|previous| previous == serde_json::json!({"state": 1})) {
            let runtime = if room_id == "TRAINING" {
                empty_training_runtime()
            } else {
                serde_json::json!({"state": 1, "strategy": "O_GOLD"})
            };
            state.set_value(&path, runtime)?;
        }
    } else if !state.contains(&path) {
        state.set_i64(&["building", "rooms", room_id, room_slot_id, "state"], 1)?;
    }
    Ok(())
}

// 只有制造站读取基础容量，旧档缺少房型容器时不补建。
fn write_manufacture_capacity(
    state: &mut PlayerState,
    package: &Package,
    room_id: &str,
    room_slot_id: &str,
    level: i64,
) -> Result<(), RuleError> {
    if room_id != "MANUFACTURE" || !state.contains(&["building", "rooms", "MANUFACTURE"]) {
        return Ok(());
    }
    let Some(capacity) = crate::manufacture::manufact_capacity(package, level) else {
        return Ok(());
    };
    state.set_i64(&["building", "rooms", "MANUFACTURE", room_slot_id, "capacity"], capacity)?;
    Ok(())
}

pub fn room_max_level(package: &Package, room_id: &str) -> i64 {
    let Some(room) = package.record(BUILDING_TABLE, ROOMS_CONTAINER, room_id) else {
        return 0;
    };
    room.list("Phases")
        .map(|phases| phases.len() as i64)
        .unwrap_or(0)
}

// FlatBuffers 省略 CanLevelDown 表示 false，只有房型记录缺失时才允许降级。
pub fn room_can_level_down(package: &Package, room_id: &str) -> bool {
    match package.record(BUILDING_TABLE, ROOMS_CONTAINER, room_id) {
        Some(room) => room.bool("CanLevelDown").unwrap_or(false),
        None => true,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpgradeReject {
    NotBuilt,
    UnknownRoomSlot,
    NoRoom,
    TrainingBusy,
    AlreadyMaxLevel { level: i64 },
    InvalidTarget { target: i64, expected: i64 },
    UnknownPhase { target: i64 },
    UnlockUnsatisfied { cond_id: String },
    CannotAfford { id: String, need: i64, have: i64 },
    PowerShortage {
        balance: i64,
        old_electricity: i64,
        new_electricity: i64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpgradeOutcome {
    pub upgraded: bool,
    pub reject: Option<UpgradeReject>,
    pub level: i64,
}

pub fn upgrade_room(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    room_slot_id: &str,
    target_level: i64,
) -> Result<UpgradeOutcome, RuleError> {
    let slots = slots(state);
    let Some(slot) = slots.get(room_slot_id).and_then(Value::as_object) else {
        tracing::warn!(slot = room_slot_id, "upgradeRoom: unknown room slot");
        return Ok(UpgradeOutcome {
            upgraded: false,
            reject: Some(UpgradeReject::UnknownRoomSlot),
            level: 0,
        });
    };
    let room_id = slot.get("roomId").and_then(Value::as_str).unwrap_or_default();
    let current_level = slot.get("level").and_then(Value::as_i64).unwrap_or(1).max(1);
    let rejected = |reason| Ok(UpgradeOutcome {
        upgraded: false,
        reject: Some(reason),
        level: current_level,
    });
    if slot["state"].as_i64() != Some(2) {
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
    if target_level != expected || target_level > room_max_level(package, room_id) {
        return rejected(UpgradeReject::InvalidTarget { target: target_level, expected });
    }
    let Some(phase) = room_phase(package, room_id, target_level) else {
        tracing::warn!(room = room_id, target = target_level, "upgradeRoom: unknown phase");
        return rejected(UpgradeReject::UnknownPhase { target: target_level });
    };
    if !unlock_satisfied(&slots, package, &phase.unlock_cond_id, count_room_id(&slots, room_id, None)) {
        tracing::warn!(
            slot = room_slot_id,
            room = room_id,
            target = target_level,
            cond = %phase.unlock_cond_id,
            "upgradeRoom: unlock condition not satisfied"
        );
        return rejected(UpgradeReject::UnlockUnsatisfied { cond_id: phase.unlock_cond_id });
    }
    if let Some((id, need, have)) = phase.build_cost.first_shortage(state) {
        tracing::warn!(slot = room_slot_id, room = room_id, id = %id, need, have, "upgradeRoom: cannot afford");
        return rejected(UpgradeReject::CannotAfford { id: id.to_owned(), need, have });
    }
    let old_electricity = electricity(package, room_id, current_level);
    let new_electricity = phase.electricity;
    let balance = power_balance(&slots, package);
    if balance - old_electricity + new_electricity < 0 {
        tracing::warn!(
            slot = room_slot_id,
            room = room_id,
            balance,
            old_electricity,
            new_electricity,
            "upgradeRoom: power shortage"
        );
        return rejected(UpgradeReject::PowerShortage { balance, old_electricity, new_electricity });
    }

    apply_cost(state, package, now, &phase.build_cost)?;
    state.set_i64(&["building", "roomSlots", room_slot_id, "level"], target_level)?;
    state.set_i64(&["building", "roomSlots", room_slot_id, "state"], 1)?;
    state.set_i64(
        &["building", "roomSlots", room_slot_id, "completeConstructTime"],
        now.saturating_add(phase.build_cost.time.max(1)),
    )?;
    tracing::info!(
        slot = room_slot_id,
        room = room_id,
        from = current_level,
        to = target_level,
        "upgradeRoom: upgraded"
    );
    Ok(UpgradeOutcome {
        upgraded: true,
        reject: None,
        level: target_level,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompleteOutcome {
    pub completed: Vec<String>,
    pub event_building: i64,
}

// 仅供不带目标槽位的历史记录使用。正常请求须指定房间和等级。
pub fn complete_upgrade_room(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
) -> Result<CompleteOutcome, RuleError> {
    let slots = slots(state);
    let mut completed = Vec::new();
    for (slot_id, slot) in &slots {
        let slot_state = slot.get("state").and_then(Value::as_i64).unwrap_or(0);
        let Some(finish) = slot.get("completeConstructTime").and_then(Value::as_i64) else {
            continue;
        };
        if slot_state == 1 && finish <= now {
            completed.push(slot_id.clone());
        }
    }
    completed.sort();
    for slot_id in &completed {
        state.set_i64(&["building", "roomSlots", slot_id, "state"], 2)?;
        let Some(slot) = slots.get(slot_id) else {
            continue;
        };
        let Some(room_id) = slot.get("roomId").and_then(Value::as_str) else {
            continue;
        };
        let level = slot.get("level").and_then(Value::as_i64).unwrap_or(1);
        if let Some(package) = package {
            write_manufacture_capacity(state, package, room_id, slot_id, level)?;
        }
    }
    let event_building = crate::reset::next_daily_boundary(now);
    state.set_i64(&["event", "building"], event_building)?;
    tracing::info!(
        completed = completed.len(),
        event_building,
        "completeUpgradeRoom: done"
    );
    Ok(CompleteOutcome {
        completed,
        event_building,
    })
}

// PC 2.7.91 可能将施工等级加一后回传，实际等级以槽位的已付费记录为准。
pub fn complete_upgrade_room_targeted(
    state: &mut PlayerState,
    package: Option<&Package>,
    room_slot_id: &str,
    target_level: i64,
    now: i64,
) -> Result<CompleteOutcome, RuleError> {
    let unchanged = CompleteOutcome {
        completed: Vec::new(),
        event_building: state.get_i64(&["event", "building"]).unwrap_or(0),
    };
    let Some(slot) = state.get(&["building", "roomSlots", room_slot_id]) else {
        return Ok(unchanged);
    };
    let Some(room_id) = slot
        .get("roomId")
        .and_then(Value::as_str)
        .filter(|room_id| !room_id.is_empty())
    else {
        return Ok(unchanged);
    };
    let Some(level) = slot.get("level").and_then(Value::as_i64).filter(|n| *n > 0) else {
        return Ok(unchanged);
    };
    if (target_level != level && Some(target_level) != level.checked_add(1))
        || slot.get("state").and_then(Value::as_i64) != Some(1)
        || !slot
            .get("completeConstructTime")
            .and_then(Value::as_i64)
            .is_some_and(|finish| finish <= now)
    {
        return Ok(unchanged);
    }

    state.set_i64(&["building", "roomSlots", room_slot_id, "state"], 2)?;
    touch_max_level(state, room_id, level)?;
    if let Some(package) = package {
        write_manufacture_capacity(state, package, room_id, room_slot_id, level)?;
    }
    let event_building = crate::reset::next_daily_boundary(now);
    state.set_i64(&["event", "building"], event_building)?;
    tracing::info!(
        slot = room_slot_id,
        room = room_id,
        target_level,
        event_building,
        "completeUpgradeRoom: completed target"
    );
    Ok(CompleteOutcome {
        completed: vec![room_slot_id.to_string()],
        event_building,
    })
}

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

pub fn degrade_room_with_refund(
    state: &mut PlayerState, package: Option<&Package>, now: i64,
    room_slot_id: &str, expected_level: Option<i64>,
) -> Result<(bool, Vec<crate::GrantedItem>), RuleError> {
    let Some(package) = package else { return Ok((false, Vec::new())); };
    let Some(slot) = state.get(&["building", "roomSlots", room_slot_id]) else {
        return Ok((false, Vec::new()));
    };
    // 2.7.91 的 targetLevel 实际携带当前等级，用它拒绝过期或重复的降级请求。
    let Some(level) = slot["level"].as_i64().filter(|level| Some(*level) == expected_level && *level > 1)
        else { return Ok((false, Vec::new())); };
    if slot["state"].as_i64() != Some(2) {
        return Ok((false, Vec::new()));
    }
    let Some(room_id) = slot["roomId"].as_str() else { return Ok((false, Vec::new())); };
    let Some(phase) = room_phase(package, room_id, level) else { return Ok((false, Vec::new())); };
    // 降级不能留下越界的在岗干员，也不能代替用户擅自撤班。允许尾部空位。
    if let Some(capacity) = crate::room::room_capacity(package, room_id, level - 1) {
        if slot["charInstIds"].as_array().into_iter().flatten()
            .skip(capacity.max(0) as usize)
            .any(|id| id.as_i64().is_none_or(|id| id > 0))
        {
            return Ok((false, Vec::new()));
        }
    }
    let outcome = degrade_room(state, Some(package), room_slot_id)?;
    if !outcome.degraded {
        return Ok((false, Vec::new()));
    }
    touch_max_level(state, room_id, level)?;
    let rewards: Vec<_> = phase.build_cost.items.into_iter().filter(|item| item.count > 0)
        .map(|item| dtnext_rules_core::reward::RewardBundle::new(
            &item.id, item.count, dtnext_rules_core::reward::item_type_name(package, item.ty),
        ))
        .collect();
    Ok((true, crate::grant_rewards(state, Some(package), now, &rewards)?))
}

pub fn degrade_room(
    state: &mut PlayerState,
    package: Option<&Package>,
    room_slot_id: &str,
) -> Result<DegradeOutcome, RuleError> {
    let slots = slots(state);
    let Some(slot) = slots.get(room_slot_id).and_then(Value::as_object) else {
        tracing::warn!(slot = room_slot_id, "degradeRoom: unknown room slot");
        return Ok(DegradeOutcome {
            degraded: false,
            reject: Some(DegradeReject::UnknownRoomSlot),
            level: 0,
        });
    };
    let room_id = slot.get("roomId").and_then(Value::as_str).unwrap_or_default();
    let level = slot.get("level").and_then(Value::as_i64).unwrap_or(1).max(1);
    if room_id.is_empty() {
        return Ok(DegradeOutcome {
            degraded: false,
            reject: Some(DegradeReject::NoRoom),
            level,
        });
    }
    if level <= 1 {
        return Ok(DegradeOutcome {
            degraded: false,
            reject: Some(DegradeReject::AtMinLevel),
            level,
        });
    }
    let target = level - 1;
    if let Some(package) = package {
        if !room_can_level_down(package, room_id) {
            tracing::warn!(
                slot = room_slot_id,
                room = room_id,
                "degradeRoom: not degradable"
            );
            return Ok(DegradeOutcome {
                degraded: false,
                reject: Some(DegradeReject::NotDegradable),
                level,
            });
        }
        let old_electricity = electricity(package, room_id, level);
        let new_electricity = electricity(package, room_id, target);
        if new_electricity < old_electricity {
            let balance = power_balance(&slots, package);
            if balance - old_electricity + new_electricity < 0 {
                tracing::warn!(
                    slot = room_slot_id,
                    room = room_id,
                    balance,
                    old_electricity,
                    new_electricity,
                    "degradeRoom: power shortage"
                );
                return Ok(DegradeOutcome {
                    degraded: false,
                    reject: Some(DegradeReject::PowerShortage {
                        balance,
                        old_electricity,
                        new_electricity,
                    }),
                    level,
                });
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
) -> Result<bool, RuleError> {
    let Some(package) = package else { return Ok(false); };
    let mut layout = slots(state);
    let Some(slot) = layout.get(id) else { return Ok(false); };
    let Some(room) = slot["roomId"].as_str().filter(|room| super::inspection::REMOVABLE.contains(room)) else {
        return Ok(false);
    };
    if slot["state"].as_i64() != Some(2) || slot["level"].as_i64() != Some(1)
        || slot["charInstIds"].as_array().into_iter().flatten()
            .any(|entry| entry.as_i64().is_none_or(|n| n > 0))
        || !room_can_level_down(package, room)
        || !blueprint_allows(state, package, id, room)
    {
        return Ok(false);
    }
    let room = room.to_owned();
    let path = ["building", "rooms", room.as_str(), id];
    let contents = state.get(&path).unwrap_or_default();
    if (room == "MANUFACTURE" && (
        super::manufacture::has_manufacture_reservation(state, id)
        || contents["remainSolutionCnt"].as_i64().unwrap_or(0) > 0
        || contents["outputSolutionCnt"].as_i64().unwrap_or(0) > 0
        || contents["formulaId"].as_str().is_some_and(|s| !s.is_empty())
    )) || (room == "TRADING" && (
        contents["stock"].as_array().is_some_and(|entries| !entries.is_empty())
        || contents.pointer("/next/processPoint").and_then(Value::as_f64).unwrap_or(0.0) > 0.0
    )) {
        return Ok(false);
    }
    let before_power = power_balance(&layout, package);
    layout.remove(id);
    if power_balance(&layout, package) < before_power.min(0) {
        return Ok(false);
    }
    // Do not newly invalidate a remaining room's current unlock dependency.
    let before = slots(state);
    for slot in layout.values() {
        let Some(kind) = slot["roomId"].as_str() else { continue };
        let Some(phase) = slot["level"].as_i64().and_then(|level| room_phase(package, kind, level))
            else { continue };
        let count = count_room_id(&before, kind, None);
        if unlock_satisfied(&before, package, &phase.unlock_cond_id, count)
            && !unlock_satisfied(&layout, package, &phase.unlock_cond_id, count)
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
