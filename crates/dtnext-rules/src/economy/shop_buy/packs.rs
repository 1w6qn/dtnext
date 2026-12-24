//! Store gear packs, verified cash fulfillment, and timed reward/instance delivery.

use super::*;
use dtnext_rules_core::backflow::{pack_offer, PackOffer};

fn gp_purchase_count(state: &mut PlayerState, sub: &str, good_id: &str) -> i64 {
    let node = state.get(&["shop", "GP", sub]).unwrap_or_default();
    node["info"]
        .array_items()
        .filter(|row| row.field_str("id") == Some(good_id))
        .filter_map(|row| field_i64(row, "count"))
        .fold(0, i64::max)
}

pub(in crate::economy) fn gp_purchase_limit_reached(
    state: &mut PlayerState,
    sub: &str,
    good_id: &str,
    pack: &Value,
) -> bool {
    field_i64(pack, "availCount")
        .is_some_and(|limit| limit > 0 && gp_purchase_count(state, sub, good_id) >= limit)
}

fn find_gp_pack<'a>(gp: &'a Value, good_id: &str) -> Option<(&'a Value, &'static str)> {
    for (sub, group) in [("weekly", "weeklyGroup"), ("monthly", "monthlyGroup")] {
        if let Some(pack) = gp
            .get(group)
            .and_then(|value| value.get("packages"))
            .and_then(|packages| packages.get(good_id))
        {
            return Some((pack, sub));
        }
    }
    for (sub, key) in [
        ("monthlySub", "monthlySub"),
        ("level", "levelGP"),
        ("oneTime", "oneTimeGP"),
        ("choose", "chooseGroup"),
        ("backflow", "condtionTriggerGroup"),
    ] {
        let list = some_or!(gp.get(key).and_then(Value::as_array), continue);
        if let Some(pack) = list
            .iter()
            .find(|pack| pack.field_str("goodId") == Some(good_id))
        {
            return Some((pack, sub));
        }
    }
    None
}

pub(crate) fn gp_pack_rewards(package: Option<&Package>, pack: &Value) -> Vec<RewardBundle> {
    let items = some_or!(pack.field_array("items"), return Vec::new());
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let id = some_or!(
            item.field_str("id").filter(|id| !id.is_empty()),
            return Vec::new()
        );
        let count = field_i64(item, "count").unwrap_or(0);
        let ty = item
            .field_str("type")
            .map(str::to_string)
            .or_else(|| item_type_of(package, id))
            .unwrap_or_default();
        if count <= 0 || ty.is_empty() {
            return Vec::new();
        }
        out.push(RewardBundle::new(id, count, ty));
    }
    out
}

/// 组合包票券（GIFTPACKAGE_TKT）可兑价格档：取 `Usage` 文案里 `￥` 之后的数字。
pub(in crate::economy) fn gp_ticket_price(package: &Package, ticket_id: &str) -> Option<i64> {
    let record = package.record(ITEM_TABLE, ITEM_CONTAINER, ticket_id)?;
    let ty = record.i64(ITEM_TYPE_FIELD).unwrap_or(-1);
    if package.enum_name(ITEM_TYPE_ENUM, ty) != Some(GP_TICKET_TYPE) {
        return None;
    }
    let usage = record.str("Usage").unwrap_or("");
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
    if !crate::shop::cash_good_sellable(good) {
        return Ok(BuyOutcome::rejected());
    }
    let raw_id = some_or!(good.field_str("goodId"), return Ok(BuyOutcome::rejected()));
    let canonical = strip_revision_suffix(raw_id);
    let first_purchase = !purchased_contains(state, "CASH", canonical);
    let diamonds = field_i64(good, "diamondNum").unwrap_or(0);
    let plus = field_i64(good, "plusNum").unwrap_or(0);
    let double_count = field_i64(good, "doubleCount").unwrap_or(0);
    // PRTS 源石交易所的 doubleCount 已含首充赠送量，不能再加 plusNum。
    let amount = if first_purchase && double_count > 0 {
        double_count
    } else {
        diamonds.saturating_add(plus)
    };
    if amount <= 0 {
        return Ok(BuyOutcome::rejected());
    }
    record_purchase(state, "CASH", canonical, 1)?;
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
        && field_i64(pack, "availCount").is_some_and(|count| count > 0)
}

