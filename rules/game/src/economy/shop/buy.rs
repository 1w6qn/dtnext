mod collectibles;
mod packs;
mod purchase;
mod transaction;

use self::shop_items::{charge_consumable, grant_rewards};
use crate::shop::{
    good_window_open, skin_exists, store_key, value_i64, PurchaseHistory, ShopListKind, ShopTables,
};
use dtnext_rules_core::character::{
    CHARACTER_TABLE as CHAR_TABLE, CHARS_CONTAINER as CHAR_CONTAINER,
};
use dtnext_rules_core::item::{is_consumable_type, Resource};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::reward::{merge_item, ITEM_TYPE_ENUM};
use dtnext_rules_core::tables::{
    GACHA_TABLE, ITEMS_CONTAINER as ITEM_CONTAINER, ITEM_TABLE,
};

pub(crate) use collectibles::blindbox_open;
use collectibles::{buy_furni_good, buy_furni_group, buy_gacha_skin_good, buy_skin_good};
pub use collectibles::{
    decompose_potential_item, redeem_review_skin, review_skin_voucher_detail, use_voucher_skin,
    REVIEW_SKIN_VOUCHER,
};
pub use packs::gp_good_can_buy_without_payment;
pub(in crate::economy) use packs::{
    accepts_ticket, buy_cash_good, buy_gp_good, diamond_level_gp_price, gp_purchase_limit_reached,
    gp_ticket_price, is_free_gp, PackPayment,
};
pub(crate) use packs::{gp_pack_rewards, items as shop_items};

pub use purchase::{purchase_shop_good, ShopInputs, ShopPurchase};
pub use transaction::net_debits;

/// 购买结果：`accepted = false` 表示业务拒绝且未提交状态；调用方必须返回明确错误。
#[derive(Debug, Clone, Default)]
pub struct BuyOutcome {
    pub accepted: bool,
    pub items: Vec<RewardBundle>,
    pub reward_items: Vec<Value>,
    /// 中坚甄选合同对应原生 RewardItemModel.charGet。
    pub selected_char: Option<crate::char_grant::CharGetOutcome>,
    pub skin_id: Option<String>,
}

impl BuyOutcome {
    pub fn require_accepted(self) -> RuleResult<Self> {
        if self.accepted {
            Ok(self)
        } else {
            Err(RuleError::bad_request("商品不可购买、已达限购或余额不足"))
        }
    }

    fn accepted(items: Vec<RewardBundle>) -> Self {
        Self {
            accepted: true,
            items,
            ..Self::default()
        }
    }

    fn rejected() -> Self {
        Self::default()
    }
}

const DIAMOND: &str = "4002";
const FURNI_COIN: &str = "3401";
const GP_TICKET_TYPE: &str = "GIFTPACKAGE_TKT";

#[derive(Debug, Clone)]
enum Currency {
    Item { id: String, ty: Option<String> },
    SocialPoint,
}

impl Currency {
    fn item(id: &str, ty: Option<&str>) -> Self {
        Self::Item {
            id: id.to_string(),
            ty: ty.map(str::to_string),
        }
    }
}

fn item_type_of(package: Option<&Package>, item_id: &str) -> Option<String> {
    dtnext_rules_core::item::item_type_name(package?, item_id)
}

fn charge(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    currency: &Currency,
    amount: i64,
) -> RuleResult<bool> {
    RuleError::internal_if(amount < 0, "商品价格为负数")?;
    if amount == 0 {
        return Ok(true);
    }
    let resource = match currency {
        Currency::SocialPoint => Resource::Wallet(dtnext_state::WalletCurrency::SocialPoint),
        Currency::Item { id, ty } => {
            let resolved = match package {
                Some(_) => item_type_of(package, id),
                None => ty.clone(),
            };
            let ty = resolved.as_deref().or_internal("商店货币类型无效")?;
            if is_consumable_type(ty) {
                return charge_consumable(state, now, id, None, amount);
            }
            Resource::of(ty, id, None)
        }
    };
    if resource.balance(state) < amount {
        return Ok(false);
    }
    resource.debit(state, package.map(|pkg| (pkg, now)), "货币", amount)?;
    Ok(true)
}

fn open_good<'a>(table: &'a Value, list: &str, id: &str, now: i64) -> Option<&'a Value> {
    table
        .field_array(list)?
        .iter()
        .find(|good| good.field_str("goodId") == Some(id) && good_window_open(good, now))
}

