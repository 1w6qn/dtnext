use dtnext_data::Package;
use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE};
use dtnext_state::PlayerState;
use serde_json::Value;

use crate::ext::{ext_get, ext_set_i64};
use crate::rewards::RewardGrants;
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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoomPhase {
    /// 相位电量：POWER 为正（发电），其余为负（耗电）。
    pub electricity: i64,
    pub unlock_cond_id: String,
    pub build_cost: BuildCost,
}

pub fn room_phase(package: &Package, room_id: &str, level: i64) -> Option<RoomPhase> {
    if level < 1 {
        return None;
    }
    let room = package.record(BUILDING_TABLE, ROOMS_CONTAINER, room_id)?;
    let phases = room.list("Phases")?;
    let phase = phases.table((level - 1) as usize)?;
    let build_cost = match phase.table("BuildCost") {
        Some(cost) => {
            let mut items = Vec::new();
            if let Some(list) = cost.list("Items") {
                for index in 0..list.len() {
                    let Some(item) = list.table(index) else {
                        continue;
                    };
                    items.push(BuildCostItem {
                        id: item.str("Id").unwrap_or_default().to_string(),
                        ty: item.i64("Type").unwrap_or(0),
                        count: item.i64("Count").unwrap_or(0),
                    });
                }
            }
            BuildCost {
                items,
                time: cost.i64("Time").unwrap_or(0),
                labor: cost.i64("Labor").unwrap_or(0),
            }
        }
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

pub fn build_room(state: &mut PlayerState, package: Option<&Package>, room_slot_id: &str, room_id: &str, now: i64) -> Result<BuildRoomOutcome, RuleError> {
    build_room_inner(state, package, room_slot_id, room_id, now, true)
}

#[doc(hidden)]
pub fn replay_pre_lifecycle_build_room(state: &mut PlayerState, package: Option<&Package>, room_slot_id: &str, room_id: &str, now: i64) -> Result<BuildRoomOutcome, RuleError> {
    build_room_inner(state, package, room_slot_id, room_id, now, false)
}

fn build_room_inner(
    state: &mut PlayerState,
    package: Option<&Package>,
    room_slot_id: &str,
    room_id: &str,
    now: i64,
    strict: bool,
) -> Result<BuildRoomOutcome, RuleError> {
    let slots = slots(state);
    let Some(slot) = slots.get(room_slot_id).and_then(Value::as_object) else {
        tracing::warn!(slot = room_slot_id, "buildRoom: unknown room slot");
        return Ok(BuildRoomOutcome {
            built: false,
            reject: Some(BuildReject::UnknownRoomSlot),
            room_count: occupied_count(&slots),
        });
    };
    let old_room_id = slot
        .get("roomId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let old_level = slot.get("level").and_then(Value::as_i64).unwrap_or(1);
    let room_count_before = occupied_count(&slots);

    let Some(package) = package else {
        tracing::warn!(room = room_id, "buildRoom: no content package, rejecting");
        return Ok(BuildRoomOutcome {
            built: false,
            reject: Some(BuildReject::UnknownRoom),
            room_count: room_count_before,
        });
    };
    let Some(phase) = room_phase(package, room_id, 1) else {
        tracing::warn!(room = room_id, "buildRoom: unknown room type");
        return Ok(BuildRoomOutcome {
            built: false,
            reject: Some(BuildReject::UnknownRoom),
            room_count: room_count_before,
        });
    };

    if strict {
        if slot["state"].as_i64() != Some(0)
            || (!old_room_id.is_empty() && old_room_id != "NONE")
        {
            return Ok(BuildRoomOutcome {
                built: false, reject: Some(BuildReject::SlotNotEmpty), room_count: room_count_before,
            });
        }
        if !blueprint_allows(state, package, room_slot_id, room_id) {
            return Ok(BuildRoomOutcome {
                built: false, reject: Some(BuildReject::InvalidBlueprint), room_count: room_count_before,
            });
        }
    }

    // 在建房间也占用名额，原地重建同类型时须排除自身。
    if let Some(max) = room_max_count(package, room_id) {
        let existing = count_room_id(&slots, room_id, Some(room_slot_id));
        if existing >= max {
            tracing::warn!(
                slot = room_slot_id,
                room = room_id,
                existing,
                max,
                "buildRoom: room type count limit reached"
            );
            return Ok(BuildRoomOutcome {
                built: false,
                reject: Some(BuildReject::RoomLimit { max }),
                room_count: room_count_before,
            });
        }
    }

    if !unlock_satisfied(&slots, package, &phase.unlock_cond_id, strict.then(|| count_room_id(&slots, room_id, Some(room_slot_id)) + 1)) {
        tracing::warn!(
            slot = room_slot_id,
            room = room_id,
            cond = %phase.unlock_cond_id,
            "buildRoom: unlock condition not satisfied"
        );
        return Ok(BuildRoomOutcome {
            built: false,
            reject: Some(BuildReject::UnlockUnsatisfied {
                cond_id: phase.unlock_cond_id.clone(),
            }),
            room_count: room_count_before,
        });
    }

    if let Some(reject) = can_afford(state, &phase.build_cost) {
        tracing::warn!(
            slot = room_slot_id,
            room = room_id,
            reject = ?reject,
            "buildRoom: cannot afford"
        );
        return Ok(BuildRoomOutcome {
            built: false,
            reject: Some(reject),
            room_count: room_count_before,
        });
    }

    let old_electricity = if old_room_id.is_empty() {
        0
    } else {
        room_phase(package, &old_room_id, old_level)
            .map(|old| old.electricity)
            .unwrap_or(0)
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
        return Ok(BuildRoomOutcome {
            built: false,
            reject: Some(BuildReject::PowerShortage {
                balance,
                old_electricity,
                new_electricity,
            }),
            room_count: room_count_before,
        });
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
    if !strict {
        touch_max_level(state, room_id, 1)?;
    }
    if strict {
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
    }
    ensure_room_object(state, room_id, room_slot_id)?;
    write_manufacture_capacity(state, package, room_id, room_slot_id, 1)?;

    let room_count = room_count_before + i64::from(old_room_id.is_empty() || old_room_id == "NONE");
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

fn blueprint_allows(state: &mut PlayerState, package: &Package, slot_id: &str, room_id: &str) -> bool {
    let layout_id = state.get_str(&["building", "layout"]).unwrap_or_else(|| "v0".into());
    let Some(layout) = package.record(BUILDING_TABLE, "Layouts", &layout_id)
        .and_then(|layout| layout.list("Slots")) else { return false; };
    let Some(slot) = (0..layout.len()).filter_map(|i| layout.table(i)?.table("Value"))
        .find(|slot| slot.str("Id") == Some(slot_id)) else { return false; };
    let Some(room) = package.record(BUILDING_TABLE, ROOMS_CONTAINER, room_id) else { return false; };
    let (Some(slot_size), Some(room_size)) = (slot.table("Size"), room.table("Size"))
        else { return false; };
    matches!(slot.i64("Category"), Some(1 | 2 | 4 | 64))
        && slot.i64("Category") == room.i64("Category")
        && ["Row", "Col"].into_iter().all(|axis| {
            matches!((slot_size.i64(axis), room_size.i64(axis)), (Some(available), Some(required))
                if required > 0 && required <= available)
        })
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
    let layout_id = state
        .get_str(&["building", "layout"])
        .unwrap_or_else(|| "v0".into());
    let layout = package
        .record(BUILDING_TABLE, "Layouts", &layout_id)
        .ok_or(MissingLayoutData)?;
    let slots = layout.list("Slots").ok_or(MissingLayoutData)?;
    let entries = || (0..slots.len()).filter_map(|i| slots.table(i)?.table("Value"));
    let target = entries()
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
            (0..storeys.len())
                .filter_map(|i| storeys.table(i)?.table("Value"))
                .find(|storey| storey.str("Id") == Some(storey_id))
                .and_then(|storey| storey.i64("UnlockControlLevel"))
                .ok_or(MissingLayoutData)?,
        )
    };
    let control_id = root.str("ControlSlotId").ok_or(MissingLayoutData)?;
    let level = existing.get(control_id).map_or(0, |slot| {
        let level = slot["level"].as_i64().unwrap_or(0);
        match slot["state"].as_i64() {
            Some(2) => level,
            Some(1) => (level - 1).max(0),
            _ => 0,
        }
    });
    if floor_level.is_some_and(|required| level < required) {
        return Err(FloorLocked);
    }

    let bounds = SlotBounds::for_slot(&target).ok_or(MissingLayoutData)?;
    let cost_id = target.str("CleanCostId").ok_or(MissingLayoutData)?;
    let mut count = 0;
    let mut connected = Vec::new();
    let mut unvisited = Vec::new();
    for slot in entries() {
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
    let cost = (0..costs.len())
        .filter_map(|i| costs.table(i)?.table("Value"))
        .find(|cost| cost.str("Id") == Some(cost_id))
        .ok_or(MissingLayoutData)?;
    let tiers = cost.list("Number").ok_or(MissingLayoutData)?;
    let tier = (0..tiers.len())
        .filter_map(|i| tiers.table(i))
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
    if let Some(reject) = can_afford(&mut staged, &cost) {
        return Ok(Some(CleanRoomReject::CannotAfford(reject)));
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
    let prefix = ["building", "roomSlots", slot];
    state.set_i64(&[prefix[0], prefix[1], prefix[2], "state"], if room.is_some() { 2 } else { 0 })?;
    state.set_value(&[prefix[0], prefix[1], prefix[2], "roomId"], Value::from(room.unwrap_or("NONE")))?;
    state.set_i64(&[prefix[0], prefix[1], prefix[2], "level"], level)?;
    state.set_value(&[prefix[0], prefix[1], prefix[2], "charInstIds"], Value::Array(Vec::new()))?;
    state.set_i64(&[prefix[0], prefix[1], prefix[2], "completeConstructTime"], -1)?;
    if let Some(room) = room {
        let path = ["building", "rooms", room, slot];
        if !state.contains(&path) {
            state.set_value(&path, Value::Object(serde_json::Map::new()))?;
        }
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
    (0..slots.len()).filter_map(|i| slots.table(i))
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
        || !state.get(&["building", "rooms"]).as_ref().and_then(Value::as_object)
            .is_some_and(|rooms| rooms.values().all(|room| room.as_object().is_some_and(|rows| rows.is_empty())))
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
    if !layout_has_unique_control(package, layout, control) {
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
    let layout = state.get_str(&["building", "layout"]).unwrap_or_else(|| "v0".into());
    let Some(slots) = package.record(BUILDING_TABLE, "Layouts", &layout)
        .and_then(|row| row.list("Slots"))
    else {
        return Ok(());
    };
    let rows = (0..slots.len()).filter_map(|index| slots.table(index)?.table("Value"));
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
    let layout_id = state.get_str(&["building", "layout"]).unwrap_or_else(|| "v0".into());
    let layout = package.record(BUILDING_TABLE, "Layouts", &layout_id)
        .and_then(|layout| layout.list("Slots"))
        .ok_or_else(|| RuleError::internal("满配基建缺少原生房间布局"))?;
    let order: std::collections::BTreeMap<_, _> = (0..layout.len()).filter_map(|i| {
        let slot = layout.table(i)?.table("Value")?;
        let offset = slot.table("Offset")?;
        Some((slot.str("Id")?.to_owned(), (std::cmp::Reverse(offset.i64("Row")?), offset.i64("Col")?, i)))
    }).collect();
    empty.sort_by_key(|id| order.get(id).copied().unwrap_or((std::cmp::Reverse(i64::MIN), i64::MAX, usize::MAX)));
    let mut take = |state: &mut PlayerState, room: &str, limit: usize| -> Vec<String> {
        let mut selected = Vec::new();
        empty.retain(|id| {
            if selected.len() < limit && (id == meeting) == (room == "MEETING")
                && blueprint_allows(state, package, id, room)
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
    for id in take(state, "POWER", cap("POWER")) { plan.push(("POWER", id)); }
    // Production slots are shared. Alternate manufacturing/trading until the layout or
    // content limits run out, before the functions which depend on those stations.
    let (mut manufacture, mut trading) = (0, 0);
    loop {
        let mut added = false;
        for (room, count) in [("MANUFACTURE", &mut manufacture), ("TRADING", &mut trading)] {
            if *count >= cap(room) { continue; }
            if let Some(id) = take(state, room, 1).pop() {
                plan.push((room, id));
                *count += 1;
                added = true;
            }
        }
        if !added { break; }
    }
    for room in ["WORKSHOP", "MEETING", "HIRE", "TRAINING", "RECYCLE", "DORMITORY", "PRIVATE"] {
        let entries = take(state, room, cap(room));
        if entries.is_empty() && room_max_level(package, room) > 0 {
            return Err(RuleError::internal(format!("满配基建无可用蓝图：{room}")));
        }
        for id in entries { plan.push((room, id)); }
    }
    Ok(plan)
}

fn slots(state: &mut PlayerState) -> serde_json::Map<String, Value> {
    state
        .get(&["building", "roomSlots"])
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default()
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
        balance += room_phase(package, room_id, level.max(1))
            .map(|phase| phase.electricity)
            .unwrap_or(0);
    }
    balance
}

fn count_of_type(slots: &serde_json::Map<String, Value>, ty: i64, need_level: i64, strict: bool) -> i64 {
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
        let mut level = slot.get("level").and_then(Value::as_i64).unwrap_or(1);
        if strict {
            level = completed_slot_level(slot["state"].as_i64().unwrap_or_default(), level);
            if level < 1 {
                continue;
            }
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
    room_count: Option<i64>,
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
        if room_count.is_some_and(|count| entry.i64("Key") != Some(count)) {
            continue;
        }
        let Some(item) = entry.table("Value") else {
            continue;
        };
        let room_type_mask = item.i64("Type").unwrap_or(0);
        let need_level = item.i64("Level").unwrap_or(0);
        let need_count = item.i64("Count").unwrap_or(0);
        if count_of_type(slots, room_type_mask, need_level, room_count.is_some()) < need_count {
            return false;
        }
        if room_count.is_some() {
            return true;
        }
    }
    room_count.is_none()
}

fn can_afford(state: &mut PlayerState, cost: &BuildCost) -> Option<BuildReject> {
    if let Some((id, need, have)) = dtnext_rules_core::item::first_shortage(
        state, cost.items.iter().map(|item| (item.id.as_str(), item.ty == ITEM_TYPE_GOLD, item.count)),
    ) {
        return Some(BuildReject::CannotAfford { id: id.to_owned(), need, have });
    }
    if cost.labor > 0 {
        let labor = state
            .get_i64(&["building", "status", "labor", "value"])
            .unwrap_or(0);
        if labor < cost.labor {
            return Some(BuildReject::CannotAfford {
                id: "labor".to_string(),
                need: cost.labor,
                have: labor,
            });
        }
    }
    None
}

fn apply_cost(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    cost: &BuildCost,
) -> Result<(), RuleError> {
    dtnext_rules_core::item::pay_materials(
        state, Some((package, now)),
        cost.items.iter().map(|item| (item.id.as_str(), item.ty == ITEM_TYPE_GOLD, item.count)),
    )?;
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
    let current = ext_get(state, &["building", "maxLevelReached", room_id])
        .and_then(|value| value.as_i64())
        .unwrap_or(0);
    if current < level {
        ext_set_i64(state, &["building", "maxLevelReached", room_id], level)?;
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
    if room_id == "TRAINING" {
        let path = ["building", "rooms", room_id, room_slot_id];
        let before = state.get(&path);
        if before.is_none() || before == Some(serde_json::json!({"state": 1})) {
            state.set_value(&path, empty_training_runtime())?;
        }
        return Ok(());
    }
    if room_id == "TRADING" {
        let path = ["building", "rooms", room_id, room_slot_id];
        let previous = state.get(&path);
        if previous.is_none() || previous == Some(serde_json::json!({"state": 1})) {
            state.set_value(&path, serde_json::json!({"state": 1, "strategy": "O_GOLD"}))?;
        }
        return Ok(());
    }
    let exists = state
        .get(&["building", "rooms", room_id])
        .and_then(|value| {
            value
                .as_object()
                .map(|rooms| rooms.contains_key(room_slot_id))
        })
        .unwrap_or(false);
    if exists {
        return Ok(());
    }
    // 逐字段写（set_value 的 Object 会按不透明 Raw 落盘，之后就读不进子树了）。
    state.set_i64(&["building", "rooms", room_id, room_slot_id, "state"], 1)?;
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
    if room_id != "MANUFACTURE" {
        return Ok(());
    }
    let Some(capacity) = crate::manufacture::manufact_capacity(package, level) else {
        return Ok(());
    };
    if state.get(&["building", "rooms", "MANUFACTURE"]).is_none() {
        return Ok(());
    }
    let current = state
        .get_i64(&["building", "rooms", "MANUFACTURE", room_slot_id, "capacity"])
        .unwrap_or(-1);
    if current != capacity {
        state.set_i64(
            &["building", "rooms", "MANUFACTURE", room_slot_id, "capacity"],
            capacity,
        )?;
    }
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
    let room_id = slot
        .get("roomId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let current_level = slot
        .get("level")
        .and_then(Value::as_i64)
        .unwrap_or(1)
        .max(1);
    if slot["state"].as_i64() != Some(2) {
        return Ok(UpgradeOutcome {
            upgraded: false, reject: Some(UpgradeReject::NotBuilt), level: current_level,
        });
    }
    if room_id.is_empty() {
        tracing::warn!(slot = room_slot_id, "upgradeRoom: slot has no room");
        return Ok(UpgradeOutcome {
            upgraded: false,
            reject: Some(UpgradeReject::NoRoom),
            level: current_level,
        });
    }
    if room_id == "TRAINING"
        && matches!(
            state.get_i64(&["building", "rooms", "TRAINING", room_slot_id, "trainee", "state"]),
            Some(1 | 2)
        )
    {
        return Ok(UpgradeOutcome {
            upgraded: false,
            reject: Some(UpgradeReject::TrainingBusy),
            level: current_level,
        });
    }
    let Some(package) = package else {
        tracing::warn!(room = room_id, "upgradeRoom: no content package, rejecting");
        return Ok(UpgradeOutcome {
            upgraded: false,
            reject: Some(UpgradeReject::UnknownPhase {
                target: target_level.max(1),
            }),
            level: current_level,
        });
    };
    let max_level = room_max_level(package, &room_id).max(1);
    let expected = current_level.saturating_add(1);
    if target_level != expected || target_level > max_level {
        return Ok(UpgradeOutcome {
            upgraded: false,
            reject: Some(UpgradeReject::InvalidTarget {
                target: target_level,
                expected,
            }),
            level: current_level,
        });
    }
    let target = target_level;
    if target <= current_level {
        return Ok(UpgradeOutcome {
            upgraded: false,
            reject: Some(UpgradeReject::AlreadyMaxLevel {
                level: current_level,
            }),
            level: current_level,
        });
    }
    let Some(phase) = room_phase(package, &room_id, target) else {
        tracing::warn!(room = room_id, target, "upgradeRoom: unknown phase");
        return Ok(UpgradeOutcome {
            upgraded: false,
            reject: Some(UpgradeReject::UnknownPhase { target }),
            level: current_level,
        });
    };
    if !unlock_satisfied(&slots, package, &phase.unlock_cond_id, Some(count_room_id(&slots, &room_id, None))) {
        tracing::warn!(
            slot = room_slot_id,
            room = room_id,
            target,
            cond = %phase.unlock_cond_id,
            "upgradeRoom: unlock condition not satisfied"
        );
        return Ok(UpgradeOutcome {
            upgraded: false,
            reject: Some(UpgradeReject::UnlockUnsatisfied {
                cond_id: phase.unlock_cond_id.clone(),
            }),
            level: current_level,
        });
    }
    if let Some(reject) = can_afford(state, &phase.build_cost) {
        let BuildReject::CannotAfford { id, need, have } = reject else {
            return Err(RuleError::internal("upgradeRoom: unexpected reject kind"));
        };
        tracing::warn!(slot = room_slot_id, room = room_id, id = %id, need, have, "upgradeRoom: cannot afford");
        return Ok(UpgradeOutcome {
            upgraded: false,
            reject: Some(UpgradeReject::CannotAfford { id, need, have }),
            level: current_level,
        });
    }
    let old_electricity = room_phase(package, &room_id, current_level)
        .map(|old| old.electricity)
        .unwrap_or(0);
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
        return Ok(UpgradeOutcome {
            upgraded: false,
            reject: Some(UpgradeReject::PowerShortage {
                balance,
                old_electricity,
                new_electricity,
            }),
            level: current_level,
        });
    }

    apply_cost(state, package, now, &phase.build_cost)?;
    state.set_i64(&["building", "roomSlots", room_slot_id, "level"], target)?;
    state.set_i64(&["building", "roomSlots", room_slot_id, "state"], 1)?;
    state.set_i64(
        &["building", "roomSlots", room_slot_id, "completeConstructTime"],
        now.saturating_add(phase.build_cost.time.max(1)),
    )?;
    tracing::info!(
        slot = room_slot_id,
        room = room_id,
        from = current_level,
        to = target,
        "upgradeRoom: upgraded"
    );
    Ok(UpgradeOutcome {
        upgraded: true,
        reject: None,
        level: target,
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
    let slots = slots(state);
    let Some(slot) = slots.get(room_slot_id) else { return Ok((false, Vec::new())); };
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
    Ok((true, state.grant_rewards(package, now, &rewards)?))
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
    let room_id = slot
        .get("roomId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let level = slot
        .get("level")
        .and_then(Value::as_i64)
        .unwrap_or(1)
        .max(1);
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
    if let Some(package) = package {
        if !room_can_level_down(package, &room_id) {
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
        let target = (level - 1).max(1);
        let old_electricity = room_phase(package, &room_id, level)
            .map(|phase| phase.electricity)
            .unwrap_or(0);
        let new_electricity = room_phase(package, &room_id, target)
            .map(|phase| phase.electricity)
            .unwrap_or(0);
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
    let target = (level - 1).max(1);
    state.set_i64(&["building", "roomSlots", room_slot_id, "level"], target)?;
    state.set_i64(&["building", "roomSlots", room_slot_id, "state"], 2)?;
    if let Some(package) = package {
        write_manufacture_capacity(state, package, &room_id, room_slot_id, target)?;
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
        if unlock_satisfied(&before, package, &phase.unlock_cond_id, Some(count))
            && !unlock_satisfied(&layout, package, &phase.unlock_cond_id, Some(count))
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
