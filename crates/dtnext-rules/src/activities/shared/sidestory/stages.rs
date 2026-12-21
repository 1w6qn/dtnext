use dtnext_rules_core::prelude::*;
use dtnext_rules_core::stage::{STAGE_TABLE, STAGE_VALID_INFO_CONTAINER, STAGES_CONTAINER};
use dtnext_rules_core::tables::{RETRO_STAGE_LIST, RETRO_TABLE};
use dtnext_rules_core::stage::{StandardBattleStage, resolve_stage, stage_conditions_satisfied};
use crate::activities::shared::stages::{resolve_player_stage_at, resolve_stage_at};

pub(in crate::activities) enum Archive {
    Activity(&'static str),
    ListedStage(&'static str),
    TimedStage(&'static str),
}

impl Archive {
    fn open(&self, package: &Package, stage: &str, now: i64) -> bool {
        match self {
            Self::Activity(id) => archive_open(package, id, now),
            Self::ListedStage(id) | Self::TimedStage(id) => {
                archive_open(package, id, now)
                    && package.record(RETRO_TABLE, RETRO_STAGE_LIST, stage).is_some()
                    && (matches!(self, Self::ListedStage(_))
                        || package.record(RETRO_TABLE, "StageValidInfo", stage).is_some_and(|row| {
                            matches!((row.i64("StartTs"), row.i64("EndTs")),
                                (Some(start), Some(end)) if start > 0 && now >= start && (end < 0 || now <= end))
                        }))
            }
        }
    }
}

pub(in crate::activities) struct SideStoryStages {
    pub prefix: &'static str,
    pub zone_prefixes: [&'static str; 2],
    pub retro: Archive,
    pub active_id: fn(&Package, i64) -> Option<&str>,
    pub entered: fn(&mut PlayerState) -> bool,
    pub allowed: fn(&mut PlayerState, &str, bool) -> bool,
}

impl SideStoryStages {
    pub fn belongs(&self, stage: &str) -> bool {
        stage.starts_with(self.prefix)
    }

    pub fn is_retro(&self, package: &Package, stage: &str, now: i64) -> bool {
        self.belongs(stage) && (self.active_id)(package, now).is_none() && self.retro.open(package, stage, now)
    }

    pub fn open(&self, package: &Package, stage: &str, now: i64) -> Option<bool> {
        if !self.belongs(stage) {
            return None;
        }
        let [first, second] = self.zone_prefixes;
        Some(match (self.active_id)(package, now) {
            Some(id) => edition_zone_open(package, stage, id, first, second, now),
            None => self.retro.open(package, stage, now),
        })
    }

    pub fn player_open(&self, state: &mut PlayerState, package: &Package, stage: &str, now: i64) -> bool {
        !self.belongs(stage)
            || ((self.entered)(state) && (self.allowed)(state, stage, self.is_retro(package, stage, now)))
    }

    pub fn restore_original_zone(&self, package: &Package, now: i64, stage: &mut StandardBattleStage) {
        let [original, rerun] = self.zone_prefixes;
        if self.belongs(&stage.stage_id) && (self.active_id)(package, now) == Some(original) {
            if let Some(suffix) = stage.zone_id.strip_prefix(rerun) {
                stage.zone_id = format!("{original}{suffix}");
            }
        }
    }

    pub fn seed_entries<'a>(
        &self,
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        stages: impl IntoIterator<Item = &'a str>,
    ) -> RuleResult {
        seed_stage_entries(state, package, now, stages, |state, id| {
            self.player_open(state, package, id, now) && self.open(package, id, now) == Some(true)
        })
    }
}

// 部分活动的数字开关只接受 1，不能使用兼容非零值的 retro::block_open。
pub(in crate::activities) fn archive_unlocked(state: &mut PlayerState, id: &str) -> bool {
    state.get(&["retro", "block", id, "open"])
        .is_some_and(|flag| flag == true || flag == 1)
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

fn edition_zone_open(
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

pub(in crate::activities) use dtnext_rules_core::activity::retro::archive_open;
pub(in crate::activities) use dtnext_rules_core::activity::{stage_cleared, stage_state};

pub(in crate::activities) fn seed_stage_entries<'a>(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stages: impl IntoIterator<Item = &'a str>,
    mut can_open: impl FnMut(&mut PlayerState, &str) -> bool,
) -> RuleResult {
    seed_missing_entries(state, stages, |state, id| {
        can_open(state, id).then(|| resolve_stage_at(package, id, now)).flatten()
    })
}

pub(in crate::activities) fn seed_player_entries<'a>(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stages: impl IntoIterator<Item = &'a str>,
) -> RuleResult {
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
) -> RuleResult {
    seed_missing_entries(state, stages, |_, id| {
        open(package, id, now).then(|| resolve_stage(package, id)).flatten()
    })
}

fn seed_missing_entries<'a>(
    state: &mut PlayerState,
    stages: impl IntoIterator<Item = &'a str>,
    mut resolve: impl FnMut(&mut PlayerState, &str) -> Option<StandardBattleStage>,
) -> RuleResult {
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
) -> RuleResult {
    if resolve(state)
        .is_some_and(|stage| stage_conditions_satisfied(state, &stage.unlock_conditions))
    {
        state.seed_dungeon_stage(id)?;
    }
    Ok(())
}
