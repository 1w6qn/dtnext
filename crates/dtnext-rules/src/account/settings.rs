//! 基建音乐与副手设置。业务拒绝使用固定契约文案，越界副手位不扩展存档数组。

use dtnext_data::{Package, Record};
use dtnext_rules_core::tables::{BUILDING_ROOT_CLASS, BUILDING_TABLE};
use dtnext_state::PlayerState;
use serde_json::Value;

use crate::RuleError;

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

pub fn music_known(package: &Package, music_id: &str) -> bool {
    music_record(package, music_id).is_some()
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

/// /building/changeBGM：只允许已解锁曲目；试听不会走此路由。
pub fn change_bgm(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    music_id: &str,
) -> Result<ChangeBgmOutcome, RuleError> {
    let Some(row) = package.and_then(|pkg| music_record(pkg, music_id)) else {
        return Ok(ChangeBgmOutcome {
            changed: false,
            reject: Some(ChangeBgmReject::UnknownMusic),
        });
    };
    let already_unlocked = state
        .get(&["building", "music", "state", music_id])
        .and_then(|entry| entry.get("unlock").and_then(Value::as_bool))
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

/// troop.chars 里是否有该实例（只取键名，不克隆整棵子树）。
pub fn char_inst_exists(state: &mut PlayerState, inst_id: i64) -> bool {
    let Some(keys) = state.object_keys(&["troop", "chars"]) else {
        return false;
    };
    keys.iter().any(|key| key.parse::<i64>() == Ok(inst_id))
}

/// 仅更新副手名单，跳过信赖结算。
pub fn set_building_assist(
    state: &mut PlayerState,
    package: Option<&Package>,
    slot_type: i64,
    char_inst_id: i64,
) -> Result<SetAssistOutcome, RuleError> {
    set_building_assist_inner(state, package, slot_type, char_inst_id, None)
}

/// 实时换人先结算旧名单，再写入副手位（-1 清空）。
pub fn set_building_assist_at(
    state: &mut PlayerState,
    package: Option<&Package>,
    constants: &crate::BuildingConstants,
    now: i64,
    slot_type: i64,
    char_inst_id: i64,
) -> Result<SetAssistOutcome, RuleError> {
    set_building_assist_inner(state, package, slot_type, char_inst_id, Some((constants, now)))
}

const ASSIST_PATH: &[&str] = &["building", "assist"];
const EMPTY_ASSIST_SLOTS: [i64; 5] = [-1; 5];

// Only the two legacy empty forms are safe to materialize. In particular, an
// invalid value in an existing slot must never move another slot's assignment.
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

/// Restore the empty native slot list as part of the account sync transaction.
pub fn initialize_building_assist_slots(state: &mut PlayerState) -> Result<bool, RuleError> {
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
    let Some(required) = required else {
        return false;
    };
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
) -> Result<SetAssistOutcome, RuleError> {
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


#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture(assist: Option<Value>, level: i64) -> PlayerState {
        let mut data = json!({
            "building":{"roomSlots":{"center":{"roomId":"CONTROL","state":2,"level":level}}},
            "troop":{"chars":{"1":{},"2":{}}}
        });
        if let Some(assist) = assist {
            data["building"]["assist"] = assist;
        }
        PlayerState::from_save_str(&data.to_string()).unwrap()
    }

    #[test]
    fn building_assist_seed_and_repair_only_legacy_empty_shapes() {
        let mut new_player = PlayerState::default_minimal();
        assert_eq!(new_player.get(ASSIST_PATH), Some(json!(EMPTY_ASSIST_SLOTS)));
        assert!(!initialize_building_assist_slots(&mut new_player).unwrap());
        for assist in [None, Some(json!([]))] {
            let mut old = fixture(assist, 5);
            assert!(initialize_building_assist_slots(&mut old).unwrap());
            assert_eq!(old.get(ASSIST_PATH), Some(json!(EMPTY_ASSIST_SLOTS)));
            assert!(!initialize_building_assist_slots(&mut old).unwrap());
            assert_eq!(old.persist_dirty_partitions(), ["building"]);
        }
        for assist in [
            json!([1,-1,-1,-1,2]), json!(null), json!({"0":1}), json!([1,-1]),
            json!([-1,"2",-1,-1,1]), json!([-1,-1,-1,-1,0]), json!([1,-1,-1,-1,1]),
        ] {
            let mut old = fixture(Some(assist.clone()), 5);
            assert!(!initialize_building_assist_slots(&mut old).unwrap());
            assert_eq!(old.get(ASSIST_PATH), Some(assist));
        }
        let mut missing = PlayerState::from_save_str("{}").unwrap();
        assert!(!initialize_building_assist_slots(&mut missing).unwrap());
        assert_eq!(missing.get(&["building"]), None);
    }

    #[test]
    #[ignore = "requires the current installed resource package"]
    fn building_assist_timed_assignment_and_slot_gates() {
        let path = std::env::var_os("DTNEXT_ASSIST_TEST_PACKAGE").unwrap();
        let package = Package::open_tables(path, &[BUILDING_TABLE]).unwrap();
        let table = package.root_record(BUILDING_TABLE, BUILDING_ROOT_CLASS).unwrap();
        let unlock = table.list("AssistantUnlock").unwrap();
        assert_eq!((0..unlock.len()).map(|i| unlock.i64(i).unwrap()).collect::<Vec<_>>(), [1,1,3,4,5]);
        let pkg = Some(&package);
        let constants = crate::BuildingConstants::default();
        let mut old = fixture(None, 1);
        for (slot, id) in [(-1,1), (5,1), (2,1), (0,-1), (0,987), (0,0)] {
            assert!(!set_building_assist_at(&mut old, pkg, &constants, 1_999, slot, id).unwrap().changed);
            assert_eq!(old.get(ASSIST_PATH), None);
        }
        assert!(!set_building_assist_at(&mut old, None, &constants, 1_999, 0, 1).unwrap().changed);
        assert_eq!(old.get(ASSIST_PATH), None);
        let first = set_building_assist_at(&mut old, pkg, &constants, 2_000, 1, 1).unwrap();
        assert!(first.changed);
        assert_eq!(first.settled_at, Some(2_000));
        let delta: Value = serde_json::from_str(&old.take_delta_json().unwrap()).unwrap();
        assert_eq!(delta["playerDataDelta"]["modified"]["building"]["assist"], json!([-1,1,-1,-1,-1]));
        let mut old = PlayerState::from_parts(old.snapshot_partitions(true)).unwrap();
        let repeat = set_building_assist_at(&mut old, pkg, &constants, 2_010, 1, 1).unwrap();
        assert!(!repeat.changed);
        assert_eq!(repeat.settled_at, None);
        assert_eq!(old.get(ASSIST_PATH), Some(json!([-1,1,-1,-1,-1])));
        assert_eq!(old.get(&["dnExt", "building", "assistReport"]), None);
        let clear = set_building_assist_at(&mut old, pkg, &constants, 2_020, 1, -1).unwrap();
        assert!(clear.changed);
        assert_eq!(clear.settled_at, Some(2_020));
        assert_eq!(old.get(ASSIST_PATH), Some(json!(EMPTY_ASSIST_SLOTS)));
        assert!(set_building_assist(&mut old, pkg, 1, 1).unwrap().changed);
        assert!(set_building_assist(&mut old, pkg, 0, 1).unwrap().changed);
        assert_eq!(old.get(ASSIST_PATH), Some(json!([1,-1,-1,-1,-1])));
        old.set_i64(&["building","roomSlots","center","level"], 3).unwrap();
        old.set_i64(&["building","roomSlots","center","state"], 1).unwrap();
        assert!(!set_building_assist(&mut old, pkg, 2, 2).unwrap().changed);
        old.set_i64(&["building","roomSlots","center","state"], 2).unwrap();
        assert!(set_building_assist(&mut old, pkg, 2, 2).unwrap().changed);
        assert!(!set_building_assist(&mut old, pkg, 3, 2).unwrap().changed);
        let mut invalid = fixture(Some(json!([-1,"2",-1,-1,1])), 5);
        assert!(!set_building_assist(&mut invalid, pkg, 0, 2).unwrap().changed);
        assert_eq!(invalid.get(ASSIST_PATH), Some(json!([-1,"2",-1,-1,1])));
    }
}
