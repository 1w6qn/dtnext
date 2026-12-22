use crate::battle::activity::{DropRound, Drops};
use dtnext_rules_core::prelude::*;
use crate::activities::shared::sidestory::battle as side_battle;
use crate::activities::shared::sidestory::{self, Archive};
use super::{
    FAVOR_CHARACTERS, MAIN_ENTRY, ORIGINAL, RERUN, RETRO, content, edition_at, passed,
    shop_currency,
};

const PREFIX: &str = "act44side_";

pub(super) fn archive_open(package: &Package, now: i64) -> bool {
    sidestory::archive_open(package, RETRO, now)
}

crate::activities::shared::sidestory::story_stages! {
    PREFIX, [ORIGINAL, RERUN], Archive::ListedStage(RETRO);
    active: |pkg, now| edition_at(pkg, now, false),
    entered: |state| passed(state, MAIN_ENTRY),
    allowed: |state, _, archived| !archived || sidestory::archive_unlocked(state, RETRO),
    entries: ["act44side_st01", "act44side_ex01", "act44side_s01", "act44side_sp01"],
    favor: FAVOR_CHARACTERS,
}

pub(crate) fn adjust_drops(
    DropRound { package, started_at, stage, rank, .. }: DropRound<'_>,
    drops: &mut Drops,
) {
    if !stage.stage_id.starts_with(PREFIX) { return; }
    side_battle::clear_currency(&mut drops.first, &mut drops.normal, |id| {
        id.starts_with("act44side_token_ticket") || id.starts_with("act44side_token_information")
    });
    let edition = some_or!(edition_at(package, started_at, false), return);
    let (_, coin) = some_or!(shop_currency(edition), return);
    drops.authored_currency(package, edition, &stage.stage_id, rank, coin);
    if let Some((rumor, _)) = content::token(package, edition) {
        drops.authored_currency(package, edition, &stage.stage_id, rank, rumor);
    }
}
