use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::stage_cleared;
use crate::activity_checkin::year5;
use super::{fifth_anniv_archive, fifth_anniv_explore};

pub use year5::chapter_ready as needs_refresh;

pub use fifth_anniv_archive::{archive_claim, archive_enter, ArchiveClaim, ArchiveEnter};
pub use fifth_anniv_explore::{
    explore_all, explore_event, explore_give_up, explore_init, explore_pass, explore_settle,
    explore_single, explore_target, EventResult, ExploreAll, ExploreEvent, ExploreGiveUp,
    ExploreInit, ExplorePass, ExploreSettle, ExploreSingle, ExploreTarget,
};

pub struct Rewards<T> {
    pub reward: Vec<T>,
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    if needs_refresh(state, package, now) {
        super::special_story::refresh(state, package, now, Some(year5::ZONE_ID), None)?;
        fifth_anniv_explore::refresh(state, package, now)?;
        fifth_anniv_archive::refresh(state, package, now)?;
    }
    Ok(())
}

pub(super) fn check_open(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    claiming: bool,
) -> RuleResult<bool> {
    let chapter_ready = needs_refresh(state, package, now);
    if !chapter_ready && !(claiming && late_claim(state, package, now)) {
        return Err(RuleError::bad_request("慈悲灯塔尚未开放"));
    }
    Ok(chapter_ready)
}

fn late_claim(state: &mut PlayerState, package: &Package, now: i64) -> bool {
    package
        .activity_info(year5::ID)
        .is_some_and(|row| {
            row.i64("EndTime").is_some_and(|end| now > end)
                && row.i64("RewardEndTime").is_some_and(|end| now <= end)
        })
        && stage_cleared(state, year5::LIMITED_ENTRY)
}

pub(crate) fn on_battle_clear(
    state: &mut PlayerState,
    package: &Package,
    battle: &crate::activities::shared::battle::GrantedBattle<'_>,
) -> RuleResult<bool> {
    let before = state.version();
    let now = battle.now;
    super::special_story::refresh(state, package, now, Some(year5::ZONE_ID), Some(battle))?;
    if needs_refresh(state, package, now) {
        fifth_anniv_explore::refresh(state, package, now)?;
        fifth_anniv_archive::refresh(state, package, now)?;
    }
    Ok(state.version() != before)
}
