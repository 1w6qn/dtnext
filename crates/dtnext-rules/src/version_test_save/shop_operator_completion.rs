use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::{
    PlayerEdit, RuleError, ShopInputs, ShopListKind, ShopPurchase, ShopTables, credit_shop,
    purchase_shop_good,
    reset::{game_day_key, game_day_start_from_key},
    shop::{bought_count, good_window_open, store_key},
};

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Completion {
    credit_contracts: usize,
    certificates: usize,
}

/// Reserve initial scenario currency for the authored ordinary exchanges.
/// This funds only disposable template transactions, not an existing account.
pub(super) fn starting_red_currency(shop: &ShopTables, now: i64, baseline: i64) -> i64 {
    let cost = shop.table(ShopListKind::Extra)["goodList"]
        .as_array()
        .into_iter()
        .flatten()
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
) -> Result<crate::BuyOutcome, RuleError> {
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

fn require_char_receipts(
    outcome: crate::BuyOutcome,
    operator: &str,
    count: i64,
) -> Result<(), RuleError> {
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

/// Only the disposable mature template invokes this. Credit permits one
/// contract per native day; qualifying earlier purchases actually cost credit
/// and deliver the normal items. No history is fabricated to hide a shelf.
pub(super) fn seed(
    state: &mut PlayerState,
    package: &Package,
    shop: &ShopTables,
    now: i64,
) -> Result<Completion, RuleError> {
    let mut draft = state.fork();
    let mut out = Completion::default();
    let today = game_day_key(now);
    if let Some(registered) = draft
        .get_i64(&["status", "registerTs"])
        .filter(|time| (1..=now).contains(time))
    {
        let first = if draft
            .get(&["shop", "SOCIAL", "curShopId"])
            .and_then(|value| value.as_str().map(str::to_string))
            .is_some_and(|id| !id.is_empty())
        {
            // Existing shop state is never run backwards.
            today
        } else {
            game_day_key(registered).max(today.saturating_sub(62))
        };
        for day in first..=today {
            let time = if day == today {
                now
            } else {
                game_day_start_from_key(day).max(registered)
            };
            credit_shop::refresh_daily(&mut draft, time)?;
            let shelf = shop.social_list(Some(package), &mut draft, time);
            let goods = shelf["goodList"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default();
            if let Some((id, operator, _)) = goods
                .iter()
                .find_map(|good| {
                    (good["item"]["type"] == "CHAR" && good["availCount"] == 1)
                        .then(|| {
                            Some((
                                good["goodId"].as_str()?,
                                good["item"]["id"].as_str()?,
                                good["price"].as_i64().filter(|price| *price > 0)?,
                            ))
                        })
                        .flatten()
                })
                .filter(|(_, _, price)| {
                    *price <= draft.get_i64(&["status", "socialPoint"]).unwrap_or(0)
                })
            {
                require_char_receipts(
                    purchase(&mut draft, package, shop, time, ShopListKind::Social, id, 1)?,
                    operator,
                    1,
                )?;
                out.credit_contracts += 1;
            }
            let Some((threshold, reserve)) =
                credit_shop::contract_spend_plan(&mut draft, package, time)
            else {
                // Today's sold-out row remains native until the next daily refresh.
                credit_shop::refresh_daily(&mut draft, now)?;
                break;
            };
            if day == today {
                break;
            }
            // Buy only the ordinary goods actually needed for the next
            // threshold. Do not clear all material rows or assign counters.
            for _ in 0..goods.len() {
                let spent = draft
                    .get_i64(&["shop", "SOCIAL", "costSocialPoint"])
                    .unwrap_or(0);
                let gap = threshold.saturating_sub(spent);
                if gap <= 0 {
                    break;
                }
                let wallet = draft.get_i64(&["status", "socialPoint"]).unwrap_or(0);
                // Keep enough credit for the actual contract.
                let Some((id, _)) = goods
                    .iter()
                    .filter_map(|good| {
                        if !matches!(
                            good["item"]["type"].as_str(),
                            Some("MATERIAL" | "CARD_EXP" | "GOLD")
                        ) {
                            return None;
                        }
                        let id = good["goodId"].as_str()?;
                        let price = good["price"].as_i64().filter(|price| {
                            *price > 0 && *price <= wallet.saturating_sub(reserve)
                        })?;
                        (bought_count(&mut draft, "SOCIAL", id) == 0).then_some((id, price))
                    })
                    .min_by_key(|(id, price)| {
                        (
                            *price < gap,
                            if *price >= gap { *price } else { -*price },
                            *id,
                        )
                    })
                else {
                    break;
                };
                purchase(&mut draft, package, shop, time, ShopListKind::Social, id, 1)?;
            }
        }
    }

    for kind in [ShopListKind::Extra, ShopListKind::High] {
        for row in shop.table(kind)["goodList"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if !ordinary_operator_offer(row, now) {
                continue;
            }
            let Some(id) = row["goodId"].as_str() else {
                continue;
            };
            let Some(operator) = row["item"]["id"].as_str() else {
                continue;
            };
            if !draft
                .get_i64(&["dexNav", "character", operator, "charInstId"])
                .is_some_and(|id| id > 0)
            {
                continue;
            }
            let Some(limit) = row["availCount"]
                .as_i64()
                .filter(|count| (1..=8).contains(count))
            else {
                continue;
            };
            let Some(price) = row["price"].as_i64().filter(|price| *price > 0) else {
                continue;
            };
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
    #[ignore = "requires a real CN 2.8.01 release and its shop config"]
    fn mature_template_settles_e79_credit_and_operator_exchanges() -> Result<(), RuleError> {
        let release =
            std::path::PathBuf::from(std::env::var_os("DTNEXT_REGRESSION_RELEASE").unwrap());
        let package_dir = std::fs::read_dir(release.join("pkg"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let package = Package::open(package_dir)?;
        let mut configs = crate::ConfigBlobs::new();
        for entry in std::fs::read_dir(release.join("configs").join("shop")).unwrap() {
            let entry = entry.unwrap();
            if entry.path().extension().is_some_and(|ext| ext == "json") {
                configs.insert(
                    entry.file_name().to_string_lossy().into_owned(),
                    std::fs::read(entry.path()).unwrap(),
                );
            }
        }
        configs
            .entry(crate::credit_shop::FILE_ROWS.to_owned())
            .or_insert_with(|| {
                include_bytes!("../../../../data/shop/credit-shop-rows.json").to_vec()
            });
        let shop = ShopTables::from_source(&configs)?;
        let now = 1_797_664_200;
        let mut state = super::super::save_template_with_shop(
            super::super::SaveTemplate::Maxed,
            Some(&package),
            Some(&shop),
            now,
        )?;
        let mut sold = 0;
        for row in shop.table(ShopListKind::Extra)["goodList"]
            .as_array()
            .unwrap()
        {
            if !ordinary_operator_offer(row, now) {
                continue;
            }
            let id = row["goodId"].as_str().unwrap();
            assert_eq!(
                bought_count(&mut state, "ES", id),
                row["availCount"].as_i64().unwrap(),
                "{id}"
            );
            sold += 1;
        }
        assert_eq!(sold, 6);
        let credit = state.get(&["shop", "SOCIAL", "charPurchase"]).unwrap();
        eprintln!(
            "contract stock completion: {credit}, next threshold: {:?}, wallet: {:?}",
            credit_shop::contract_spend_plan(&mut state, &package, now),
            state.get_i64(&["status", "socialPoint"])
        );
        assert!(
            credit["char_198_blackd"]
                .as_i64()
                .is_some_and(|count| count > 0)
        );
        assert_eq!(
            credit_shop::contract_spend_plan(&mut state, &package, now),
            None
        );
        let snapshot = state.to_bytes();
        assert_eq!(
            seed(&mut state, &package, &shop, now)?,
            Completion::default()
        );
        assert_eq!(state.to_bytes(), snapshot);
        let mut beginner = super::super::save_template_with_shop(
            super::super::SaveTemplate::NewPlayer,
            Some(&package),
            Some(&shop),
            now,
        )?;
        assert!(
            beginner
                .get(&["shop", "SOCIAL", "charPurchase"])
                .and_then(|value| value.as_object().map(|map| map.is_empty()))
                .unwrap_or(true)
        );
        assert_eq!(bought_count(&mut beginner, "ES", "ES_xShdShopnumber2_1"), 0);
        Ok(())
    }
}