#[derive(Clone, Copy)]
pub(in crate::economy) enum PackPayment<'a> {
    Direct { paid_or_developer: bool },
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
                    PackPayment::Direct {
                        paid_or_developer: true
                    }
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
                        1,
                        expiry,
                        dtnext_rules_core::item::consumable::GrantSource::Shop,
                    )?;
                    add_purchase(next, &["shop", "GP", offer.ledger(), "info"], good_id, 1)?;
                    Ok(BuyOutcome::accepted(vec![GrantedItem {
                        id: voucher.to_owned(),
                        ty: "VOUCHER_CGACHA".into(),
                        count: 1,
                    }]))
                });
            }
        }
    }
    let ticket = match payment {
        PackPayment::Ticket(id) => {
            Some((package.or_internal("内容包未加载，无法校验组合包票券")?, id))
        }
        PackPayment::Direct { .. } => None,
    };
    let effective = tables.gp_at(now);
    let Some((pack, sub)) = find_gp_pack(&effective, good_id) else {
        return Ok(BuyOutcome::rejected());
    };
    let diamond_price = diamond_level_gp_price(pack, sub);
    let permitted = match payment {
        PackPayment::Direct { paid_or_developer } => {
            paid_or_developer || is_free_gp(pack) || diamond_price.is_some()
        }
        PackPayment::Ticket(_) => {
            sub != "backflow" && (pack["currencyUnit"] != "DIAMOND" || is_free_gp(pack))
        }
    };
    if sub == "monthlySub"
        || !permitted
        || !tables.gp_pack_sellable(package, state, now, good_id, pack, sub)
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
        let Some(price) = field_i64(pack, "price") else {
            return Ok(BuyOutcome::rejected());
        };
        if gp_ticket_price(pkg, id) != Some(price) || !accepts_ticket(pack, id, price) {
            return Ok(BuyOutcome::rejected());
        }
    }
    if gp_purchase_limit_reached(state, sub, good_id, pack) {
        return Ok(BuyOutcome::rejected());
    }
    let rewards = gp_pack_rewards(package, pack);
    if rewards.is_empty() {
        return Ok(BuyOutcome::rejected());
    }
    // Payment eligibility is settled above; item lifetime depends on the verified SKU, not the payment method.
    let avail = field_i64(pack, "availCount").unwrap_or(0);
    let gift = Some(good_id);
    let settle = |candidate: &mut PlayerState| {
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
            add_purchase(candidate, &["shop", "GP", sub, "info"], good_id, 1)?;
        }
        let items = shop_items::grant_gp_rewards(candidate, package, now, &rewards, gift)?;
        Ok(BuyOutcome::accepted(items))
    };
    match payment {
        PackPayment::Ticket(_) => settle(state),
        PackPayment::Direct { .. } => atomic_purchase(state, settle),
    }
}