fn positive_count(count: i64) -> RuleResult<i64> {
    if count <= 0 || count > i64::from(i32::MAX) {
        return Err(RuleError::bad_request(format!("非法购买数量：{count}")));
    }
    Ok(count)
}

fn set_store_entry(
    state: &mut PlayerState,
    path: &[&str],
    id: &str,
    value: Value,
) -> RuleResult {
    if state.object_row(path).is_some_and(|row| !row.is_object()) {
        state.set_value(path, json!({ (id): value }))?;
    } else {
        state.set_value_with_delta_root(path, &[id], value)?;
    }
    Ok(())
}

fn prepare_store_purchase(
    state: &mut PlayerState,
    inputs: &ShopInputs<'_>,
    now: i64,
    kind: ShopListKind,
    count: i64,
) -> RuleResult {
    let ShopInputs {
        package,
        shop: tables,
        ..
    } = *inputs;
    positive_count(count)?;
    if kind == ShopListKind::Low {
        // 先切换期次，避免旧账本误判新商品已购。
        crate::shop::refresh_ls_shop(state, tables, now)?;
    }
    if kind == ShopListKind::Social {
        if let Some(package) = package {
            crate::credit_shop::settle_daily_carryover(state, package, now)?;
        }
        crate::credit_shop::refresh_daily(state, now)?;
    }
    if matches!(kind, ShopListKind::Lmtgs | ShopListKind::Epgs) {
        if let Some(package) = package {
            crate::limited_shop::settle_expired_contracts(state, package, now)?;
        }
    }
    Ok(())
}

fn buy_store_good(
    state: &mut PlayerState,
    inputs: &ShopInputs<'_>,
    now: i64,
    kind: ShopListKind,
    good_id: &str,
    count: i64,
) -> RuleResult<BuyOutcome> {
    use std::borrow::Cow;
    use ShopListKind::*;
    let ShopInputs {
        package,
        shop: tables,
        gacha,
        voucher,
        ..
    } = *inputs;
    let at = if kind == Low { crate::shop::shelf_time(state, now) } else { now };
    let table = match kind {
        Social => Cow::Owned(
            tables
                .social_list(package, state, now)
                .map_err(RuleError::internal)?,
        ),
        Lmtgs => Cow::Owned(crate::limited_shop::list_body(tables, gacha, now)),
        Low => {
            let low = tables.low_at(at);
            if crate::shop::availability::low_catalog(&low, at).is_err() {
                return Ok(BuyOutcome::rejected());
            }
            low
        }
        Rep => Cow::Owned(tables.rep_list_at(now)),
        High | Classic | Extra => tables.exchange_at(kind, package, gacha, now),
        _ => Cow::Borrowed(tables.table(kind)),
    };
    let good = some_or!(
        open_good(&table, "goodList", good_id, at),
        return Ok(BuyOutcome::rejected())
    );
    let voucher_shop = matches!(kind, High | Classic);
    if voucher_shop {
        if let Some(id) = good.field_str("progressGoodId").filter(|id| !id.is_empty()) {
            RuleError::reject_if(count != 1, "阶梯商品一次只能购买一档")?;
            return buy_progress_tier(state, package, now, &table, kind, id);
        }
    }
    let mut delivery = some_or!(Delivery::from_good(good), return Ok(BuyOutcome::rejected()));
    if voucher_shop
        && delivery.ty == "CHAR_SKIN"
        && !crate::shop::voucher_skin_can_acquire(package, state, delivery.id)
    {
        return Ok(BuyOutcome::rejected());
    }
    if kind == Low {
        let group_id = good
            .field_str("groupId")
            .or_internal("资质凭证商品缺少分组")?;
        let total = state.get_i64_or_zero(&["shop", "LS", "lggCostTotal"]);
        let unlocked = crate::shop::availability::eligible_group(state, &table, at, total);
        let ids = table["groups"].as_array().or_internal("资质凭证缺少阶段")?;
        let rank = |g: Option<&str>| ids.iter().position(|row| row.as_str() == g);
        if rank(Some(group_id)).is_none() || rank(Some(group_id)) > rank(unlocked) {
            return Ok(BuyOutcome::rejected());
        }
    }
    let price = || good.field_i64("price").or_internal("商品缺少价格");
    let (currency, price) = match kind {
        High | Classic => (voucher_currency(kind), price()?),
        Low => (Currency::item("4005", Some("LGG_SHD")), price()?),
        Extra => (Currency::item("4006", Some("MATERIAL")), price()?),
        Epgs => (Currency::item("EPGS_COIN", Some("EPGS_COIN")), price()?),
        Rep => (Currency::item("REP_COIN", Some("REP_COIN")), price()?),
        Social => (Currency::SocialPoint, price()?),
        Lmtgs => {
            let price = &good["price"];
            let id = price.field_str("id").or_internal("限定商店缺少货币 ID")?;
            let ty = price.field_str("type").or_internal("限定商店缺少货币类型")?;
            (
                Currency::item(id, Some(ty)),
                price.field_i64("count").or_internal("限定商店缺少价格")?,
            )
        }
        _ => {
            return Err(RuleError::bad_request(format!(
                "商店种类不支持购买：{kind:?}"
            )))
        }
    };
    let selected;
    if voucher_shop && matches!(delivery.ty, "CLASSIC_FES_PICK_TIER_5" | "CLASSIC_FES_PICK_TIER_6") {
        let (Some(package), Some(gacha)) = (package, gacha) else {
            return Ok(BuyOutcome::rejected());
        };
        let Some(id) = chosen_festival_shop_char(state, package, gacha, now, delivery.id, delivery.ty) else {
            return Ok(BuyOutcome::rejected());
        };
        if delivery.quantity != 1 || count != 1 {
            return Ok(BuyOutcome::rejected());
        }
        selected = id;
        delivery.id = &selected;
        delivery.ty = "CHAR";
    }
    let store = match kind {
        Low => {
            delivery.voucher = voucher;
            Store::Low(&table)
        }
        Social => Store::Social,
        _ => Store::Standard(kind),
    };
    StoreOrder {
        store,
        good_id,
        count,
        price,
        currency,
        avail: good.field_i64("availCount").or_internal("商品缺少限购数量")?,
        delivery,
    }.settle(state, package, now)
}

