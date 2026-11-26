use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::json;

use super::{ORIGINAL, RERUN, edition_at};
use crate::battle::{COMPLETE_STATE, StandardBattleStage};
use crate::{RewardBundle, RuleError};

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

fn shop_balance(state: &mut PlayerState, edition: &str, shop: &str) -> i64 {
    state
        .get_i64(&["tshop", shop, "coin"])
        .or_else(|| state.get_i64(&["activity", TYPE, edition, "coin"]))
        .unwrap_or(0)
        .max(0)
}

fn write_balance(
    state: &mut PlayerState,
    edition: &str,
    shop: &str,
    balance: i64,
) -> Result<(), RuleError> {
    if !state.contains(&["tshop", shop]) {
        state.set_value(&["tshop", shop], json!({"info": [], "progressInfo": {}}))?;
    }
    state.set_i64(&["tshop", shop, "coin"], balance)?;
    state.set_i64(&["activity", TYPE, edition, "coin"], balance)?;
    Ok(())
}

pub(super) fn sync_activity(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let reward_edition = edition_at(package, now, true);
    let play_edition = edition_at(package, now, false);
    for (edition, shop) in [(ORIGINAL, ORIGINAL_SHOP), (RERUN, RERUN_SHOP)] {
        if reward_edition == Some(edition) {
            let balance = shop_balance(state, edition, shop);
            write_balance(state, edition, shop, balance)?;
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

pub(crate) fn grant_currency(
    state: &mut PlayerState,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    let (edition, shop) = match reward.id.as_str() {
        ORIGINAL_COIN => (ORIGINAL, ORIGINAL_SHOP),
        RERUN_COIN => (RERUN, RERUN_SHOP),
        _ => return Ok(false),
    };
    let balance = shop_balance(state, edition, shop);
    write_balance(state, edition, shop, balance.saturating_add(reward.count))?;
    Ok(true)
}

pub(crate) fn adjust_drops(
    package: &Package,
    started_at: i64,
    stage: &StandardBattleStage,
    rank: i64,
    first: &mut Vec<RewardBundle>,
    normal: &mut Vec<RewardBundle>,
) {
    let Some(suffix) = stage.stage_id.strip_prefix("act21side_") else {
        return;
    };
    first.retain(|reward| !matches!(reward.id.as_str(), ORIGINAL_COIN | RERUN_COIN));
    normal.retain(|reward| !matches!(reward.id.as_str(), ORIGINAL_COIN | RERUN_COIN));
    let coin = match edition_at(package, started_at, false) {
        Some(ORIGINAL) => ORIGINAL_COIN,
        Some(RERUN) => RERUN_COIN,
        _ => return,
    };
    // StageDropInfo 只登记掉落档位。两期首通数量一致，见 PRTS 叙拉古人及复刻 r430607。
    let count = match suffix {
        "01" | "02" | "03" => 40,
        "04" | "05" => 50,
        "06" | "07" | "ex03" | "ex04" | "ex05" | "ex06" | "s03" | "s04" => 80,
        "08" | "09" | "10" | "ex07" | "ex08" | "s05" => 100,
        "ex01" | "ex02" | "s01" | "s02" => 60,
        _ => return,
    };
    first.push(RewardBundle::new(coin, count, "ACTIVITY_ITEM"));
    if suffix.len() == 2 && rank >= 2 {
        let count = if rank >= COMPLETE_STATE {
            stage.ap_cost
        } else {
            stage.ap_cost / 2
        };
        normal.push(RewardBundle::new(coin, count, "ACTIVITY_ITEM"));
    }
}

pub(crate) fn favor_gain(
    package: &Package,
    stage_id: &str,
    started_at: i64,
    char_id: &str,
    base: i64,
) -> f64 {
    let boosted = stage_id.starts_with("act21side_")
        && edition_at(package, started_at, false).is_some()
        && FAVOR_CHARACTERS.contains(&char_id);
    base as f64 * if boosted { 1.5 } else { 1.0 }
}

pub(crate) fn replicate_furniture(
    state: &mut PlayerState,
    package: &Package,
    reward: &RewardBundle,
) -> Result<Vec<RewardBundle>, RuleError> {
    let entries = package
        .record("replicate_table", "Replications", RERUN)
        .and_then(|replication| replication.list("ReplicateList"))
        .ok_or_else(|| RuleError::internal("缺少叙拉古人复刻家具转换表"))?;
    let (entry, item) = (0..entries.len())
        .filter_map(|index| {
            let entry = entries.table(index)?;
            Some((entry, entry.table("Item")?))
        })
        .find(|(_, item)| item.str("Id") == Some(reward.id.as_str()))
        .ok_or_else(|| RuleError::internal("缺少叙拉古人复刻家具转换定义"))?;
    let limit = item
        .i64("Count")
        .filter(|count| *count > 0)
        .ok_or_else(|| RuleError::internal("叙拉古人复刻家具数量上限无效"))?;
    let owned = state
        .get_i64(&["building", "furniture", &reward.id, "count"])
        .unwrap_or(0)
        .max(0);
    let furniture = reward.count.min(limit.saturating_sub(owned).max(0));
    let duplicates = reward.count - furniture;
    let mut rewards = Vec::with_capacity(2);
    if furniture > 0 {
        rewards.push(RewardBundle::new(&reward.id, furniture, "FURN"));
    }
    if duplicates > 0 {
        let vouchers = entry
            .table("ReplicateTokenItem")
            .filter(|item| item.str("Id") == Some("REP_COIN"))
            .and_then(|item| item.i64("Count"))
            .and_then(|count| count.checked_mul(duplicates))
            .filter(|count| *count > 0)
            .ok_or_else(|| RuleError::internal("叙拉古人复刻家具转换数量无效"))?;
        rewards.push(RewardBundle::new("REP_COIN", vouchers, "REP_COIN"));
    }
    Ok(rewards)
}
