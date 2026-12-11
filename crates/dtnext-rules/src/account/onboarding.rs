//! First authenticated full sync for a fresh, unseeded game role.
use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{Value, json};

use crate::{RuleError, battle, char_grant};

const PHASE: &[&str] = &["dnExt", "onboarding", "phase"];
const PENDING: i64 = 1;
const STARTED: i64 = 2;
const AMIYA: &str = "char_002_amiya";

pub fn mark_new(state: &mut PlayerState) -> Result<(), RuleError> {
    if !state.contains(PHASE) {
        state.set_i64(PHASE, PENDING)?;
    }
    Ok(())
}

pub fn pending(state: &mut PlayerState) -> bool {
    state.get_i64(PHASE) == Some(PENDING)
}

pub fn started(state: &mut PlayerState) -> bool {
    state.get_i64(PHASE) == Some(STARTED)
}

pub fn initialize(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    if !pending(state) {
        return Ok(());
    }
    // A client that already played through a different entry must not be reset.
    let stages = state.get(&["dungeon", "stages"]).unwrap_or_default();
    let progressed = stages.as_object().into_iter().flatten().any(|(_, stage)| {
        ["state", "startTimes", "completeTimes"]
            .iter()
            .any(|key| stage[*key].as_i64().is_some_and(|value| value > 0))
    });
    if progressed
        || state.get_i64(&["status", "level"]) != Some(1)
        || state.get_i64(&["status", "registerTs"]) != Some(1_700_000_000)
        || state.get_str(&["status", "nickName"]).as_deref() != Some("Doctor")
    {
        state.remove_value(PHASE)?;
        return Ok(());
    }
    let Some(ap) = package
        .root_record(battle::GAME_DATA_TABLE, battle::GAME_DATA_CLASS)
        .and_then(|row| row.list(battle::PLAYER_AP_MAP))
        .and_then(|ap| ap.i64(0))
        .filter(|ap| *ap > 0)
        .or_else(|| {
            package
                .tables
                .get(battle::GAME_DATA_TABLE)
                .and_then(|table| table.json.as_deref())
                .and_then(|bytes| dtnext_json::from_slice::<Value>(bytes).ok())
                .and_then(|root| root["playerApMap"][0].as_i64())
                .filter(|ap| *ap > 0)
        })
    else {
        // Partial development packages remain usable without claiming official initialization.
        return Ok(());
    };
    if package
        .record("stage_table", "Stages", "main_00-01")
        .is_none()
    {
        return Ok(());
    }
    let existing = state.get_i64(&["dexNav", "character", AMIYA, "charInstId"]);
    let instance = match existing {
        Some(instance) if instance > 0 => instance,
        _ if char_grant::seed_history_roster(state, package, now, std::iter::once(AMIYA))? == 1 => {
            1
        }
        _ => return Err(RuleError::internal("开局所需阿米娅数据缺失")),
    };
    let inst = instance.to_string();
    if state
        .get_str(&["troop", "chars", &inst, "charId"])
        .as_deref()
        != Some(AMIYA)
    {
        return Err(RuleError::internal("开局阿米娅与图鉴实例不一致"));
    }
    state.set_i64(&["troop", "chars", &inst, "gainTime"], now)?;
    for (key, val) in [
        ("registerTs", now),
        ("currentTs", now),
        ("lastOnlineTs", now),
        ("lastApAddTime", now),
        ("ap", ap),
        ("maxAp", ap),
    ] {
        if key == "ap" {
            state.wallet_set(dtnext_state::WalletCurrency::Ap, val)?;
        } else {
            state.set_i64(&["status", key], val)?;
        }
    }
    // The native controller opens its naming screen only before a nickname exists.
    state.set_value(&["status", "nickName"], json!(""))?;
    for (id, placeholder) in [("2001", 10), ("30011", 5)] {
        if state.get_i64(&["inventory", id]) == Some(placeholder) {
            state.inventory_remove(id)?;
        }
    }
    crate::business_card::initialize_default(state, package, now)?;
    crate::home::initialize_backgrounds(state, package, now)?;
    state.set_i64(PHASE, STARTED)?;
    Ok(())
}
