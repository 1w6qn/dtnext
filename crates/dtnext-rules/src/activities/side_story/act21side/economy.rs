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

pub(crate) fn adjust_drops(
    DropRound { package, started_at, stage, rank, .. }: DropRound<'_>,
    drops: &mut Drops,
) {
    let Some((suffix, _, coin)) = drops.edition_currency(
        &stage.stage_id, "act21side_", CURRENCIES,
        || edition_at(package, started_at, false),
    ) else { return };
    // StageDropInfo 只登记掉落档位。两期首通数量一致，见 PRTS 叙拉古人及复刻 r430607。
    let count = match suffix {
        "01" | "02" | "03" => 40,
        "04" | "05" => 50,
        "06" | "07" | "ex03" | "ex04" | "ex05" | "ex06" | "s03" | "s04" => 80,
        "08" | "09" | "10" | "ex07" | "ex08" | "s05" => 100,
        "ex01" | "ex02" | "s01" | "s02" => 60,
        _ => return,
    };
    drops.award_currency(coin, count, (suffix.len() == 2).then_some(stage.ap_cost), rank);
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

pub(crate) fn replicate_furniture(
    state: &mut PlayerState,
    package: &Package,
    reward: &RewardBundle,
) -> RuleResult<Vec<RewardBundle>> {
    let entries = dtnext_rules_core::reward::replication_entries(package, RERUN)
        .or_internal("缺少叙拉古人复刻家具转换表")?;
    let (entry, item) = dtnext_rules_core::reward::matching_replication_items(entries, &reward.id)
        .next().or_internal("缺少叙拉古人复刻家具转换定义")?;
    let limit = item.i64("Count").filter(|count| *count > 0).or_internal("叙拉古人复刻家具数量上限无效")?;
    dtnext_rules_core::reward::split_furniture(state, reward, limit, |duplicates| {
        entry
            .table("ReplicateTokenItem")
            .filter(|item| item.str("Id") == Some("REP_COIN"))
            .and_then(|item| item.i64("Count"))
            .and_then(|count| count.checked_mul(duplicates))
            .filter(|count| *count > 0).or_internal("叙拉古人复刻家具转换数量无效")
    })
}
