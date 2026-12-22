use crate::battle::activity::{DropRound, Drops};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::stage::STAGE_TABLE;
use dtnext_rules_core::stage::StandardBattleStage;
use super::content::{ORIGINAL, TYPE, constants};
use super::{
    EXT, active_id, archive_open, archived, grant_tutorial_charm, initialize,
    read_list, stage_cleared, validate_squad,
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
    let id = some_or!(active_id(package, now), return false);
    let suffix = some_or!(stage.zone_id.split_once('_').map(|(_, suffix)| suffix), return false);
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
                    .is_some_and(|pre| stage_cleared(state, pre));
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
) -> RuleResult {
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
) -> RuleResult {
    let id = battle.activity_id;
    initialize(state, package, id)?;
    if battle.complete_state >= 2 && super::repo_unlocked(state, package, id) {
        grant_tutorial_charm(state, package, now, id)?;
    }
    if constants(package, id).and_then(|row| row.str("FogStageId")) == Some(battle.stage_id) {
        let path = ["activity", TYPE, id, "campaignCnt"];
        let best = state.get_i64_or_zero(&path)
            .max(battle.kills.clamp(0, 400));
        state.set_i64(&path, best)?;
    }
    super::mission::record_battle(state, package, battle)
}

pub(crate) fn adjust_drops(
    DropRound { stage, .. }: DropRound<'_>,
    Drops { first, normal, .. }: &mut Drops,
    activity_id: Option<&str>,
) {
    if super::is_stage(&stage.stage_id) && activity_id.is_none() {
        first.retain(|reward| reward.item_type != "CHARM");
        normal.retain(|reward| reward.item_type != "CHARM");
    }
    // 原包仅列可掉落的收藏品，没有各关随机分布。不抽取样本频率替身。
}

pub(crate) fn record_replay_charms(
    state: &mut PlayerState,
    stage: &str,
    pending: &Value,
) -> RuleResult {
    if stage.starts_with("act12side_") {
        let charms = pending.get("act12Charms").filter(|value| value.is_array());
        if let Some(charms) = charms {
            crate::ext::ext_set(state, &[EXT, "replayCharms", stage], charms.clone())?;
        }
    }
    Ok(())
}
