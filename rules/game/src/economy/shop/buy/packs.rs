//! Store gear packs, verified cash fulfillment, and timed reward/instance delivery.

pub(crate) mod items;

use super::*;
use crate::shop::find_gp_pack;
use dtnext_rules_core::backflow::{pack_offer, PackOffer};

pub(in crate::economy) fn gp_purchase_limit_reached(
    state: &mut PlayerState,
    sub: &str,
    good_id: &str,
    pack: &Value,
) -> bool {
    pack.field_i64("availCount")
        .is_some_and(|limit| limit > 0 && PurchaseHistory::pack_count(state, sub, good_id) >= limit)
}

pub(crate) fn gp_pack_rewards(package: Option<&Package>, pack: &Value) -> Vec<RewardBundle> {
    let items = some_or!(pack.field_array("items"), return Vec::new());
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let id = some_or!(
            item.field_str("id").filter(|id| !id.is_empty()),
            return Vec::new()
        );
        let Some(count) = item.field_i64("count").filter(|&count| count > 0) else {
            return Vec::new();
        };
        let ty = match item.get("type") {
            Some(value) => value.as_str().map(str::to_owned),
            None => item_type_of(package, id),
        };
        let Some(ty) = ty.filter(|ty| !ty.is_empty()) else {
            return Vec::new();
        };
        out.push(RewardBundle::new(id, count, ty));
    }
    out
}

/// 组合包票券（GIFTPACKAGE_TKT）可兑价格档：取 `Usage` 文案里 `￥` 之后的数字。
pub(in crate::economy) fn gp_ticket_price(package: &Package, ticket_id: &str) -> Option<i64> {
    let record = package.record(ITEM_TABLE, ITEM_CONTAINER, ticket_id)?;
    if record.enum_name("ItemType", ITEM_TYPE_ENUM) != Some(GP_TICKET_TYPE) {
        return None;
    }
    let usage = record.str("Usage")?;
    let mut digits = String::new();
    let mut seen = false;
    for ch in usage.chars() {
        if ch == '￥' {
            seen = true;
            digits.clear();
            continue;
        }
        if seen {
            if ch.is_ascii_digit() {
                digits.push(ch);
            } else if !digits.is_empty() {
                break;
            }
        }
    }
    digits.parse::<i64>().ok()
}

pub(in crate::economy) fn accepts_ticket(pack: &Value, ticket_id: &str, price: i64) -> bool {
    pack["price"].as_i64() == Some(price)
        && pack["currencyAvailableList"]
            .array_items()
            .any(|c| c == "TICKET")
        && pack["gpTicketIdList"].array_items().any(|t| t == ticket_id)
}

pub(in crate::economy) fn buy_cash_good(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    tables: &ShopTables,
    good_id: &str,
    free_cash: bool,
) -> RuleResult<BuyOutcome> {
    if !free_cash {
        return Ok(BuyOutcome::rejected());
    }
    let table = tables.table(ShopListKind::Cash);
    let list = some_or!(
        table.field_array("goodList"),
        return Ok(BuyOutcome::rejected())
    );
    let good = list
        .iter()
        .find(|good| good.field_str("goodId") == Some(good_id))
        .or_else(|| {
            list.iter().find(|good| {
                good.field_str("goodId")
                    .is_some_and(|id| strip_revision_suffix(id) == good_id)
            })
        });
    let good = some_or!(good, return Ok(BuyOutcome::rejected()));
    // 历史订单可能引用加载时已剔除的测试礼包，发货前复核。
    let Some((diamonds, plus, double_count)) = crate::shop::cash_good_amounts(good) else {
        return Ok(BuyOutcome::rejected());
    };
    let raw_id = some_or!(good.field_str("goodId"), return Ok(BuyOutcome::rejected()));
    let canonical = strip_revision_suffix(raw_id);
    let mut history = PurchaseHistory::load(state, "CASH");
    let first_purchase = !history.contains_direct(canonical);
    // PRTS 源石交易所的 doubleCount 已含首充赠送量，不能再加 plusNum。
    let amount = if first_purchase && double_count > 0 {
        double_count
    } else {
        diamonds.saturating_add(plus)
    };
    if amount <= 0 {
        return Ok(BuyOutcome::rejected());
    }
    history.add(canonical, 1)?;
    history.save(state, "CASH")?;
    let items = grant_rewards(
        state,
        package,
        now,
        &[RewardBundle::new(DIAMOND, amount, "DIAMOND")],
    )?;
    Ok(BuyOutcome::accepted(items))
}