fn voucher_currency(kind: ShopListKind) -> Currency {
    match kind {
        ShopListKind::High => Currency::item("4004", Some("HGG_SHD")),
        _ => Currency::item("classic_normal_ticket", Some("CLASSIC_SHD")),
    }
}

/// 对齐客户端：同包占位物关联指定中坚甄选池，兑换对应已锁定档位的第一位。
fn chosen_festival_shop_char(
    state: &mut PlayerState,
    package: &Package,
    gacha: &crate::gacha::GachaTables,
    now: i64,
    item_id: &str,
    item_type: &str,
) -> Option<String> {
    let (rank, field) = match item_type {
        "CLASSIC_FES_PICK_TIER_5" => (4, "RarityRank5ItemId"),
        "CLASSIC_FES_PICK_TIER_6" => (5, "RarityRank6ItemId"),
        _ => return None,
    };
    const RELATE: &str = "FesGachaPoolRelateItem";
    let mut matches = package.records(GACHA_TABLE, RELATE)
        .filter(|(_, row)| row.str(field) == Some(item_id));
    let (pool_id, _) = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    let pool = gacha.pool(pool_id).filter(|pool| {
        pool.rule_type == "FESCLASSIC" && (pool.open_time..=pool.end_time).contains(&now)
    })?;
    let locked = crate::gacha::selected_up(gacha, state, pool)?;
    let char_id = locked
        .get(rank.to_string())?
        .as_array()?
        .first()?
        .as_str()?;
    (dtnext_rules_core::character::char_rarity(package, char_id) == Some(rank)).then(|| char_id.to_owned())
}

