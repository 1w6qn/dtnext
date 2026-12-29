mod blueprint;
mod clearing;
mod demolition;
mod downgrade;
mod layout;
mod opening;
mod upgrade;

pub(crate) use blueprint::{build_new_maxed_base, seed_maxed_slots};
pub use clearing::{clean_room_slot, CleanRoomReject};
pub use demolition::demolish_empty_room;
pub use downgrade::{degrade_room, degrade_room_with_refund, DegradeOutcome, DegradeReject};
use layout::{
    blueprint_allows, count_room_id, Layout, occupied_count, power_balance, room_max_count,
    unlock_satisfied,
};
pub(crate) use layout::maxed_dorm_capacity;
pub(super) use layout::RoomFootprint;
pub use opening::sync_base;
pub(crate) use opening::{UNLOCK_STAGE, add_operator, sync_operators};
pub use upgrade::{
    complete_upgrade_room_targeted, CompleteOutcome, room_can_level_down,
    room_max_level, upgrade_room,
};

use dtnext_data::record::key_values;
use dtnext_rules_core::prelude::*;
use dtnext_state::{ObjectRow, ObjectSnapshot as Slots};
use dtnext_rules_base::room::room_slots;
use crate::ext::{ext_get_i64, ext_set_i64};

/// 房间布局变更前按旧速率结算；拒绝操作不提交候选态。
pub fn apply_timed_change<T>(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    change: impl FnOnce(&mut PlayerState) -> RuleResult<T>,
    applied: impl FnOnce(&T) -> bool,
) -> RuleResult<T> {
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

const LABOR: [&str; 4] = ["building", "status", "labor", "value"];

impl BuildCost {
    fn materials(&self) -> impl Iterator<Item = (&str, bool, i64)> {
        self.items.iter().map(|item| (item.id.as_str(), item.ty == ITEM_TYPE_GOLD, item.count))
    }

    fn first_shortage(&self, state: &mut PlayerState) -> Option<PhaseReject> {
        let material = dtnext_rules_core::item::first_shortage(state, self.materials());
        let (id, need, have) = material.or_else(|| {
            if self.labor <= 0 {
                return None;
            }
            let have = state.get_i64_or_zero(&LABOR);
            (have < self.labor).then_some(("labor", self.labor, have))
        })?;
        Some(PhaseReject::Shortage { id: id.to_owned(), need, have })
    }

    fn pay(&self, state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
        dtnext_rules_core::item::pay_materials(state, Some((package, now)), self.materials())?;
        if self.labor > 0 {
            let labor = state.get_i64_or_zero(&LABOR);
            state.set_i64(&LABOR, (labor - self.labor).max(0))?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoomPhase {
    /// 相位电量：POWER 为正（发电），其余为负（耗电）。
    pub electricity: i64,
    pub unlock_cond_id: String,
    pub build_cost: BuildCost,
}

fn electricity(package: &Package, room_id: &str, level: i64) -> RuleResult<i64> {
    if matches!(room_id, "" | "NONE") {
        return Ok(0);
    }
    phase_record(package, room_id, level)
        .or_internal("基建电量计算缺少房间阶段")?
        .require_i64("Electricity")
}

fn build_cost_items(cost: Record<'_>) -> Option<Vec<BuildCostItem>> {
    let list = cost.list("Items")?;
    (0..list.len()).map(|i| {
        let item = list.table(i)?;
        let ty = item.enum_value("Type")?;
        if !matches!(item.enum_name("Type", dtnext_data::enums::ITEM_TYPE), Some("MATERIAL" | "GOLD")) {
            return None;
        }
        Some(BuildCostItem {
            id: item.nonempty_str("Id")?.to_owned(),
            ty,
            count: item.i64("Count").filter(|n| *n > 0)?,
        })
    }).collect()
}

pub fn room_phase(package: &Package, room_id: &str, level: i64) -> Option<RoomPhase> {
    let phase = phase_record(package, room_id, level)?;
    let cost = phase.table("BuildCost")?;
    Some(RoomPhase {
        electricity: phase.i64("Electricity")?,
        unlock_cond_id: phase.nonempty_str("UnlockCondId")?.to_owned(),
        build_cost: BuildCost {
            items: build_cost_items(cost)?,
            time: cost.i64("Time")?,
            labor: cost.i64("Labor")?,
        },
    })
}

enum PhaseReject {
    Locked(String),
    Shortage { id: String, need: i64, have: i64 },
    Power { balance: i64, old_electricity: i64, new_electricity: i64 },
}

impl PhaseReject {
    fn warn(&self, slot: &str, room: &str, target: Option<i64>) {
        let action = if target.is_some() { "upgradeRoom" } else { "buildRoom" };
        match (self, target) {
            (Self::Locked(cond), Some(target)) =>
                tracing::warn!(slot, room, target, %cond, "upgradeRoom: unlock condition not satisfied"),
            (Self::Locked(cond), None) =>
                tracing::warn!(slot, room, %cond, "buildRoom: unlock condition not satisfied"),
            (Self::Shortage { id, need, have }, Some(_)) =>
                tracing::warn!(slot, room, %id, need, have, "upgradeRoom: cannot afford"),
            (Self::Shortage { id, need, have }, None) =>
                tracing::warn!(slot, room, id = id.as_str(), need, have, "buildRoom: cannot afford"),
            (Self::Power { balance, old_electricity, new_electricity }, _) =>
                tracing::warn!(slot, room, balance, old_electricity, new_electricity, "{action}: power shortage"),
        }
    }
}

// 建造和升级的阶段校验相同，对外仍使用各自的拒绝类型和结果字段。
macro_rules! construction_result {
    (
        $outcome:ident { $applied:ident, $value:ident },
        $reject:ident { $($specific:tt)* } $(, $last:ident $fields:tt)?
    ) => {
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub enum $reject {
            $($specific)*
            UnlockUnsatisfied { cond_id: String },
            CannotAfford { id: String, need: i64, have: i64 },
            PowerShortage { balance: i64, old_electricity: i64, new_electricity: i64 },
            $($last $fields,)?
        }

        impl From<PhaseReject> for $reject {
            fn from(reason: PhaseReject) -> Self {
                match reason {
                    PhaseReject::Locked(cond_id) => Self::UnlockUnsatisfied { cond_id },
                    PhaseReject::Shortage { id, need, have } => Self::CannotAfford { id, need, have },
                    PhaseReject::Power { balance, old_electricity, new_electricity } =>
                        Self::PowerShortage { balance, old_electricity, new_electricity },
                }
            }
        }

        #[derive(Debug, Clone, PartialEq, Eq)]
        pub struct $outcome {
            pub $applied: bool,
            pub reject: Option<$reject>,
            pub $value: i64,
        }

        impl $outcome {
            fn new($value: i64, reject: Option<$reject>) -> RuleResult<Self> {
                Ok(Self { $applied: reject.is_none(), reject, $value })
            }
        }
    };
}

construction_result!(BuildRoomOutcome { built, room_count }, BuildReject {
    SlotNotEmpty, InvalidBlueprint, UnknownRoomSlot, UnknownRoom,
}, RoomLimit { max: i64 });

construction_result!(UpgradeOutcome { upgraded, level }, UpgradeReject {
    NotBuilt, UnknownRoomSlot, NoRoom, TrainingBusy,
    AlreadyMaxLevel { level: i64 },
    InvalidTarget { target: i64, expected: i64 },
    UnknownPhase { target: i64 },
});

fn shortage_balance(slots: &Slots, package: &Package, old: i64, new: i64) -> RuleResult<Option<i64>> {
    let balance = power_balance(Layout::all(slots), package)?;
    Ok((balance - old + new < 0).then_some(balance))
}

impl RoomPhase {
    fn check(
        &self,
        state: &mut PlayerState,
        package: &Package,
        slots: &Slots,
        count: i64,
        previous_room: &str,
        level: i64,
    ) -> RuleResult<Option<PhaseReject>> {
        if !unlock_satisfied(Layout::all(slots), package, &self.unlock_cond_id, count)? {
            return Ok(Some(PhaseReject::Locked(self.unlock_cond_id.clone())));
        }
        if let Some(shortage) = self.build_cost.first_shortage(state) {
            return Ok(Some(shortage));
        }
        let old = electricity(package, previous_room, level)?;
        Ok(shortage_balance(slots, package, old, self.electricity)?.map(|balance| {
            PhaseReject::Power { balance, old_electricity: old, new_electricity: self.electricity }
        }))
    }
}

pub fn build_room(
    state: &mut PlayerState,
    package: Option<&Package>,
    room_slot_id: &str,
    room_id: &str,
    now: i64,
) -> RuleResult<BuildRoomOutcome> {
    let slots = room_slots(state);
    RuleError::reject_if(slots.is_empty(), "基建尚未解锁")?;
    let room_count_before = occupied_count(&slots);
    let rejected = |reason| BuildRoomOutcome::new(room_count_before, Some(reason));
    let Some(slot) = slots.get(room_slot_id).filter(ObjectRow::is_object) else {
        tracing::warn!(slot = room_slot_id, "buildRoom: unknown room slot");
        return rejected(BuildReject::UnknownRoomSlot);
    };
    let old_room_id = slot.get_str("roomId").unwrap_or_default();
    let old_room_id = old_room_id.as_ref();
    let old_level = slot.get_i64("level").unwrap_or(1);

    let Some(package) = package else {
        tracing::warn!(room = room_id, "buildRoom: no content package, rejecting");
        return rejected(BuildReject::UnknownRoom);
    };
    let Some(phase) = room_phase(package, room_id, 1) else {
        tracing::warn!(room = room_id, "buildRoom: unknown room type");
        return rejected(BuildReject::UnknownRoom);
    };

    if slot.get_i64("state") != Some(0) || !matches!(old_room_id, "" | "NONE") {
        return rejected(BuildReject::SlotNotEmpty);
    }
    if !blueprint_allows(state, package, room_slot_id, room_id) {
        return rejected(BuildReject::InvalidBlueprint);
    }

    let existing = count_room_id(&slots, room_id, Some(room_slot_id));
    if let Some(max) = room_max_count(package, room_id)?.filter(|max| existing >= *max) {
        tracing::warn!(slot = room_slot_id, room = room_id, existing, max, "buildRoom: room type count limit reached");
        return rejected(BuildReject::RoomLimit { max });
    }
    if let Some(reason) = phase.check(state, package, &slots, existing + 1, old_room_id, old_level)? {
        reason.warn(room_slot_id, room_id, None);
        return rejected(reason.into());
    }

    phase.build_cost.pay(state, package, now)?;
    state.set_i64(&["building", "roomSlots", room_slot_id, "state"], 1)?;
    state.set_value(&["building", "roomSlots", room_slot_id, "roomId"], Value::from(room_id))?;
    state.set_i64(&["building", "roomSlots", room_slot_id, "level"], 1)?;
    let timer = set_finish_time(state, room_slot_id, now, &phase.build_cost)?;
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
    write_room_capacity(state, package, room_id, room_slot_id, 1)?;

    let room_count = room_count_before + 1;
    tracing::info!(
        slot = room_slot_id,
        room = room_id,
        timer,
        room_count,
        "buildRoom: built"
    );
    BuildRoomOutcome::new(room_count, None)
}

fn set_finish_time(state: &mut PlayerState, slot: &str, now: i64, cost: &BuildCost) -> RuleResult<i64> {
    let timer = now.saturating_add(cost.time.max(1));
    state.set_i64(&["building", "roomSlots", slot, "completeConstructTime"], timer)?;
    Ok(timer)
}

fn empty_training_runtime() -> Value {
    serde_json::json!({
        "state": 0,
        "trainer": {"charInstId": -1, "state": 0},
        "trainee": {"charInstId": -1, "processPoint": -1, "speed": 1, "state": 0, "targetSkill": -1},
        "buff": {"speed": 0, "reduceTimeBd": {"activated": false, "cnt": 0}}
    })
}

pub fn repair_empty_training_room(state: &mut PlayerState) -> RuleResult<bool> {
    let layout = room_slots(state);
    let mut matches = layout.entries().filter(|(_, room)| room.get_str("roomId").as_deref() == Some("TRAINING"));
    let Some((slot, row)) = matches.next() else { return Ok(false) };
    if matches.next().is_some() || row.get_i64("state") != Some(2)
        || row.get_i64_or_zero("level") <= 0
        || !row.get_value("charInstIds").as_ref().and_then(Value::as_array)
            .is_some_and(|ids| ids.iter().all(|id| id.as_i64() == Some(-1)))
    {
        return Ok(false);
    }
    let path = ["building", "rooms", "TRAINING", slot];
    let Some(Value::Object(mut runtime)) = state.get(&path) else { return Ok(false) };
    if runtime.field_i64("state") != Some(1)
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

fn ensure_room_object(state: &mut PlayerState, room_id: &str, room_slot_id: &str) -> RuleResult {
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

fn room_seat_count(package: &Package, room: &str, level: i64) -> RuleResult<usize> {
    crate::room::room_capacity(package, room, level)
        .and_then(|n| usize::try_from(n).ok()).or_internal("房间阶段缺少有效的席位数")
}

fn write_room_capacity(
    state: &mut PlayerState,
    package: &Package,
    room_id: &str,
    room_slot_id: &str,
    level: i64,
) -> RuleResult {
    let count = room_seat_count(package, room_id, level)?;
    let seats = ["building", "roomSlots", room_slot_id, "charInstIds"];
    let mut ids = match state.get(&seats) {
        Some(Value::Array(ids)) => ids,
        _ => Vec::new(),
    };
    ids.resize(count, Value::from(-1));
    state.set_value(&seats, Value::Array(ids))?;
    let queue = ["building", "rooms", room_id, room_slot_id, "presetQueue"];
    if let Some(Value::Array(mut groups)) = state.get(&queue) {
        for group in groups.iter_mut().filter_map(Value::as_array_mut) {
            group.resize(count, Value::from(-1));
        }
        state.set_value(&queue, Value::Array(groups))?;
    }
    if room_id != "MANUFACTURE" || !state.contains(&["building", "rooms", "MANUFACTURE"]) {
        return Ok(());
    }
    let capacity = crate::manufacture::manufact_capacity(package, level)
        .or_internal("制造站缺少等级仓容配置")?;
    state.set_i64(&["building", "rooms", "MANUFACTURE", room_slot_id, "capacity"], capacity)?;
    Ok(())
}