pub fn gp_good_can_buy_without_payment(tables: &ShopTables, good_id: &str) -> bool {
    find_gp_pack(tables.table(ShopListKind::Gp), good_id).is_some_and(|(pack, sub)| {
        sub != "monthlySub" && (is_free_gp(pack) || diamond_level_gp_price(pack, sub).is_some())
    })
}

/// Only the native single-purchase level-pack shape explicitly priced solely in
/// in-game Originite Prime. A numeric price alone never identifies currency.
pub(in crate::economy) fn diamond_level_gp_price(pack: &Value, sub: &str) -> Option<i64> {
    if sub != "level"
        || pack["currencyUnit"].as_str() != Some("DIAMOND")
        || pack["currencyAvailableList"]
            .as_array()
            .is_none_or(|units| units.len() != 1 || units[0].as_str() != Some("DIAMOND"))
        || pack["availCount"].as_i64() != Some(1)
        || !pack["playerLevel"].as_i64().is_some_and(|level| level > 0)
    {
        return None;
    }
    pack["price"].as_i64().filter(|&price| price > 0)
}

pub(in crate::economy) fn is_free_gp(pack: &Value) -> bool {
    pack.field_i64("price") == Some(0)
        && pack.field_i64("availCount").is_some_and(|count| count > 0)
}

