use dtnext_data::{Package, Record};
use dtnext_rules_core::stage::{STAGE_TABLE, STAGE_VALID_INFO_CONTAINER, STAGES_CONTAINER};
use dtnext_rules_core::tables::{RETRO_ACT_LIST, RETRO_STAGE_LIST, RETRO_TABLE};
use dtnext_state::PlayerState;

use crate::RuleError;
use dtnext_rules_core::stage::{StandardBattleStage, resolve_stage, stage_conditions_satisfied};
use crate::activities::shared::stages::{resolve_player_stage_at, resolve_stage_at};

pub(in crate::activities) enum Archive {
    Activity(&'static str),
    ListedStage(&'static str),
}

impl Archive {
    fn open(&self, package: &Package, stage: &str, now: i64) -> bool {
        match self {
            Self::Activity(id) => archive_open(package, id, now),
            Self::ListedStage(id) => {
                archive_open(package, id, now)
                    && package.record(RETRO_TABLE, RETRO_STAGE_LIST, stage).is_some()
            }
        }
    }
}

pub(in crate::activities) struct SideStoryStages {
    pub prefix: &'static str,
    pub zone_prefixes: [&'static str; 2],
    pub retro: Archive,
}

impl SideStoryStages {
    pub fn belongs(&self, stage: &str) -> bool {
        stage.starts_with(self.prefix)
    }

    pub fn is_retro<'a>(
        &self,
        package: &Package,
        stage: &str,
        now: i64,
        edition: impl FnOnce() -> Option<&'a str>,
    ) -> bool {
        self.belongs(stage) && edition().is_none() && self.retro.open(package, stage, now)
    }

    pub fn open<'a>(
        &self,
        package: &Package,
        stage: &str,
        now: i64,
        edition: impl FnOnce() -> Option<&'a str>,
    ) -> Option<bool> {
        if !self.belongs(stage) {
            return None;
        }
        let [first, second] = self.zone_prefixes;
        Some(match edition() {
            Some(id) => edition_zone_open(package, stage, id, first, second, now),
            None => self.retro.open(package, stage, now),
        })
    }
}

pub(in crate::activities) fn seed_open_entries<'a>(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stages: impl IntoIterator<Item = &'a str>,
    open: impl Fn(&Package, &str, i64) -> Option<bool>,
    player_open: impl Fn(&mut PlayerState, &Package, &str, i64) -> bool,
) -> Result<(), RuleError> {
    seed_stage_entries(state, package, now, stages, |state, id| {
        player_open(state, package, id, now) && open(package, id, now) == Some(true)
    })
}

/// 首开与复刻共享关卡 ID，开放分区仍按所选期次读取。
pub(in crate::activities) fn edition_suffix<'a>(
    value: &'a str,
    first: &str,
    second: &str,
) -> Option<&'a str> {
    value
        .strip_prefix(first)
        .or_else(|| value.strip_prefix(second))
}

pub(in crate::activities) fn valid_at(row: Record<'_>, now: i64) -> bool {
    matches!((row.i64("StartTs"), row.i64("EndTs")),
        (Some(start), Some(end)) if (start..=end).contains(&now))
}

pub(in crate::activities) fn stage_valid(package: &Package, stage: &str, now: i64) -> bool {
    package
        .record(STAGE_TABLE, STAGE_VALID_INFO_CONTAINER, stage)
        .is_some_and(|row| valid_at(row, now))
}

pub(in crate::activities) fn edition_zone_open(
    package: &Package,
    stage: &str,
    edition: &str,
    first: &str,
    second: &str,
    now: i64,
) -> bool {
    package
        .record(STAGE_TABLE, STAGES_CONTAINER, stage)
        .and_then(|row| row.str("ZoneId"))
        .and_then(|zone| edition_suffix(zone, first, second))
        .and_then(|suffix| {
            package.record("zone_table", "ZoneValidInfo", &format!("{edition}{suffix}"))
        })
        .is_some_and(|zone| valid_at(zone, now))
}

pub(in crate::activities) fn archive_open(package: &Package, retro: &str, now: i64) -> bool {
    package
        .record(RETRO_TABLE, RETRO_ACT_LIST, retro)
        .and_then(|row| row.i64("StartTime"))
        .is_some_and(|start| start > 0 && now >= start)
}

pub(in crate::activities) use dtnext_rules_core::activity::{stage_cleared, stage_state};

pub(in crate::activities) fn seed_stage_entries<'a>(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stages: impl IntoIterator<Item = &'a str>,
    mut can_open: impl FnMut(&mut PlayerState, &str) -> bool,
) -> Result<(), RuleError> {
    seed_missing_entries(state, stages, |state, id| {
        can_open(state, id).then(|| resolve_stage_at(package, id, now)).flatten()
    })
}

pub(in crate::activities) fn seed_player_entries<'a>(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stages: impl IntoIterator<Item = &'a str>,
) -> Result<(), RuleError> {
    seed_missing_entries(state, stages, |state, id| {
        resolve_player_stage_at(state, package, id, now).map(|(stage, _)| stage)
    })
}

pub(in crate::activities) fn seed_static_entries<'a>(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stages: impl IntoIterator<Item = &'a str>,
    open: impl Fn(&Package, &str, i64) -> bool,
) -> Result<(), RuleError> {
    seed_missing_entries(state, stages, |_, id| {
        open(package, id, now).then(|| resolve_stage(package, id)).flatten()
    })
}

fn seed_missing_entries<'a>(
    state: &mut PlayerState,
    stages: impl IntoIterator<Item = &'a str>,
    mut resolve: impl FnMut(&mut PlayerState, &str) -> Option<StandardBattleStage>,
) -> Result<(), RuleError> {
    for id in stages {
        if !state.contains(&["dungeon", "stages", id]) {
            seed_resolved_stage(state, id, |state| resolve(state, id))?;
        }
    }
    Ok(())
}

pub(in crate::activities) fn seed_resolved_stage(
    state: &mut PlayerState,
    id: &str,
    resolve: impl FnOnce(&mut PlayerState) -> Option<StandardBattleStage>,
) -> Result<(), RuleError> {
    if resolve(state)
        .is_some_and(|stage| stage_conditions_satisfied(state, &stage.unlock_conditions))
    {
        state.seed_dungeon_stage(id)?;
    }
    Ok(())
}
