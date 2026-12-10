use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::{RuleError, battle};

/// 首开与复刻共享关卡 ID，开放分区仍按所选期次读取。
pub(in crate::activities) fn edition_suffix<'a>(
    value: &'a str,
    original: &str,
    rerun: &str,
) -> Option<&'a str> {
    value
        .strip_prefix(original)
        .or_else(|| value.strip_prefix(rerun))
}

pub(in crate::activities) fn edition_zone_open(
    package: &Package,
    stage: &str,
    edition: &str,
    original: &str,
    rerun: &str,
    now: i64,
) -> bool {
    package
        .record("stage_table", "Stages", stage)
        .and_then(|row| row.str("ZoneId"))
        .and_then(|zone| edition_suffix(zone, original, rerun))
        .and_then(|suffix| {
            package.record("zone_table", "ZoneValidInfo", &format!("{edition}{suffix}"))
        })
        .is_some_and(|zone| {
            matches!((zone.i64("StartTs"), zone.i64("EndTs")),
            (Some(start), Some(end)) if (start..=end).contains(&now))
        })
}

pub(in crate::activities) fn archive_open(package: &Package, retro: &str, now: i64) -> bool {
    package
        .record("retro_table", "RetroActList", retro)
        .and_then(|row| row.i64("StartTime"))
        .is_some_and(|start| start > 0 && now >= start)
}

/// 调用者另外核对所属活动、当期窗口与玩家解锁。
pub(in crate::activities) fn archived_stage(
    package: &Package,
    retro: &str,
    stage: &str,
    now: i64,
) -> bool {
    archive_open(package, retro, now) && package.record("retro_table", "StageList", stage).is_some()
}

pub(in crate::activities) fn stage_state(state: &mut PlayerState, stage: &str) -> i64 {
    state
        .get_i64(&["dungeon", "stages", stage, "state"])
        .unwrap_or_default()
}

pub(in crate::activities) fn stage_cleared(state: &mut PlayerState, stage: &str) -> bool {
    stage_state(state, stage) >= 2
}

pub(in crate::activities) fn seed_stage_entries<'a>(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stages: impl IntoIterator<Item = &'a str>,
    mut can_open: impl FnMut(&mut PlayerState, &str) -> bool,
) -> Result<(), RuleError> {
    for id in stages {
        let path = ["dungeon", "stages", id];
        if !state.contains(&path) && can_open(state, id) {
            seed_resolved_stage(state, id, |_| battle::resolve_stage_at(package, id, now))?;
        }
    }
    Ok(())
}

pub(in crate::activities) fn seed_resolved_stage(
    state: &mut PlayerState,
    id: &str,
    resolve: impl FnOnce(&mut PlayerState) -> Option<battle::StandardBattleStage>,
) -> Result<(), RuleError> {
    if resolve(state)
        .is_some_and(|stage| battle::stage_conditions_satisfied(state, &stage.unlock_conditions))
    {
        state.set_value(&["dungeon", "stages", id], battle::default_stage_state(id))?;
    }
    Ok(())
}