pub(crate) mod shop_items {
    use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
    use dtnext_rules_core::item::consumable::{self, GrantSource};
    use dtnext_rules_core::prelude::*;
    use dtnext_rules_core::reward::{merge_item, merge_items, ITEM_TYPE_ENUM};
    use dtnext_rules_core::tables::{ITEMS_CONTAINER, ITEM_CLASS, ITEM_TABLE, SHOP_CLIENT_TABLE};
    use std::collections::BTreeMap;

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
        let selected = match inst_id {
            Some(id) => match i32::try_from(id).ok().filter(|id| *id > 0) {
                Some(id) => Some(id),
                None => return Ok(false),
            },
            None => None,
        };
        let mut instances = consumable::shop_payment_instances(state, item_id)?;
        // 原生按 ts 升序使用，同期限按实例数值升序保证结果确定。
        instances.retain(|instance| {
            instance.count > 0
                && (instance.ts < 0 || instance.ts > now)
                && selected.map_or(true, |id| instance.id == id)
        });
        instances.sort_by(|a, b| a.ts.cmp(&b.ts).then_with(|| a.id.cmp(&b.id)));
        let mut remaining = amount;
        let mut plan = Vec::new();
        for instance in instances {
            let debit = remaining.min(instance.count);
            plan.push((instance.key, instance.count - debit));
            remaining -= debit;
            if remaining == 0 {
                break;
            }
        }
        if remaining != 0 {
            return Ok(false);
        }
        state.try_update(|next| {
            for (key, count) in plan {
                next.set_i64(&["consumable", item_id, &key, "count"], count)?;
            }
            Ok(true)
        })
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
            .root_record(ITEM_TABLE, ITEM_CLASS)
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
            .record(ITEM_TABLE, ITEMS_CONTAINER, &reward.id)
            .and_then(|item| item.i64("ItemType"))
            .and_then(|value| package.enum_name(ITEM_TYPE_ENUM, value));
        RuleError::internal_if(
            item_type != Some(reward.item_type.as_str()),
            "商店消耗品类型与内容包不一致",
        )?;
        let timed_items = package
            .keys(ITEM_TABLE, "ItemTimeLimit")
            .or_internal("商店物品期限索引未加载")?;
        let permanent = package.release.is_some()
            && reward.item_type == "VOUCHER_PICK"
            && voucher.is_some_and(|table| table.permanent_char_pick(package, &reward.id));
        if permanent && !timed_items.iter().any(|id| id == &reward.id) {
            return Ok(-1);
        }
        if let Some(claim) = gift {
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

    fn ordinary_reward_supported(item_type: &str) -> bool {
        dtnext_rules_core::item::status_field(item_type).is_some()
            || matches!(
                item_type,
                "MATERIAL"
                    | "CARD_EXP"
                    | "ACTIVITY_COIN"
                    | "ACTIVITY_ITEM"
                    | "PLOT_ITEM"
                    | "TKT_GACHA_PRSV"
                    | "EPGS_COIN"
                    | "REP_COIN"
                    | "VOUCHER_FULL_POTENTIAL"
                    | "SO_CHAR_EXP"
                    | "AP_GAMEPLAY"
                    | "FURN"
                    | "CHAR_SKIN"
                    | "HOME_BACKGROUND"
                    | "PLAYER_AVATAR"
                    | "CHAR"
            )
    }

    /// 收藏包严格展开，不能复用通用管道里跳过缺失条目、夹断数量的宽松解码。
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
        if reward.item_type == "UNI_COLLECTION" {
            RuleError::internal_if(depth >= 8, "商店家具收藏包嵌套过深")?;
            let package = package.or_internal("商店家具收藏包需要内容包")?;
            let contents = package
                .record(ITEM_TABLE, "UniCollectionInfo", &reward.id)
                .and_then(|record| record.list("UniqueItem"))
                .filter(|list| !list.is_empty())
                .or_internal("商店家具收藏包内容缺失或为空")?;
            for index in 0..contents.len() {
                let nested = contents
                    .table(index)
                    .or_internal("商店家具收藏包条目无效")?;
                let id = nested
                    .nonempty_str("Id")
                    .or_internal("商店家具收藏包物品 ID 缺失")?;
                let item_type = nested
                    .i64("Type")
                    .and_then(|value| package.enum_name(ITEM_TYPE_ENUM, value))
                    .or_internal("商店家具收藏包奖励类型无效")?;
                let count = nested
                    .i64("Count")
                    .filter(|count| *count > 0)
                    .and_then(|count| count.checked_mul(reward.count))
                    .filter(|count| *count <= MAX_COUNT)
                    .or_internal("商店家具收藏包奖励数量无效或溢出")?;
                plan_reward(
                    Some(package),
                    None,
                    &RewardBundle::new(id, count, item_type),
                    None,
                    depth + 1,
                    plan,
                )?;
            }
            return Ok(());
        }
        let expiry = if dtnext_rules_core::item::is_consumable_type(&reward.item_type) {
            let package = package.or_internal("商店消耗品奖励需要内容包")?;
            Some(consumable_expiry(package, voucher, reward, gift)?)
        } else {
            if !ordinary_reward_supported(&reward.item_type) {
                return Err(RuleError::internal(format!(
                    "商店奖励类型尚不支持：{}",
                    reward.item_type
                )));
            }
            if reward.item_type == "CHAR" {
                let package = package.or_internal("商店干员奖励需要内容包")?;
                RuleError::internal_if(
                    reward.count > 8
                        || package
                            .record(CHARACTER_TABLE, CHARS_CONTAINER, &reward.id)
                            .is_none(),
                    "商店干员奖励配置缺失或数量超限",
                )?;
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
    ) -> RuleResult<Vec<GrantedItem>> {
        grant_rewards_with_voucher(state, package, None, now, rewards)
    }

    pub(in crate::economy) fn grant_rewards_with_voucher(
        state: &mut PlayerState,
        package: Option<&Package>,
        voucher: Option<&crate::VoucherTable>,
        now: i64,
        rewards: &[RewardBundle],
    ) -> RuleResult<Vec<GrantedItem>> {
        issue_rewards(state, package, voucher, now, rewards, None)
    }

    pub(in crate::economy) fn grant_gp_rewards(
        state: &mut PlayerState,
        package: Option<&Package>,
        now: i64,
        rewards: &[RewardBundle],
        gift_good: Option<&str>,
    ) -> RuleResult<Vec<GrantedItem>> {
        let gift = gift_good.map(|good_id| PackClaim { good_id, now });
        issue_rewards(state, package, None, now, rewards, gift)
    }

    fn issue_rewards(
        state: &mut PlayerState,
        package: Option<&Package>,
        voucher: Option<&crate::VoucherTable>,
        now: i64,
        rewards: &[RewardBundle],
        gift: Option<PackClaim<'_>>,
    ) -> RuleResult<Vec<GrantedItem>> {
        let mut plan = Vec::new();
        for reward in rewards {
            plan_reward(package, voucher, reward, gift, 0, &mut plan)?;
        }
        let mut totals = BTreeMap::<(&str, &str), i64>::new();
        for planned in &plan {
            let reward = &planned.reward;
            let total = totals
                .entry((reward.item_type.as_str(), reward.id.as_str()))
                .or_default();
            *total = total
                .checked_add(reward.count)
                .filter(|count| *count <= MAX_COUNT)
                .or_internal("商店合并奖励数量超出 Int32")?;
        }
        state.try_update(|next| {
            let mut items = Vec::new();
            for planned in plan {
                let reward = planned.reward;
                if let Some(expiry) = planned.expiry {
                    consumable::grant(next, &reward.id, reward.count, expiry, GrantSource::Shop)?;
                    merge_item(
                        &mut items,
                        GrantedItem {
                            id: reward.id,
                            count: reward.count,
                            ty: reward.item_type,
                        },
                    );
                } else {
                    let granted = crate::grant::grant_rewards(
                        next,
                        package,
                        now,
                        std::slice::from_ref(&reward),
                    )?;
                    if granted.len() != 1
                        || granted[0].id != reward.id
                        || granted[0].ty != reward.item_type
                        || granted[0].count != reward.count
                    {
                        return Err(RuleError::internal("商店奖励未完整发放"));
                    }
                    merge_items(&mut items, granted);
                }
            }
            Ok(items)
        })
    }
}
