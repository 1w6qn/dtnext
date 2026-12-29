mod catalog;
mod ledger;
mod purchase;
mod rewards;
mod terminal;

use crate::TemplateShopTables;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
use std::collections::BTreeSet;

use super::{
    data::{AutoChessData, ACTIVITY_ID},
    medals,
};
use catalog::{active_season_shop, check_group, check_window, Catalog};
pub use ledger::sync_permanent_balance;
use ledger::{season_balance_path, stored_balance, Ledger};
pub(crate) use terminal::settle_authored_terminal_themes;

const ROOT: &str = "autochessPerm";
const MAX_COUNT: i64 = i32::MAX as i64;
const GOOD_TYPE: &str = "enum__Torappu_UI_TemplateShop_TemplateShopData_GoodType";

pub fn execute(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    template_shop: Option<&TemplateShopTables>,
    now: i64,
    action: &str,
    args: &Value,
) -> RuleResult<Value> {
    let shop_id = required_string(args, "shopId")?;
    let catalog = Catalog::resolve(data, template_shop, shop_id, now)?;
    let mut ledger = Ledger::load(state, &catalog)?;
    let permanent = catalog.permanent();
    let wallet = active_season_shop(data, now)
        .and_then(|season_shop| season_shop.field_str("shopId"))
        .map(season_balance_path);
    if action == "getGoodList" {
        let next_sync_time = catalog.next_opening(now);
        if permanent {
            ledger.set_balance(wallet.map_or(Ok(0), |wallet| stored_balance(state, &wallet))?);
        }
        ledger.save(state, &catalog)?;
        return Ok(json!({"data": catalog.goods(), "nextSyncTime": next_sync_time}));
    }
    check_window(catalog.goods(), now)?;
    match action {
        "buyGood" => {
            let purchase = ledger.quote(package, catalog.goods(), now, args)?;
            RuleError::reject_if(
                permanent && purchase::owns_cosmetic(state, &purchase.reward),
                "已拥有该商品",
            )?;
            // 两家店各自显示余额，常驻店实际扣除当季认证。
            let charged_wallet = if permanent {
                Some(wallet.or_bad_request("当前没有可用的卫戍认证")?)
            } else {
                None
            };
            let coin = match charged_wallet {
                Some(wallet) => stored_balance(state, &wallet)?,
                None => ledger.balance(),
            };
            let price = purchase.price;
            let coin_used = ledger.cost_after_purchase(coin, price)?;
            state.try_update(|next| {
                let items = crate::template_shop::grant_template_rewards(next, Some(package), now, &[purchase.reward])?;
                ledger.record_spend(coin - price, coin_used);
                ledger.save(next, &catalog)?;
                if let Some(wallet) = charged_wallet {
                    next.set_value(&wallet, json!(coin - price))?;
                }
                sync_permanent_balance(next, data, now)?;
                if price > 0
                    && data.regulation_open(package, now)
                    && (permanent || wallet.is_some_and(|path| path[3] == shop_id))
                {
                    medals::record_perm_spend(next, package, now, ACTIVITY_ID, price)?;
                }
                Ok(json!({"itemList": items, "pushMessage": []}))
            })
        }
        "recvAccumulativePrize" => {
            RuleError::reject_if(permanent, "卫戍常驻商店没有累计消费奖励")?;
            ledger.claim_prizes(state, package, now, &catalog)
        }
        _ => Err(RuleError::bad_request("未知卫戍商店操作")),
    }
}

fn enum_name<'a>(
    package: &'a Package,
    value: Option<&'a Value>,
    name: &str,
) -> RuleResult<&'a str> {
    value
        .and_then(|v| package.enum_text(name, v))
        .or_internal("卫戍商店枚举配置缺失或未知")
}

fn required_value<'a>(value: &'a Value, name: &str) -> RuleResult<&'a Value> {
    value
        .get(name)
        .ok_or_else(|| RuleError::internal(format!("卫戍商店配置缺少 {name}")))
}

fn required_string<'a>(value: &'a Value, name: &str) -> RuleResult<&'a str> {
    value
        .get(name)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| RuleError::bad_request(format!("缺少有效 {name}")))
}

fn nonnegative_integer(value: &Value, name: &str) -> RuleResult<i64> {
    value
        .get(name)
        .and_then(Value::as_i64)
        .filter(|value| (0..=MAX_COUNT).contains(value))
        .ok_or_else(|| RuleError::internal(format!("卫戍商店 {name} 配置无效")))
}

fn positive_integer(value: &Value, name: &str) -> RuleResult<i64> {
    let value = nonnegative_integer(value, name)?;
    if value == 0 {
        return Err(RuleError::internal(format!("卫戍商店 {name} 必须为正数")));
    }
    Ok(value)
}

fn configured_price(value: &Value) -> RuleResult<i64> {
    nonnegative_integer(value, "price")
}

fn checked_product(value: i64, multiplier: i64) -> RuleResult<i64> {
    value
        .checked_mul(multiplier)
        .filter(|value| (0..=MAX_COUNT).contains(value))
        .or_bad_request("卫戍商店数量或总价溢出")
}
