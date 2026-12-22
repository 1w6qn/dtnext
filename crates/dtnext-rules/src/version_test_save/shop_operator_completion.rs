use dtnext_rules_core::prelude::*;
use crate::{
    PlayerEdit, RuleError, ShopInputs, ShopListKind, ShopPurchase, ShopTables,
    purchase_shop_good,
    shop::{bought_count, good_window_open, store_key},
};

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Completion {
    certificates: usize,
}

pub(super) fn starting_red_currency(shop: &ShopTables, now: i64, baseline: i64) -> i64 {
    let cost = shop.table(ShopListKind::Extra)["goodList"].array_items()
        .filter(|row| ordinary_operator_offer(row, now))
        .filter_map(|row| {
            let count = row["availCount"]
                .as_i64()
                .filter(|count| (1..=8).contains(count))?;
            let price = row["price"].as_i64().filter(|price| *price > 0)?;
            price.checked_mul(count)
        })
        .fold(0i64, i64::saturating_add);
    baseline.saturating_add(cost).min(i64::from(i32::MAX))
}

fn ordinary_operator_offer(row: &serde_json::Value, now: i64) -> bool {
    row["item"]["type"] == "CHAR"
        && row["item"]["count"].as_i64() == Some(1)
        && row["progressGoodId"].as_str().is_none_or(str::is_empty)
        && good_window_open(row, now)
}

fn purchase(
    state: &mut PlayerState,
    package: &Package,
    shop: &ShopTables,
    time: i64,
    kind: ShopListKind,
    id: &str,
    count: i64,
) -> RuleResult<crate::BuyOutcome> {
    purchase_shop_good(
        PlayerEdit::new(state),
        ShopInputs {
            package: Some(package),
            shop,
            gacha: None,
            voucher: None,
            free_cash: false,
            gacha_skin_seed: None,
        },
        time,
        &ShopPurchase::Store {
            kind,
            good_id: id.to_owned(),
            count,
        },
    )
}

fn require_char_receipts(outcome: crate::BuyOutcome, operator: &str, count: i64) -> RuleResult {
    if outcome.reward_items.len() == count as usize
        && outcome.reward_items.iter().all(|item| {
            item["id"] == operator
                && item["type"] == "CHAR"
                && item["charGet"]["charId"] == operator
                && item["charGet"]["charInstId"]
                    .as_i64()
                    .is_some_and(|id| id > 0)
        })
    {
        Ok(())
    } else {
        Err(RuleError::internal(
            "Incomplete native operator receipt in mature template",
        ))
    }
}

// 仅结算当期原始货架提供的明确报价。不模拟过去的信用货架或给玩家补消费记录。
pub(super) fn seed(
    state: &mut PlayerState,
    package: &Package,
    shop: &ShopTables,
    now: i64,
) -> RuleResult<Completion> {
    let mut draft = state.fork();
    let mut out = Completion::default();
    for kind in [ShopListKind::Extra, ShopListKind::High] {
        for row in shop.table(kind)["goodList"].array_items()
        {
            if !ordinary_operator_offer(row, now) {
                continue;
            }
            let id = some_or!(row["goodId"].as_str(), continue);
            let operator = some_or!(row["item"]["id"].as_str(), continue);
            if !draft
                .get_i64(&["dexNav", "character", operator, "charInstId"])
                .is_some_and(|id| id > 0)
            {
                continue;
            }
            let limit = some_or!(row["availCount"].as_i64().filter(|count| (1..=8).contains(count)), continue);
            let price = some_or!(row["price"].as_i64().filter(|price| *price > 0), continue);
            let store = store_key(kind);
            let count = limit.saturating_sub(bought_count(&mut draft, store, id));
            if count <= 0 {
                continue;
            }
            let wallet = match kind {
                ShopListKind::Extra => draft.get_i64(&["inventory", "4006"]),
                ShopListKind::High => draft.get_i64(&["status", "hggShard"]),
                _ => unreachable!(),
            }
            .unwrap_or(0);
            if price.checked_mul(count).is_none_or(|cost| cost > wallet) {
                continue;
            }
            require_char_receipts(
                purchase(&mut draft, package, shop, now, kind, id, count)?,
                operator,
                count,
            )?;
            out.certificates += count as usize;
        }
    }
    *state = draft;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires DTNEXT_REGRESSION_PACKAGE from a CN 2.8.01 original package"]
    fn mature_template_does_not_invent_original_package_shop_history() -> RuleResult {
        let path = std::env::var_os("DTNEXT_REGRESSION_PACKAGE").expect("set the original content package");
        let package = Package::open(path).unwrap();
        let shop = ShopTables::default();
        let now = 1_797_664_200;
        let mut state = PlayerState::default_minimal();
        let snapshot = state.to_bytes();
        assert_eq!(seed(&mut state, &package, &shop, now)?, Completion::default());
        assert_eq!(state.to_bytes(), snapshot);
        let shelf = shop.social_list(Some(&package), &mut state, now);
        assert!(shelf["goodList"].as_array().is_some_and(Vec::is_empty));
        assert!(shelf["charPurchase"].as_object().is_some_and(|items| items.is_empty()));
        assert_eq!(shelf["costSocialPoint"], 0);
        // Seven native named choices have a preview, not an invented perpetual
        // redemption. Limited material vouchers explicitly say 限时 in Usage.
        for (id, kind, size) in [("voucher_item_4pick1", "CHAR_VOUCHER", 4usize),
                                  ("advanced_material_issue_voucher", "MATERIAL_VOUCHER", 0)] {
            let info = crate::depot::voucher_info(Some(&package), None, id).unwrap();
            assert_eq!(info.voucher_type, kind);
            assert!(if size == 0 { !info.items.is_empty() } else { info.items.len() == size });
            assert!(crate::depot::detail_json(&info).get("validTimeInfo").is_none());
        }
        // This original text does not give the number of single chips.
        assert!(crate::depot::voucher_info(Some(&package), None, "voucher_5chipPackage").is_none());

        Ok(())
    }
}
