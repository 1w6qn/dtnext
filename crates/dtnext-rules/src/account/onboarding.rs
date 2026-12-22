use dtnext_rules_core::prelude::*;
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
use dtnext_rules_core::gamedata;
use dtnext_state::WalletCurrency;
use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE};
use crate::{char_grant, home, user_profile};
pub use crate::onboarding_phase::{mark_new, pending, started};

const AMIYA: &str = "char_002_amiya";

// 旧档可能已完成引导却缺少展示数据，仅补默认值。
pub(crate) fn recover_appearance(state: &mut PlayerState, package: &Package) -> RuleResult {
    if !started(state) {
        return Ok(());
    }
    let ts = some_or!(state.get_i64(&["status", "registerTs"]).filter(|ts| *ts > 0), return Ok(()));
    if state.get_str(&["background", "selected"]).as_deref() == Some("bg_black")
        || state.get_str(&["homeTheme", "selected"]).as_deref() == Some("default")
        || !state.contains(&["nameCardStyle"])
    {
        home::initialize_starter_appearance(state, package, ts)?;
    }
    user_profile::initialize_default_avatars(state, package, ts)
}

// 历史名单从 1 开始编号，重建会覆盖存档修复已补入的初始干员。
fn starter_roster(state: &mut PlayerState) -> bool {
    let chars = state.object_len(&["troop", "chars"]);
    let dex = state.object_len(&["dexNav", "character"]);
    let existing = state.get_i64(&["dexNav", "character", AMIYA, "charInstId"]);
    match (chars, dex, existing) {
        (Some(0), Some(0), None) => true,
        (Some(0), None, None) => !state.contains(&["dexNav", "character"]),
        (Some(1), Some(1), Some(id)) if id > 0 => {
            let key = id.to_string();
            state.get_str(&["troop", "chars", &key, "charId"]).as_deref() == Some(AMIYA)
                && state.get_i64(&["troop", "chars", &key, "instId"]) == Some(id)
                && state.get_i64(&["troop", "chars", &key, "gainTime"])
                    == state.get_i64(&["status", "registerTs"])
        }
        _ => false,
    }
}

pub fn initialize(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    if !pending(state) {
        return Ok(());
    }
    // A client that already played through a different entry must not be reset.
    let stages = state.get(&["dungeon", "stages"]).unwrap_or_default();
    let progressed = stages.object_entries().any(|(_, stage)| {
        ["state", "startTimes", "completeTimes"]
            .iter()
            .any(|key| stage[*key].as_i64().is_some_and(|value| value > 0))
    });
    if progressed
        || state.get_i64(&["status", "level"]) != Some(1)
        || state.get_i64(&["status", "exp"]).is_some_and(|exp| exp > 0)
        || state.get_i64(&["status", "registerTs"]) != Some(1_700_000_000)
        || state.get_str(&["status", "nickName"]).as_deref() != Some("Doctor")
        || !starter_roster(state)
    {
        return crate::onboarding_phase::clear(state);
    }
    let levels = gamedata::player_levels(package);
    let Some(ap) = levels.as_ref().as_ref().and_then(|curve| curve.ap(1)) else { return Ok(()) };
    let Some(data) = gamedata::root(package) else { return Ok(()) };
    let Some((gold, shards)) = data.native_enum_i32("InitPlayerGold")
        .zip(data.native_enum_i32("InitPlayerDiamondShard"))
        .filter(|&(gold, shards)| gold >= 0 && shards >= 0)
    else { return Ok(()) };
    let Some(list) = data.list("InitCharIdList") else { return Ok(()) };
    let Some(ids) = (0..list.len()).map(|index| list.str(index)).collect::<Option<Vec<_>>>()
    else { return Ok(()) };
    let distinct: std::collections::BTreeSet<_> = ids.iter().copied().collect();
    if distinct.len() != ids.len()
        || !distinct.contains(AMIYA)
        || ids.iter().any(|id| !package.record(CHARACTER_TABLE, CHARS_CONTAINER, id)
            .is_some_and(|record| record.native_bool("IsNotObtainable") == Some(false)))
        || package.record(STAGE_TABLE, STAGES_CONTAINER, "main_00-01").is_none()
        || home::starter_appearance(package).is_none()
    {
        return Ok(());
    }
    char_grant::seed_starting_roster(state, package, now, &ids)?;
    let instance = state.get_i64(&["dexNav", "character", AMIYA, "charInstId"])
        .filter(|&id| id > 0).or_internal("开局所需阿米娅数据缺失")?;
    let inst = instance.to_string();
    RuleError::internal_if(
        state.get_str(&["troop", "chars", &inst, "charId"]).as_deref() != Some(AMIYA),
        "开局阿米娅与图鉴实例不一致",
    )?;
    for (currency, initial) in [(WalletCurrency::Gold, gold), (WalletCurrency::DiamondShard, shards)] {
        if initial > 0 && state.wallet_balance(currency) == 0 {
            state.wallet_set(currency, initial)?;
        }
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
            let actual = state.wallet_balance(WalletCurrency::Ap);
            state.wallet_set(WalletCurrency::Ap, actual.max(val))?;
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
    home::initialize_starter_appearance(state, package, now)?;
    user_profile::initialize_default_avatars(state, package, now)?;
    crate::recruit::mark_initial_tags_pending(state)?;
    crate::onboarding_phase::mark_started(state)
}
