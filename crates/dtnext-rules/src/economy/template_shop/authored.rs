//! Finite, version-verified event exchanges for a newly authored full save.
//! Supplemental fixture currency is injected only for a purchase that commits.
use super::*;
use std::collections::BTreeMap;

type Grants = BTreeMap<String, (i64, i64)>;

impl TemplateShopTables {
    pub(crate) fn seed_authored_event_exchanges(
        &self,
        state: &mut PlayerState,
        package: &Package,
        now: i64,
    ) -> Result<(), RuleError> {
        self.settle_authored_events(state, package, now).map(drop)
    }

    // Report actual currency spent and additional fixture currency separately.
    fn settle_authored_events(
        &self,
        state: &mut PlayerState,
        package: &Package,
        now: i64,
    ) -> Result<Grants, RuleError> {
        let mut totals = Grants::new();
        for (shop_id, shop) in &self.shops {
            // This wallet contract links one unambiguous active FBO edition,
            // its event token, the sale directory, and native grant/stock rules.
            // Unknown or historical catalogs are not guessed.
            let Some(edition) = self.local_act9d0_shop(Some(package), shop_id, now) else {
                continue;
            };
            if !crate::act9d0::entered(state, package, edition) {
                continue;
            }
            let Some(token) = crate::act9d0::token(package, edition) else {
                continue;
            };
            let Some(groups) = shop["shopGroup"].as_object() else {
                continue;
            };
            for _ in 0..=groups.len() {
                let mut changed = false;
                for (group_id, group) in groups {
                    for (good_id, good) in group["shopGood"].as_object().into_iter().flatten() {
                        if !local_act9d0_good_supported(package, edition, shop, group, good) {
                            continue;
                        }
                        let steps = if good["goodType"] == "PROGRESS" {
                            good["progressGoodId"]
                                .as_str()
                                .and_then(|id| group["progressGoods"][id].as_array())
                                .map_or(0, Vec::len)
                        } else {
                            1
                        };
                        for _ in 0..steps {
                            let entry = state
                                .get(&[ROOT, shop_id])
                                .and_then(|row| row.as_object().cloned())
                                .unwrap_or_default();
                            if !group_unlocked(&entry, shop, group_id, now) {
                                break;
                            }
                            let Some((count, price)) =
                                remaining_exchange(&entry, group, good_id, good)?
                            else {
                                break;
                            };
                            let mut purchase = state.fork();
                            let available = entry
                                .get("coin")
                                .and_then(Value::as_i64)
                                .unwrap_or(0)
                                .checked_add(state.get_i64(&["inventory", token]).unwrap_or(0))
                                .filter(|amount| *amount >= 0)
                                .ok_or_else(|| {
                                    RuleError::internal("Invalid authored activity wallet")
                                })?;
                            let supplement = price.saturating_sub(available).max(0);
                            // Native currency route normalizes inventory and both wallet mirrors.
                            if !crate::act9d0::grant_currency(
                                &mut purchase,
                                package,
                                now,
                                &RewardBundle::new(token, supplement, "ACTIVITY_ITEM"),
                            )? {
                                break;
                            }
                            let request = TemplateShopPurchase {
                                shop_id: shop_id.clone(),
                                good_id: good_id.clone(),
                                count,
                            };
                            match purchase_template_shop_good(
                                PlayerEdit::new(&mut purchase),
                                Some(package),
                                self,
                                now,
                                &request,
                            ) {
                                Ok(_) => {
                                    changed = true;
                                    *state = purchase;
                                    let totals = totals.entry(shop_id.clone()).or_default();
                                    totals.0 += price;
                                    totals.1 += supplement;
                                }
                                Err(RuleError::BadRequest(_)) => break,
                                Err(err) => return Err(err),
                            }
                        }
                    }
                }
                if !changed {
                    break;
                }
            }
        }
        Ok(totals)
    }
}