pub(in crate::economy) enum PackPayment<'a> {
    Direct { free_cash: bool },
    Order(&'a mut crate::pay::PayConfirmOutcome),
    Ticket(&'a str),
}

pub(in crate::economy) fn buy_gp_good(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    tables: &ShopTables,
    good_id: &str,
    payment: PackPayment<'_>,
) -> RuleResult<BuyOutcome> {
    crate::shop::refresh_gp_shop(state, tables, now)?;
    if tables.original_catalog() {
        if let Some(pkg) = package {
            let catalog = crate::depot::special_recruit::catalog(pkg);
            if let Some((offer, voucher)) = catalog.option(good_id) {
                if !matches!(
                    payment,
                    PackPayment::Direct { free_cash: true } | PackPayment::Order(_)
                ) {
                    return Ok(BuyOutcome::rejected());
                }
                return atomic_purchase(state, |next| {
                    if offer.window(next, now).is_none() {
                        return Ok(BuyOutcome::rejected());
                    }
                    if !offer.can_choose(next, good_id) {
                        return Ok(BuyOutcome::rejected());
                    }
                    let expiry = offer
                        .expiry(now)
                        .filter(|v| *v > now)
                        .or_internal("定制寻访券缺少有效期限")?;
                    dtnext_rules_core::item::consumable::grant(
                        next,
                        voucher,
                        "VOUCHER_CGACHA",
                        1,
                        expiry,
                    )?;
                    PurchaseHistory::record_pack(next, offer.ledger(), good_id)?;
                    Ok(BuyOutcome::accepted(vec![RewardBundle::new(voucher, 1, "VOUCHER_CGACHA")]))
                });
            }
        }
    }
    let ticket = match payment {
        PackPayment::Ticket(id) => {
            Some((package.or_internal("内容包未加载，无法校验组合包票券")?, id))
        }
        PackPayment::Direct { .. } | PackPayment::Order(_) => None,
    };
    let at = crate::shop::shelf_time(state, now);
    let effective = tables.gp_at(at);
    let Some((pack, sub)) = find_gp_pack(&effective, good_id) else {
        return Ok(BuyOutcome::rejected());
    };
    let offer_time = if sub == "monthly" { at } else { now };
    let diamond_price = diamond_level_gp_price(pack, sub);
    let permitted = match payment {
        PackPayment::Order(_) => true,
        PackPayment::Direct { free_cash } => free_cash || is_free_gp(pack) || diamond_price.is_some(),
        PackPayment::Ticket(_) => {
            sub != "backflow" && (pack["currencyUnit"] != "DIAMOND" || is_free_gp(pack))
        }
    };
    if sub == "monthlySub"
        || !permitted
        || !tables.gp_pack_sellable(package, state, offer_time, good_id, pack, sub)
    {
        return Ok(BuyOutcome::rejected());
    }
    if sub == "backflow" {
        let Some(package) = package else {
            return Ok(BuyOutcome::rejected());
        };
        if pack["type"] == 3 {
            return atomic_purchase(state, |next| {
                let Some(rewards) = crate::checkin::buy_newbie_pack(next, package, now, good_id)?
                else {
                    return Ok(BuyOutcome::rejected());
                };
                Ok(BuyOutcome::accepted(rewards))
            });
        }
        let offer = some_or!(
            pack_offer(state, package, now, good_id),
            return Ok(BuyOutcome::rejected())
        );
        let mut items = match offer {
            PackOffer::Progress { .. } => Vec::new(),
            PackOffer::Once { .. } => {
                let rewards = gp_pack_rewards(Some(package), pack);
                if rewards.is_empty() {
                    return Ok(BuyOutcome::rejected());
                }
                crate::grant::grant_activity_rewards(
                    state, package, now, "backflow", &rewards, None,
                )?
            }
        };
        let Some(reward) = crate::backflow::mark_pack_purchased(state, package, now, good_id)?
        else {
            return Ok(BuyOutcome::rejected());
        };
        dtnext_rules_core::reward::merge_items(&mut items, reward.items);
        return Ok(BuyOutcome::accepted(items));
    }
    if let Some((pkg, id)) = ticket {
        let Some(price) = pack.field_i64("price") else {
            return Ok(BuyOutcome::rejected());
        };
        if gp_ticket_price(pkg, id) != Some(price) || !accepts_ticket(pack, id, price) {
            return Ok(BuyOutcome::rejected());
        }
    }
    if gp_purchase_limit_reached(state, sub, good_id, pack) {
        return Ok(BuyOutcome::rejected());
    }
    let mut rewards = gp_pack_rewards(package, pack);
    if rewards.is_empty() {
        return Ok(BuyOutcome::rejected());
    }
    let avail = pack.field_i64("availCount").or_internal("礼包缺少限购数量")?;
    atomic_purchase(state, |candidate| {
        let debit = match ticket {
            Some((_, id)) => Some((
                Currency::Item {
                    id: id.into(),
                    ty: item_type_of(package, id),
                },
                1,
            )),
            None => diamond_price.map(|price| (Currency::item(DIAMOND, Some("DIAMOND")), price)),
        };
        if let Some((currency, price)) = debit {
            if !charge(candidate, package, now, &currency, price)? {
                return Ok(BuyOutcome::rejected());
            }
        }
        if avail > 0 {
            PurchaseHistory::record_pack(candidate, sub, good_id)?;
        }
        let subscription = rewards
            .iter()
            .position(|row| row.item_type == "MCARD_VOUCHER")
            .map(|index| rewards.remove(index));
        let mut items = items::grant_gp_rewards(
            candidate, package, tables.voucher.as_deref(), now, &rewards, good_id,
        )?;
        if let Some(voucher) = subscription {
            let pkg = package.or_internal("月卡兑换凭证需要内容包")?;
            RuleError::internal_if(
                voucher.count != 1
                    || item_type_of(package, &voucher.id).as_deref() != Some("MCARD_VOUCHER"),
                "组合包月卡兑换凭证配置无效",
            )?;
            let monthly_id = crate::shop::monthly_sub_good_id(package).or_internal("月卡商品缺失")?;
            let Some(monthly) = crate::pay::deliver_subscription(
                candidate, pkg, now, tables, &monthly_id, crate::pay::SubscriptionSource::Voucher,
            )? else {
                return Ok(BuyOutcome::rejected());
            };
            if let PackPayment::Order(receipt) = payment {
                receipt.extended_monthly_sub = monthly.extended_monthly_sub;
                receipt.check_in_items = monthly.check_in_items;
            } else {
                // 票券兑换和直购响应只有 items，已签到时一起展示补发的当天奖励。
                monthly.defer_subscription_notice(candidate)?;
                dtnext_rules_core::reward::merge_items(&mut items, monthly.check_in_items);
            }
            dtnext_rules_core::reward::merge_items(&mut items, monthly.items);
        }
        Ok(BuyOutcome::accepted(items))
    })
}
