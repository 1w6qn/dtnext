use dtnext_data::Package;
use dtnext_rules_core::stage::STAGE_TABLE;
use dtnext_rules_core::reward::RewardBundle;
use dtnext_state::PlayerState;
use serde_json::Value;

use crate::RuleError;
use dtnext_rules_core::stage::{COMPLETE_STATE, StandardBattleStage};

use super::content::{ORIGINAL, TYPE, charm, constants, random_stage_charms};
use super::{
    EXT, active_id, archive_open, archived, grant_tutorial_charm, initialize, random_seed,
    read_list, stage_state, validate_squad,
};

pub(crate) fn stage_available(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage: &StandardBattleStage,
) -> bool {
    if !super::is_stage(&stage.stage_id) {
        return true;
    }
    if archived(package, now) {
        return archive_open(state, package, now);
    }
    let Some(id) = active_id(package, now) else {
        return false;
    };
    let Some(suffix) = stage.zone_id.split_once('_').map(|(_, suffix)| suffix) else {
        return false;
    };
    let base = stage.stage_id.trim_end_matches("#f#");
    let sub = matches!(base, "act12side_s03" | "act12side_s04");
    let zone = format!(
        "{id}_{}",
        if sub && id == ORIGINAL {
            "zone2"
        } else {
            suffix
        }
    );
    let open = package
        .record("zone_table", "ZoneValidInfo", &zone)
        .and_then(|row| row.i64("StartTs"))
        .is_some_and(|start| now >= start);
    if !open {
        return false;
    }
    if let Some(row) = constants(package, id) {
        if row.str("FogStageId") == Some(base) {
            return row.i64("FogUnlockTs").is_some_and(|start| now >= start)
                && row
                    .str("FogUnlockStageId")
                    .is_some_and(|pre| stage_state(state, pre) >= 2);
        }
    }
    match fog_config(package, base) {
        Some((_, row)) => {
            state.contains(&["dungeon", "stages", base])
                || row.str("UnlockItemId").is_some_and(|key| {
                    state.inventory_count(key) >= row.i64("UnlockItemNum").unwrap_or(1)
                })
        }
        None => true,
    }
}

pub(super) fn fog_config<'a>(
    package: &'a Package,
    stage: &str,
) -> Option<(&'static str, dtnext_data::Record<'a>)> {
    let lock = match stage {
        "act12side_s01" | "act12side_lock01" => "act12side_lock01",
        "act12side_s02" | "act12side_lock02" => "act12side_lock02",
        "act12side_s03" | "act12side_lock03" => "act12side_lock03",
        "act12side_s04" | "act12side_lock04" => "act12side_lock04",
        _ => return None,
    };
    Some((lock, package.record(STAGE_TABLE, "StageFogInfo", lock)?))
}

pub(crate) fn battle_charms(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage: &str,
    is_replay: bool,
) -> Vec<String> {
    if !stage.starts_with("act12side_") {
        return Vec::new();
    }
    if let Some(tutorial) = active_id(package, now)
        .and_then(|id| constants(package, id))
        .filter(|row| row.str("CharmRepoUnlockStageId") == Some(stage))
        .and_then(|row| row.str("AutoGetCharmId"))
    {
        return vec![tutorial.to_owned()];
    }
    let charms = if is_replay {
        read_list(state, &[crate::ext::EXT, EXT, "replayCharms", stage])
    } else {
        read_list(state, &["charm", "squad"])
    };
    if validate_squad(state, package, &charms).is_ok() {
        charms
    } else {
        Vec::new()
    }
}

pub(crate) fn on_battle_start(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage: &str,
    practice: bool,
) -> Result<(), RuleError> {
    if let Some(id) = active_id(package, now).filter(|_| !practice) {
        if constants(package, id).and_then(|row| row.str("CharmRepoUnlockStageId")) == Some(stage) {
            initialize(state, package, id)?;
            grant_tutorial_charm(state, package, now, id)?;
        }
    }
    Ok(())
}

