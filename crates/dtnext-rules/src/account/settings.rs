use dtnext_rules_core::prelude::*;
use dtnext_rules_core::tables::{BUILDING_ROOT_CLASS, BUILDING_TABLE};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeBgmReject {
    UnknownMusic,
    LockedMusic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChangeBgmOutcome {
    pub changed: bool,
    pub reject: Option<ChangeBgmReject>,
}

fn music_record<'a>(package: &'a Package, music_id: &str) -> Option<Record<'a>> {
    let Some(root) = package.root_record(BUILDING_TABLE, BUILDING_ROOT_CLASS) else {
        return None;
    };
    let datas = root.table("MusicData")?.list("MusicDatas")?;
    (0..datas.len()).find_map(|i| {
        let entry = datas.table(i)?;
        if entry.str("Key") == Some(music_id) {
            entry.table("Value")
        } else {
            None
        }
    })
}

pub fn change_bgm(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    music_id: &str,
) -> RuleResult<ChangeBgmOutcome> {
    let Some(row) = package.and_then(|pkg| music_record(pkg, music_id)) else {
        return Ok(ChangeBgmOutcome {
            changed: false,
            reject: Some(ChangeBgmReject::UnknownMusic),
        });
    };
    let already_unlocked = state
        .get(&["building", "music", "state", music_id])
        .and_then(|entry| entry.field_bool("unlock"))
        == Some(true);
    if !already_unlocked
        && crate::base::building_push::music_unlock_eligible(state, &row, now) != Some(true)
    {
        return Ok(ChangeBgmOutcome {
            changed: false,
            reject: Some(ChangeBgmReject::LockedMusic),
        });
    }
    let mut changed = false;
    if state.get_str(&["building", "music", "selected"]).as_deref() != Some(music_id) {
        state.set_value(
            &["building", "music", "selected"],
            Value::String(music_id.to_string()),
        )?;
        changed = true;
    }
    let in_use = state
        .get(&["building", "music", "inUse"])
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    if !in_use {
        state.set_value(&["building", "music", "inUse"], Value::Bool(true))?;
        changed = true;
    }
    Ok(ChangeBgmOutcome {
        changed,
        reject: None,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssistReject {
    UnknownCharInst(i64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetAssistOutcome {
    pub changed: bool,
    pub reject: Option<AssistReject>,
    pub settled_at: Option<i64>,
}

pub fn char_inst_exists(state: &mut PlayerState, inst_id: i64) -> bool {
    let keys = some_or!(state.object_keys(&["troop", "chars"]), return false);
    keys.iter().any(|key| key.parse::<i64>() == Ok(inst_id))
}

pub fn set_building_assist(
    state: &mut PlayerState,
    package: Option<&Package>,
    slot_type: i64,
    char_inst_id: i64,
) -> RuleResult<SetAssistOutcome> {
    set_building_assist_inner(state, package, slot_type, char_inst_id, None)
}

pub fn set_building_assist_at(
    state: &mut PlayerState,
    package: Option<&Package>,
    constants: &crate::BuildingConstants,
    now: i64,
    slot_type: i64,
    char_inst_id: i64,
) -> RuleResult<SetAssistOutcome> {
    set_building_assist_inner(state, package, slot_type, char_inst_id, Some((constants, now)))
}

const ASSIST_PATH: &[&str] = &["building", "assist"];
const EMPTY_ASSIST_SLOTS: [i64; 5] = [-1; 5];

// 仅修复旧档的两种空值，已有槽位即使无效也不能导致其他副手错位。
fn building_assist_slots(state: &mut PlayerState) -> Option<([i64; 5], bool)> {
    let Some(value) = state.get(ASSIST_PATH) else {
        state.object_keys(&["building"])?;
        return Some((EMPTY_ASSIST_SLOTS, true));
    };
    let items = value.as_array()?;
    if items.is_empty() {
        return Some((EMPTY_ASSIST_SLOTS, true));
    }
    let mut slots = EMPTY_ASSIST_SLOTS;
    if items.len() != slots.len() {
        return None;
    }
    for (slot, item) in slots.iter_mut().zip(items) {
        *slot = item.as_i64().filter(|&id| id == -1 || id > 0)?;
    }
    if slots.iter().enumerate().any(|(index, id)| *id > 0 && slots[..index].contains(id)) {
        return None;
    }
    Some((slots, false))
}

pub fn initialize_building_assist_slots(state: &mut PlayerState) -> RuleResult<bool> {
    if !matches!(building_assist_slots(state), Some((_, true))) {
        return Ok(false);
    }
    Ok(state.set_value(ASSIST_PATH, serde_json::json!(EMPTY_ASSIST_SLOTS))?)
}

fn building_assist_slot_unlocked(state: &mut PlayerState, package: Option<&Package>, slot: usize) -> bool {
    let required = package
        .and_then(|pkg| pkg.root_record(BUILDING_TABLE, BUILDING_ROOT_CLASS))
        .and_then(|data| data.list("AssistantUnlock"))
        .filter(|levels| levels.len() == EMPTY_ASSIST_SLOTS.len())
        .and_then(|levels| levels.i64(slot))
        .filter(|level| *level > 0);
    let required = some_or!(required, return false);
    state.get(&["building", "roomSlots"]).and_then(|rooms| {
        let mut controls = rooms.as_object()?.values().filter(|room| room["roomId"] == "CONTROL");
        let control = controls.next()?;
        if controls.next().is_some() {
            return None;
        }
        Some(dtnext_rules_base::construction::completed_slot_level(
            control["state"].as_i64()?, control["level"].as_i64()?,
        ))
    }).is_some_and(|level| level >= required)
}

fn set_building_assist_inner(
    state: &mut PlayerState,
    package: Option<&Package>,
    slot_type: i64,
    char_inst_id: i64,
    timing: Option<(&crate::BuildingConstants, i64)>,
) -> RuleResult<SetAssistOutcome> {
    if char_inst_id != -1 && (char_inst_id <= 0 || !char_inst_exists(state, char_inst_id)) {
        return Ok(SetAssistOutcome {
            changed: false,
            reject: Some(AssistReject::UnknownCharInst(char_inst_id)),
            settled_at: None,
        });
    }
    let Some((mut assist, _)) = building_assist_slots(state) else {
        return Ok(SetAssistOutcome { changed: false, reject: None, settled_at: None });
    };
    let Ok(slot) = usize::try_from(slot_type) else {
        return Ok(SetAssistOutcome { changed: false, reject: None, settled_at: None });
    };
    let Some(&previous) = assist.get(slot) else {
        return Ok(SetAssistOutcome { changed: false, reject: None, settled_at: None });
    };
    if previous == char_inst_id
        || (char_inst_id != -1 && !building_assist_slot_unlocked(state, package, slot))
    {
        return Ok(SetAssistOutcome { changed: false, reject: None, settled_at: None });
    }
    if char_inst_id != -1 {
        if let Some(existing) = assist.iter().position(|value| *value == char_inst_id) {
            assist[existing] = -1;
        }
    }
    assist[slot] = char_inst_id;
    let settled_at = timing.map(|(constants, now)| {
        crate::accrue::settle_assist_change(state, constants, package, char_inst_id, now)
    }).transpose()?;
    state.set_value(ASSIST_PATH, serde_json::json!(assist))?;
    if let Some(package) = package {
        dtnext_rules_core::mission::on_set_building_assist(state, package)?;
    }
    Ok(SetAssistOutcome { changed: true, reject: None, settled_at })
}