fn remaining_exchange(
    entry: &Map<String, Value>,
    group: &Value,
    good_id: &str,
    good: &Value,
) -> Result<Option<(i64, i64)>, RuleError> {
    if good["goodType"] == "NORMAL" {
        // Nonpositive stock is unlimited; never consume it in a template.
        let limit = good["availCount"].as_i64().unwrap_or(0);
        let bought = bought_count(entry, good_id);
        if !(1..=i64::from(i32::MAX)).contains(&limit) || bought < 0 || bought >= limit {
            return Ok(None);
        }
        let count = limit - bought;
        let price = configured_price(good)?
            .checked_mul(count)
            .ok_or_else(|| RuleError::internal("Authored activity exchange cost overflow"))?;
        return Ok(Some((count, price)));
    }
    let Some(id) = good["progressGoodId"].as_str() else {
        return Ok(None);
    };
    let (current, complete) = progress_state(entry, id);
    if complete != 0 {
        return Ok(None);
    }
    let Some(tier) = group["progressGoods"][id]
        .as_array()
        .into_iter()
        .flatten()
        .find(|tier| tier["order"].as_i64() == Some(current))
    else {
        return Ok(None);
    };
    Ok(Some((1, configured_price(tier)?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires the installed e79 release"]
    fn authored_event_exchanges_use_current_e79_native_stock() -> Result<(), RuleError> {
        let release =
            std::path::PathBuf::from(std::env::var_os("DTNEXT_REGRESSION_RELEASE").unwrap());
        let package = Package::open(
            std::fs::read_dir(release.join("pkg"))
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path(),
        )?;
        let mut config = crate::ConfigBlobs::new();
        config.insert(
            FILE_TEMPLATE_SHOP.to_owned(),
            std::fs::read(release.join("configs/shop").join(FILE_TEMPLATE_SHOP)).unwrap(),
        );
        let tables = TemplateShopTables::from_source(&config)?;
        let now = 1_797_664_200;
        let fixture = || -> Result<PlayerState, RuleError> {
            use dtnext_state::{DungeonStageEntry, DungeonStageField};
            let mut state = PlayerState::default_minimal();
            let mut entry = DungeonStageEntry::new("main_01-10");
            entry.set(DungeonStageField::State, 3);
            state.put_dungeon_stage_entry(entry)?;
            Ok(state)
        };
        let mut state = fixture()?;
        let earned = 40;
        let shop = "shop_act47sre";
        assert_eq!(
            tables.local_act9d0_shop(Some(&package), shop, now),
            Some("act47sre")
        );
        let token = crate::act9d0::token(&package, "act47sre").unwrap();
        assert!(crate::act9d0::grant_currency(
            &mut state,
            &package,
            now,
            &RewardBundle::new(token, earned, "ACTIVITY_ITEM"),
        )?);
        let totals = tables.settle_authored_events(&mut state, &package, now)?;
        println!("shop: total spent, additional fixture currency = {totals:?}");
        assert_eq!(totals[shop], (3020, 3020 - earned));
        assert_eq!(totals["shop_act56side"], (5335, 5335));
        let receipts = crate::ext::ext_get(&mut state, crate::journey_receipts::RECEIPTS)
            .map(|rows| crate::journey_receipts::receipts(&rows))
            .unwrap_or_default();
        for id in [shop, "shop_act56side"] {
            assert!(receipts.iter().any(|row| row.kind == "shop"
                && row.subject.starts_with(id)
                && !row.gifts.is_empty()));
        }
        for id in [shop, "shop_act56side"] {
            let stored = state.get(&[ROOT, id]).unwrap();
            let entry = stored.as_object().unwrap();
            assert_eq!(entry["coin"], 0);
            let shop = &tables.shops[id];
            let edition = tables.local_act9d0_shop(Some(&package), id, now).unwrap();
            for group in shop["shopGroup"].as_object().unwrap().values() {
                for (key, good) in group["shopGood"].as_object().unwrap() {
                    assert!(
                        local_act9d0_good_supported(&package, edition, shop, group, good),
                        "{id}/{key}"
                    );
                    if good["goodType"] == "PROGRESS" {
                        assert_eq!(
                            progress_state(entry, good["progressGoodId"].as_str().unwrap()).1,
                            1
                        );
                    } else {
                        assert_eq!(
                            bought_count(entry, key),
                            good["availCount"].as_i64().unwrap().max(0)
                        );
                    }
                }
            }
        }
        let saved = state.to_bytes();
        assert!(
            tables
                .settle_authored_events(&mut state, &package, now)?
                .is_empty()
        );
        assert_eq!(state.to_bytes(), saved);
        let mut beginner =
            crate::save_template(crate::SaveTemplate::NewPlayer, Some(&package), now)?;
        let untouched = beginner.to_bytes();
        assert!(
            tables
                .settle_authored_events(&mut beginner, &package, now)?
                .is_empty()
        );
        assert_eq!(beginner.to_bytes(), untouched);
        let mut expired = fixture()?;
        let expired_totals =
            tables.settle_authored_events(&mut expired, &package, now + 45 * 86_400)?;
        assert!(!expired_totals.contains_key(shop));
        assert!(!expired_totals.contains_key("shop_act56side"));
        assert!(!expired.contains(&[ROOT, shop]));
        assert!(!expired.contains(&[ROOT, "shop_act56side"]));
        Ok(())
    }
}
