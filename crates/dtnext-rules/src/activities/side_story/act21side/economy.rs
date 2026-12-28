use crate::battle::activity::{DropRound, Drops};
use dtnext_rules_core::prelude::*;
use crate::activities::shared::currency::credit_shop_coin;
use super::{ORIGINAL, RERUN, edition_at};
use crate::activities::shared::sidestory::battle as side_battle;

pub(crate) const ORIGINAL_COIN: &str = "act21side_token_permesso";
pub(crate) const RERUN_COIN: &str = "act21side_token_permesso_rep_1";
pub(crate) const ORIGINAL_SHOP: &str = "shop_act21side";
pub(crate) const RERUN_SHOP: &str = "shop_act21sre";
const TYPE: &str = "TYPE_ACT21SIDE";
const FAVOR_CHARACTERS: [&str; 4] = [
    "char_1028_texas2",
    "char_4065_judge",
    "char_427_vigil",
    "char_4014_lunacu",
];

pub(super) fn sync_activity(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    let reward_edition = edition_at(package, now, true);
    let play_edition = edition_at(package, now, false);
    for (edition, shop, item) in CURRENCIES {
        if reward_edition == Some(edition) {
            credit_edition(state, edition, shop, item, 0)?;
            state.set_value(
                &["activity", TYPE, edition, "favorList"],
                json!(FAVOR_CHARACTERS),
            )?;
        }
        if state.contains(&["activity", TYPE, edition]) {
            state.set_value(
                &["activity", TYPE, edition, "isOpen"],
                json!(play_edition == Some(edition)),
            )?;
        }
    }
    Ok(())
}

crate::activities::shared::currency::edition_shops! {
    grant_currency;
    [(ORIGINAL, ORIGINAL_SHOP, ORIGINAL_COIN), (RERUN, RERUN_SHOP, RERUN_COIN)]
    => |state, edition, shop, _item, gain| credit_shop_coin(state, TYPE, edition, shop, gain)
}

pub(crate) fn adjust_drops(round: DropRound<'_>, drops: &mut Drops) {
    drops.authored_edition_currency(round, "act21side_", CURRENCIES, || {
        edition_at(round.package, round.started_at, false)
    });
}

pub(crate) fn favor_gain(
    package: &Package,
    stage_id: &str,
    started_at: i64,
    char_id: &str,
    base: i64,
) -> f64 {
    let boosted = side_battle::favor_bonus(
        stage_id.starts_with("act21side_"),
        || edition_at(package, started_at, false).is_some(),
        &FAVOR_CHARACTERS,
        char_id,
    );
    base as f64 * if boosted { 1.5 } else { 1.0 }
}