/// A direct, single reward: retain the native receipt from the same actual grant.
pub(crate) fn grant_single_shop_reward(
    state: &mut PlayerState,
    package: Option<&Package>,
    voucher: Option<&crate::VoucherTable>,
    now: i64,
    reward: RewardBundle,
    classic: bool,
) -> RuleResult<BuyOutcome> {
    if reward.item_type != "CHAR" {
        return Ok(BuyOutcome::accepted(
            self::shop_items::grant_rewards_with_voucher(state, package, voucher, now, &[reward])?,
        ));
    }
    let package = package.or_internal("missing shop character content")?;
    if !(1..=crate::grant::MAX_CHAR_GRANTS_PER_BUNDLE).contains(&reward.count)
        || package
            .record(CHAR_TABLE, CHAR_CONTAINER, &reward.id)
            .is_none()
    {
        return Err(RuleError::internal("invalid shop character reward"));
    }
    let expected = reward.count as usize;
    let granted = crate::grant::grant_rewards_with_char_granter(
        state,
        package,
        now,
        &[reward],
        |s, p, n, id| crate::char_grant::grant_char_by_pool(s, p, n, id, classic),
    )?;
    RuleError::internal_if(
        granted.reward_items.len() != expected,
        "incomplete shop character reward",
    )?;
    let mut outcome = BuyOutcome::accepted(granted.items);
    outcome.reward_items = granted.reward_items;
    Ok(outcome)
}

struct Delivery<'a> {
    id: &'a str,
    ty: &'a str,
    quantity: i64,
    voucher: Option<&'a crate::VoucherTable>,
}

impl<'a> Delivery<'a> {
    fn from_good(good: &'a Value) -> Option<Self> {
        let item = good.get("item")?;
        Some(Self {
            id: item.field_str("id")?,
            ty: item.field_str("type")?,
            quantity: item.field_i64("count").filter(|count| *count > 0)?,
            voucher: None,
        })
    }
}

enum Store<'a> {
    Standard(ShopListKind),
    Low(&'a Value),
    Social,
}

impl Store<'_> {
    fn key(&self) -> &'static str {
        match self {
            Self::Standard(kind) => store_key(*kind),
            Self::Low(_) => "LS",
            Self::Social => "SOCIAL",
        }
    }
}

struct StoreOrder<'a> {
    store: Store<'a>,
    good_id: &'a str,
    count: i64,
    price: i64,
    avail: i64,
    currency: Currency,
    delivery: Delivery<'a>,
}

impl StoreOrder<'_> {
    fn settle(
        self,
        state: &mut PlayerState,
        package: Option<&Package>,
        now: i64,
    ) -> RuleResult<BuyOutcome> {
        let Self {
            store,
            good_id,
            count,
            price,
            avail,
            currency,
            delivery,
        } = self;
        let key = store.key();
        let mut history = PurchaseHistory::load(state, key);
        if history.exceeds(good_id, count, avail) {
            return Ok(BuyOutcome::rejected());
        }
        let total = checked_product(price, count)?;
        let qty = checked_product(delivery.quantity, count)?;
        RuleError::internal_if(
            qty <= 0 || qty > i64::from(i32::MAX),
            "商品奖励数量无效或超出 Int32",
        )?;
        atomic_purchase(state, |candidate| {
            if !charge(candidate, package, now, &currency, total)? {
                return Ok(BuyOutcome::rejected());
            }
            history.add(good_id, count)?;
            history.save(candidate, key)?;
            let outcome = grant_single_shop_reward(
                candidate,
                package,
                delivery.voucher,
                now,
                RewardBundle::new(delivery.id, qty, delivery.ty),
                key == "CLASSIC",
            )?;
            record_voucher_mission(candidate, package, now, key, total)?;
            match store {
                Store::Low(table) => record_low_spending(candidate, table, now, total)?,
                Store::Social => {
                    apply_social_extras(candidate, &delivery, count, total)?;
                    if let Some(pkg) = package {
                        dtnext_rules_core::mission::on_shop_purchase(candidate, pkg, now, key, total)?;
                    }
                }
                Store::Standard(_) => {}
            }
            Ok(outcome)
        })
    }
}

// 普通商品、阶梯和自选合同均在实际扣费且发货成功后计一次，不按购买份数计。
fn record_voucher_mission(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    store: &str,
    cost: i64,
) -> RuleResult {
    if let Some(pkg) = package.filter(|_| cost > 0) {
        if matches!(store, "LS" | "HS" | "ES") {
            dtnext_rules_core::mission::on_shop_purchase(state, pkg, now, store, 0)?;
        }
        crate::mission::on_newcomer_voucher_exchange(state, pkg, now, store)?;
    }
    Ok(())
}

