use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::{main_entry_cleared, retro};
use dtnext_rules_core::stage::{StandardBattleStage, resolve_stage, stage_conditions_satisfied};
use crate::activities::shared::stages::{resolve_player_stage_at, resolve_stage_at};

pub(in crate::activities) struct SideStoryStages {
    pub prefix: &'static str,
    pub retro: &'static str,
    pub active_id: fn(&Package, i64) -> Option<&str>,
    pub allowed: Option<fn(&mut PlayerState, &str, bool) -> bool>,
}

impl SideStoryStages {
    pub fn belongs(&self, stage: &str) -> bool {
        stage.starts_with(self.prefix)
    }

    pub fn is_retro(&self, package: &Package, stage: &str, now: i64) -> bool {
        self.belongs(stage) && retro::stage_archive(package, stage, now) == Some(self.retro)
    }

    pub fn edition_zone(&self, package: &Package, zone: &str, now: i64) -> Option<String> {
        let edition = (self.active_id)(package, now)?;
        let (_, suffix) = zone.split_once('_')?;
        Some(format!("{edition}_{suffix}"))
    }

    pub fn open(&self, package: &Package, stage: &str, now: i64) -> Option<bool> {
        if !self.belongs(stage) {
            return None;
        }
        let zone = package.stage(stage)?.str("ZoneId")?;
        Some(match self.edition_zone(package, zone, now) {
            Some(id) => package.zone_valid_info(&id).is_some_and(|zone| valid_at(zone, now)),
            None => self.is_retro(package, stage, now),
        })
    }

    pub fn player_open(&self, state: &mut PlayerState, package: &Package, stage: &str, now: i64) -> bool {
        if !self.belongs(stage) {
            return true;
        }
        let archived = self.is_retro(package, stage, now);
        main_entry_cleared(state)
            && (!archived || retro::block_open(state, self.retro))
            && self.allowed.is_none_or(|allowed| allowed(state, stage, archived))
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

pub(in crate::activities) fn valid_at(row: Record<'_>, now: i64) -> bool {
    matches!((row.i64("StartTs"), row.i64("EndTs")),
        (Some(start), Some(end)) if (start..=end).contains(&now))
}

pub(in crate::activities) fn stage_valid(package: &Package, stage: &str, now: i64) -> bool {
    package
        .stage_valid_info(stage)
        .is_some_and(|row| valid_at(row, now))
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
    stages: impl IntoIterator<Item = &'a str>,
    open: impl Fn(&str) -> bool,
) -> RuleResult {
    seed_missing_entries(state, stages, |_, id| {
        open(id).then(|| resolve_stage(package, id)).flatten()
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
