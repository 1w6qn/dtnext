use crate::battle::activity::{DropRound, Drops};
use dtnext_rules_core::prelude::*;
use super::{RETRO, content, edition_at};

const STAGE_PREFIX: &str = "act38side_";
pub(super) const TRUST_BONUS: [&str; 4] = [
    "char_1038_whitw2",
    "char_4026_vulpis",
    "char_1502_crosly",
    "char_4155_talr",
];

crate::activities::shared::side_story::story_stages! {
    STAGE_PREFIX, RETRO;
    active: |pkg, now| edition_at(pkg, now, false),
    entries: ["act38side_st01", "act38side_ex01", "act38side_s01", "act38side_sp01"],
    favor: TRUST_BONUS,
}

pub(crate) fn adjust_drops(round: DropRound<'_>, drops: &mut Drops) {
    drops.authored_edition_currency(round, STAGE_PREFIX, content::CURRENCIES, || {
        (STAGES.active_id)(round.package, round.started_at)
    });
}
