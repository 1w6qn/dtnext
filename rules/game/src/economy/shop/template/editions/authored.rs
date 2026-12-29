// 仅为新建满档模拟有限库存兑换。补充活动币与成功购买须同时生效。
use super::super::*;
use dtnext_rules_core::prelude::*;
use std::collections::BTreeMap;

type Grants = BTreeMap<String, (i64, i64)>;

impl TemplateShopTables {
    pub(crate) fn seed_authored_event_exchanges(
        &self,
        state: &mut PlayerState,
        package: &Package,
        now: i64,
    ) -> RuleResult {
        self.settle_authored_events(state, package, now).map(drop)
    }

    fn settle_authored_events(
        &self,
        state: &mut PlayerState,
        package: &Package,
        now: i64,
    ) -> RuleResult<Grants> {
        let mut totals = Grants::new();
        for (shop_id, shop) in &self.shops {
            let edition = some_or!(
                self.local_act9d0_shop(Some(package), shop_id, now),
                continue
            );
            if !crate::act9d0::entered(state) {
                continue;
            }
            let token = some_or!(crate::act9d0::token(package, edition), continue);
            let groups = some_or!(shop["shopGroup"].as_object(), continue);
            for _ in 0..=groups.len() {
                let mut changed = false;
                for group in groups.values() {
                    for (good_id, good) in group["shopGood"].object_entries() {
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
                            let entry = match state.get(&[ROOT, shop_id]) {
                                Some(Value::Object(entry)) => entry,
                                _ => Map::new(),
                            };
                            if !group_unlocked(&entry, shop, group, now) {
                                break;
                            }
                            let (count, price) = some_or!(
                                remaining_exchange(&entry, group, good_id, good)?,
                                break
                            );
                            let mut purchase = state.fork();
                            let available = entry
                                .field_i64("coin")
                                .unwrap_or(0)
                                .checked_add(state.get_i64_or_zero(&["inventory", token]))
                                .filter(|amount| *amount >= 0)
                                .ok_or_else(|| {
                                    RuleError::internal("Invalid authored activity wallet")
                                })?;
                            let supplement = price.saturating_sub(available).max(0);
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
) -> RuleResult<Option<(i64, i64)>> {
    if good["goodType"] == "NORMAL" {
        // Nonpositive stock is unlimited; never consume it in a template.
        let limit = good["availCount"].as_i64().or_internal("模板商店库存无效")?;
        let bought = bought_count(entry, good_id);
        if !(1..=i64::from(i32::MAX)).contains(&limit) || bought < 0 || bought >= limit {
            return Ok(None);
        }
        let count = limit - bought;
        let price = configured_price(good)?
            .checked_mul(count)
            .or_internal("Authored activity exchange cost overflow")?;
        return Ok(Some((count, price)));
    }
    let id = some_or!(good["progressGoodId"].as_str(), return Ok(None));
    let progress = Progress::read(entry, id);
    if progress.count != 0 {
        return Ok(None);
    }
    let Some(tier) = group["progressGoods"][id]
        .array_items()
        .find(|tier| tier["order"].as_i64() == Some(progress.order))
    else {
        return Ok(None);
    };
    Ok(Some((1, configured_price(tier)?)))
}
