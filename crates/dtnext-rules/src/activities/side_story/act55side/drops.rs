use crate::battle::activity::{DropRound, Drops};
use super::{COIN, stage_open};

pub(crate) fn adjust_drops(round: DropRound<'_>, drops: &mut Drops) {
    drops.single_edition_currency(round, "act55side_", COIN, stage_open);
}
