use crate::ext::{ext_get_i64, ext_set_i64};
use crate::prelude::*;
use crate::reset::game_day_key;
use dtnext_state::WalletCurrency;

const CURRENCY: WalletCurrency = WalletCurrency::PracticeTicket;
const ITEM_ID: &str = "6001";
const REFILL_DAY: &[&str] = &["economy", "practiceRefillDay"];

fn refill_target(package: &Package) -> Option<i64> {
    let item = package.item(ITEM_ID)?;
    if item.str("ItemId") != Some(ITEM_ID)
        || package.enum_name(super::ITEM_TYPE_ENUM, item.i64("ItemType")?) != Some("TKT_TRY")
    {
        return None;
    }
    let capacity = crate::gamedata::root(package)?.i64("MaxPracticeTicket")?;
    let amount = item
        .str("ObtainApproach")?
        .trim()
        .strip_prefix("每日恢复到")?
        .strip_suffix('张')?;
    if amount.is_empty() || !amount.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let amount: i64 = amount.parse().ok()?;
    (amount > 0 && amount <= capacity).then_some(amount)
}

pub fn record_imported_day(state: &mut PlayerState, day: i64) -> RuleResult {
    ext_set_i64(state, REFILL_DAY, day)?;
    Ok(())
}

fn pending_day(state: &mut PlayerState, now: i64) -> Option<i64> {
    let day = game_day_key(now);
    (now > 0 && ext_get_i64(state, REFILL_DAY).is_none_or(|last| last < day)).then_some(day)
}

pub fn refill_due(state: &mut PlayerState, package: &Package, now: i64) -> bool {
    pending_day(state, now).is_some() && refill_target(package).is_some()
}

/// An arrival on any later game day restores the wallet to its floor, not by adding
/// one allocation per missed day. This rule never reduces an existing balance.
pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult<usize> {
    let Some(day) = pending_day(state, now) else {
        return Ok(0);
    };
    let Some(target) = refill_target(package) else {
        return Ok(0);
    };
    let raised =
        state.wallet_balance(CURRENCY) < target && state.wallet_set(CURRENCY, target)?;
    let advanced = ext_set_i64(state, REFILL_DAY, day)?;
    Ok(usize::from(raised) + usize::from(advanced))
}

/// Quote the same floor as the next real refresh without changing the player's wallet.
pub fn balance_at(state: &mut PlayerState, package: &Package, now: i64) -> i64 {
    let balance = state.wallet_balance(CURRENCY);
    pending_day(state, now)
        .and_then(|_| refill_target(package))
        .map_or(balance, |target| balance.max(target))
}
