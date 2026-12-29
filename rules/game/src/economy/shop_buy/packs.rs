//! Store gear packs, verified cash fulfillment, and timed reward/instance delivery.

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
        let mut items = shop_items::grant_gp_rewards(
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

pub(crate) mod shop_items {
    use dtnext_rules_core::item::consumable;
    use dtnext_rules_core::prelude::*;
    use dtnext_rules_core::reward::{merge_item, ITEM_TYPE_ENUM};
    use dtnext_rules_core::tables::{ITEM_TABLE, SHOP_CLIENT_TABLE};

    const MAX_COUNT: i64 = i32::MAX as i64;

    /// 先规划整笔扣费，足额才写；显式实例只支付该实例，不借用其它实例或 inventory。
    pub(crate) fn charge_consumable(
        state: &mut PlayerState,
        now: i64,
        item_id: &str,
        inst_id: Option<i64>,
        amount: i64,
    ) -> RuleResult<bool> {
        RuleError::internal_if(amount < 0 || item_id.is_empty(), "商店消耗品扣费配置无效")?;
        if amount == 0 {
            return Ok(true);
        }
        if inst_id.is_some_and(|id| id <= 0) {
            return Ok(false);
        }
        let Some(payment) = consumable::payment(state, now, item_id, inst_id, amount)? else {
            return Ok(false);
        };
        payment.apply(state)?;
        Ok(true)
    }

    /// 原生改名商品按其物品 ID 的期限发放实例，不以停售日作为到期日。
    pub(in crate::economy) fn rename_valid_days(
        package: &Package,
        good_id: &str,
        item_id: &str,
    ) -> RuleResult<Option<i64>> {
        if package.release.is_none() {
            return Ok(None);
        }
        let native = package.record(SHOP_CLIENT_TABLE, "ShopGPDataDict", good_id);
        if !native.is_some_and(|row| {
            row.str("GoodId") == Some(good_id)
                && row
                    .str("GiftPackageId")
                    .is_some_and(|id| id.starts_with("Once_"))
        }) {
            return Ok(None);
        }
        let rows = package
            .root(ITEM_TABLE)
            .and_then(|table| table.list("ItemTimeLimit"))
            .or_internal("改名礼包物品期限表未加载")?;
        let mut dates = rows.records().filter(|row| row.str("Key") == Some(item_id));
        let days = dates
            .next()
            .and_then(|row| row.i64("Value"))
            .filter(|days| *days > 0 && dates.next().is_none())
            .or_internal("改名礼包缺少唯一且有效的物品期限")?;
        Ok(Some(days))
    }

    #[derive(Clone, Copy)]
    struct PackClaim<'a> {
        good_id: &'a str,
        now: i64,
    }

    fn consumable_expiry(
        package: &Package,
        voucher: Option<&crate::VoucherTable>,
        reward: &RewardBundle,
        gift: Option<PackClaim<'_>>,
    ) -> RuleResult<i64> {
        let item_type = package
            .item(&reward.id)
            .and_then(|item| item.enum_name("ItemType", ITEM_TYPE_ENUM));
        RuleError::internal_if(
            item_type != Some(reward.item_type.as_str()),
            "商店消耗品类型与内容包不一致",
        )?;
        let time_limited = package
            .contains_key(ITEM_TABLE, "ItemTimeLimit", &reward.id)
            .or_internal("商店物品期限索引未加载")?;
        let permanent = package.release.is_some()
            && reward.item_type == "VOUCHER_PICK"
            && voucher.is_some_and(|table| table.permanent_char_pick(package, &reward.id));
        if !time_limited
            && (permanent
                || reward.item_type == "ITEM_PACK"
                || reward.item_type == "VOUCHER_SKIN_V2"
                    && reward.id == crate::shop_buy::REVIEW_SKIN_VOUCHER)
        {
            return Ok(-1);
        }
        if let Some(claim) = gift {
            if reward.item_type == "VOUCHER_PICK" && !time_limited {
                let window = crate::depot::voucher_info(Some(package), voucher, &reward.id)
                    .filter(|info| info.voucher_type == "CHAR_VOUCHER" && info.pick_num == 1)
                    .and_then(|info| info.valid_time);
                if let Some((start, end)) = window {
                    if start > 0 && start <= claim.now && claim.now < end {
                        return Ok(end);
                    }
                }
            }
            if !time_limited
                && matches!(
                    reward.item_type.as_str(),
                    "VOUCHER_SKIN"
                        | "VOUCHER_ELITE_II_4"
                        | "VOUCHER_ELITE_II_5"
                        | "VOUCHER_ELITE_II_6"
                        | "VOUCHER_LEVELMAX_4"
                        | "VOUCHER_LEVELMAX_5"
                        | "VOUCHER_LEVELMAX_6"
                        | "VOUCHER_SKILL_SPECIALLEVELMAX_4"
                        | "VOUCHER_SKILL_SPECIALLEVELMAX_5"
                        | "VOUCHER_SKILL_SPECIALLEVELMAX_6"
                )
            {
                return Ok(-1);
            }
            if package.release.is_some()
                && crate::depot::supply_choice_unit(&reward.id, &reward.item_type).is_some()
                && crate::depot::voucher_info(Some(package), None, &reward.id).is_some()
            {
                let expiry = if reward.item_type == "MATERIAL_ISSUE_VOUCHER"
                    && !reward.id.ends_with("_perm")
                {
                    crate::shop::next_material_expiry(claim.now)
                } else {
                    -1
                };
                return Ok(expiry);
            }
        }
        if reward.item_type == "RENAMING_CARD" && reward.count == 1 {
            if let Some(claim) = gift {
                if let Some(days) = rename_valid_days(package, claim.good_id, &reward.id)? {
                    if let Some(expiry) = days
                        .checked_mul(86_400)
                        .and_then(|seconds| claim.now.checked_add(seconds))
                        .filter(|&expiry| claim.now > 0 && expiry > claim.now)
                    {
                        return Ok(expiry);
                    }
                    return Err(RuleError::internal("改名礼包期限超出范围"));
                }
            }
        }
        // 不把其它来源的限时商品推断为永久或借用货架的停售时间。
        Err(RuleError::internal(format!(
            "商店消耗品缺少已核验的发放期限：{} ({})",
            reward.id, reward.item_type
        )))
    }

    struct PlannedReward {
        reward: RewardBundle,
        expiry: Option<i64>,
    }

    fn plan_reward(
        package: Option<&Package>,
        voucher: Option<&crate::VoucherTable>,
        reward: &RewardBundle,
        gift: Option<PackClaim<'_>>,
        depth: usize,
        plan: &mut Vec<PlannedReward>,
    ) -> RuleResult {
        RuleError::internal_if(
            reward.id.is_empty() || !(1..=MAX_COUNT).contains(&reward.count),
            "商店奖励物品或数量配置无效",
        )?;
        if reward.opens_on_grant(package)? {
            RuleError::internal_if(depth >= 8, "商店礼包嵌套过深")?;
            let package = package.or_internal("商店礼包需要内容包")?;
            for nested in reward.unpack(package)? {
                plan_reward(Some(package), None, &nested, None, depth + 1, plan)?;
            }
            return Ok(());
        }
        let expiry = if dtnext_rules_core::item::is_consumable_type(&reward.item_type) {
            let package = package.or_internal("商店消耗品奖励需要内容包")?;
            Some(consumable_expiry(package, voucher, reward, gift)?)
        } else {
            if reward.item_type == "CHAR" {
                let package = package.or_internal("商店干员奖励需要内容包")?;
                RuleError::internal_if(
                    reward.count > crate::grant::MAX_CHAR_GRANTS_PER_BUNDLE
                        || package.character(&reward.id).is_none(),
                    "商店干员奖励配置缺失或数量超限",
                )?;
            } else if !dtnext_rules_core::item::is_direct_reward_type(&reward.item_type) {
                return Err(RuleError::internal(format!(
                    "商店奖励类型尚不支持：{}",
                    reward.item_type
                )));
            }
            None
        };
        plan.push(PlannedReward {
            reward: reward.clone(),
            expiry,
        });
        Ok(())
    }

    pub(crate) fn grant_rewards(
        state: &mut PlayerState,
        package: Option<&Package>,
        now: i64,
        rewards: &[RewardBundle],
    ) -> RuleResult<Vec<RewardBundle>> {
        grant_rewards_with_voucher(state, package, None, now, rewards)
    }

    pub(in crate::economy) fn grant_rewards_with_voucher(
        state: &mut PlayerState,
        package: Option<&Package>,
        voucher: Option<&crate::VoucherTable>,
        now: i64,
        rewards: &[RewardBundle],
    ) -> RuleResult<Vec<RewardBundle>> {
        issue_rewards(state, package, voucher, now, rewards, None)
    }

    pub(in crate::economy) fn grant_gp_rewards(
        state: &mut PlayerState,
        package: Option<&Package>,
        voucher: Option<&crate::VoucherTable>,
        now: i64,
        rewards: &[RewardBundle],
        good_id: &str,
    ) -> RuleResult<Vec<RewardBundle>> {
        issue_rewards(state, package, voucher, now, rewards, Some(PackClaim { good_id, now }))
    }

    fn issue_rewards(
        state: &mut PlayerState,
        package: Option<&Package>,
        voucher: Option<&crate::VoucherTable>,
        now: i64,
        rewards: &[RewardBundle],
        gift: Option<PackClaim<'_>>,
    ) -> RuleResult<Vec<RewardBundle>> {
        let mut plan = Vec::new();
        for reward in rewards {
            plan_reward(package, voucher, reward, gift, 0, &mut plan)?;
        }
        crate::grant::checked_totals(state, plan.iter().map(|row| &row.reward))
            .filter(|totals| totals.values().all(|&count| count <= MAX_COUNT))
            .or_internal("商店合并奖励数量或库存溢出")?;
        state.try_update(|next| {
            let mut items = Vec::new();
            for planned in plan {
                crate::grant::grant_exact(next, package, now, &planned.reward, planned.expiry)?;
                merge_item(&mut items, planned.reward);
            }
            Ok(items)
        })
    }
}
