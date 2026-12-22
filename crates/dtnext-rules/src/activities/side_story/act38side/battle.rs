use crate::battle::activity::{DropRound, Drops};
use dtnext_rules_core::prelude::*;
use super::{ORIGINAL, RERUN, RETRO, content, edition_at, entry_unlocked, shop_currency};
use crate::activities::shared::sidestory::battle as side_battle;
use crate::activities::shared::sidestory::Archive;

const STAGE_PREFIX: &str = "act38side_";
pub(super) const TRUST_BONUS: [&str; 4] = [
    "char_1038_whitw2",
    "char_4026_vulpis",
    "char_1502_crosly",
    "char_4155_talr",
];

crate::activities::shared::sidestory::story_stages! {
    STAGE_PREFIX, [ORIGINAL, RERUN], Archive::ListedStage(RETRO);
    active: |pkg, now| edition_at(pkg, now, false),
    entered: entry_unlocked,
    allowed: |state, _, archived| !archived || dtnext_rules_core::activity::retro::block_open(state, RETRO),
    entries: ["act38side_st01", "act38side_ex01", "act38side_s01", "act38side_sp01"],
    favor: TRUST_BONUS,
}

pub(crate) fn adjust_drops(
    DropRound { package, started_at, stage, rank, .. }: DropRound<'_>,
    drops: &mut Drops,
) {
    if !stage.stage_id.starts_with(STAGE_PREFIX) { return; }
    side_battle::clear_currency(&mut drops.first, &mut drops.normal, content::is_currency);
    let edition = some_or!(edition_at(package, started_at, false), return);
    let (_, coin) = some_or!(shop_currency(edition), return);
    drops.authored_currency(package, edition, &stage.stage_id, rank, coin);
}