fn record_low_spending(state: &mut PlayerState, table: &Value, now: i64, cost: i64) -> RuleResult {
    let path = ["shop", "LS", "lggCostTotal"];
    let total = state.get_i64_or_zero(&path)
        .checked_add(cost)
        .filter(|value| *value <= i64::from(i32::MAX))
        .or_internal("资质凭证累计消费超出 Int32")?;
    state.set_i64(&path, total)?;
    let at = crate::shop::shelf_time(state, now);
    if let Some(id) = crate::shop::availability::eligible_group(state, table, at, total) {
        state.set_value(&["shop", "LS", "curGroupId"], json!(id))?;
    }
    Ok(())
}

fn apply_social_extras(
    state: &mut PlayerState,
    delivery: &Delivery<'_>,
    count: i64,
    price: i64,
) -> RuleResult {
    let path = ["shop", "SOCIAL", "costSocialPoint"];
    let cost = state.get(&path).as_ref().and_then(value_i64).unwrap_or(0);
    state.set_i64(&path, cost.saturating_add(price))?;
    if delivery.ty == "CHAR" {
        let path = ["shop", "SOCIAL", "charPurchase"];
        let owned = state.get(&["shop", "SOCIAL", "charPurchase", delivery.id])
            .as_ref().and_then(value_i64).unwrap_or(0);
        set_store_entry(state, &path, delivery.id, json!(owned.saturating_add(count)))?;
    }
    Ok(())
}

fn buy_progress_tier(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    table: &Value,
    kind: ShopListKind,
    progress_good_id: &str,
) -> RuleResult<BuyOutcome> {
    let store = store_key(kind);
    let tiers = some_or!(
        table["progressGoodList"].field_array(progress_good_id),
        return Ok(BuyOutcome::rejected())
    );
    let entry = state.get(&["shop", store, "progressInfo", progress_good_id]).unwrap_or_default();
    let mut order = entry.get("order").and_then(value_i64).unwrap_or(1).max(1);
    let bought_times = entry.get("count").and_then(value_i64).unwrap_or(0);
    let shared_order =
        crate::crisis::shop::shared_contract_order(state, package, progress_good_id, tiers);
    if let Some(shared) = shared_order {
        order = order.max(shared);
    }
    let tier = some_or!(
        tiers.get((order - 1) as usize),
        return Ok(BuyOutcome::rejected())
    );
    let delivery = some_or!(Delivery::from_good(tier), return Ok(BuyOutcome::rejected()));
    // count 记录完成整条阶梯的次数；最后一档买完不能再买。
    if bought_times > 0 {
        return Ok(BuyOutcome::rejected());
    }
    let price = tier.field_i64("price").or_internal("阶梯商品缺少价格")?;
    let currency = voucher_currency(kind);
    atomic_purchase(state, |candidate| {
        if !charge(candidate, package, now, &currency, price)? {
            return Ok(BuyOutcome::rejected());
        }
        let next = crate::shop::history::Progress::from_order(order + 1, tiers.len()).value();
        set_store_entry(candidate, &["shop", store, "progressInfo"], progress_good_id, next)?;
        let outcome = grant_single_shop_reward(
            candidate,
            package,
            None,
            now,
            RewardBundle::new(delivery.id, delivery.quantity, delivery.ty),
            false,
        )?;
        if shared_order.is_some() {
            crate::crisis::shop::refresh_contracts(candidate, package)?;
        }
        record_voucher_mission(candidate, package, now, store, price)?;
        Ok(outcome)
    })
}

/// 源石充值只在分片已确认支付或允许开发直购时发货。
pub fn strip_revision_suffix(good_id: &str) -> &str {
    let pos = some_or!(good_id.rfind("_r"), return good_id);
    let tail = &good_id[pos + 2..];
    if !tail.is_empty() && tail.chars().all(|ch| ch.is_ascii_digit()) {
        return &good_id[..pos];
    }
    good_id
}

pub(in crate::economy) fn atomic_purchase(
    state: &mut PlayerState,
    apply: impl FnOnce(&mut PlayerState) -> RuleResult<BuyOutcome>,
) -> RuleResult<BuyOutcome> {
    let mut next = state.fork();
    let outcome = apply(&mut next)?;
    if outcome.accepted {
        *state = next;
    }
    Ok(outcome)
}

fn checked_product(price: i64, count: i64) -> RuleResult<i64> {
    RuleError::internal_if(price < 0 || count <= 0, "商品价格或数量无效")?;
    price.checked_mul(count).or_bad_request("购买总额溢出")
}