pub(crate) fn on_battle(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    battle: &super::mission::Battle<'_>,
) -> Result<(), RuleError> {
    let id = battle.activity_id;
    initialize(state, package, id)?;
    if battle.complete_state >= 2 && super::repo_unlocked(state, package, id) {
        grant_tutorial_charm(state, package, now, id)?;
    }
    if constants(package, id).and_then(|row| row.str("FogStageId")) == Some(battle.stage_id) {
        let path = ["activity", TYPE, id, "campaignCnt"];
        let best = state
            .get_i64(&path)
            .unwrap_or_default()
            .max(battle.kills.clamp(0, 400));
        state.set_i64(&path, best)?;
    }
    super::mission::record_battle(state, package, battle)
}

// CN Penguin Stats 的分关样本频率，万分比：低、中、镀膜装置、翡翠庭院。
const ORIGINAL_RATES: [[u64; 4]; 9] = [
    [2527, 666, 0, 177],
    [2449, 751, 0, 144],
    [2625, 561, 95, 108],
    [3533, 659, 0, 120],
    [3600, 800, 0, 105],
    [3663, 869, 134, 94],
    [5125, 1314, 0, 294],
    [4943, 1499, 0, 203],
    [5168, 1087, 187, 187],
];
const RERUN_RATES: [[u64; 4]; 9] = [
    [3478, 652, 0, 217],
    [1143, 2000, 0, 286],
    [3890, 720, 202, 29],
    [3462, 1731, 0, 385],
    [4390, 1463, 0, 488],
    [5070, 1154, 245, 35],
    [7873, 1691, 0, 218],
    [7780, 1948, 0, 174],
    [8194, 1438, 258, 65],
];

pub(crate) fn adjust_drops(
    package: &Package,
    activity_id: Option<&str>,
    stage: &StandardBattleStage,
    victory: i64,
    battle_id: &str,
    first: &mut Vec<RewardBundle>,
    normal: &mut Vec<RewardBundle>,
) {
    if !super::is_stage(&stage.stage_id) {
        return;
    }
    let Some(id) = activity_id else {
        first.retain(|reward| reward.item_type != "CHARM");
        normal.retain(|reward| reward.item_type != "CHARM");
        return;
    };
    if victory != COMPLETE_STATE {
        normal.retain(|reward| reward.item_type != "CHARM");
        return;
    }
    let Some(index) = stage
        .stage_id
        .strip_prefix("act12side_")
        .and_then(|suffix| suffix.parse::<usize>().ok())
        .filter(|index| (1..=9).contains(index))
    else {
        return;
    };
    let rates = if id == ORIGINAL {
        ORIGINAL_RATES
    } else {
        RERUN_RATES
    };
    let mut seed = random_seed(battle_id, &stage.stage_id, 0);
    let mut roll = crate::random::next_u64(&mut seed) % 10_000;
    let tier = rates[index - 1].into_iter().position(|rate| {
        if roll < rate {
            true
        } else {
            roll -= rate;
            false
        }
    });
    let Some(tier) = tier else {
        return;
    };
    let choices: Vec<_> = random_stage_charms(package, id, &stage.stage_id)
        .into_iter()
        .filter(|item| match tier {
            0 | 1 => {
                charm(package, item).and_then(|row| row.i64("Rarity")) == Some(tier as i64 + 1)
            }
            2 => *item == "trap_oxygen_3",
            _ => *item == "charm_coin_4",
        })
        .collect();
    if !choices.is_empty() {
        let index = (crate::random::next_u64(&mut seed) % choices.len() as u64) as usize;
        normal.push(RewardBundle::new(choices[index], 1, "CHARM"));
    }
}

pub(crate) fn record_replay_charms(
    state: &mut PlayerState,
    stage: &str,
    pending: &Value,
) -> Result<(), RuleError> {
    if stage.starts_with("act12side_") {
        let charms = pending.get("act12Charms").filter(|value| value.is_array());
        if let Some(charms) = charms {
            crate::ext::ext_set(state, &[EXT, "replayCharms", stage], charms.clone())?;
        }
    }
    Ok(())
}
