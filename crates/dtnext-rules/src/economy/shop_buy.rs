use super::shop_items::{charge_consumable, grant_rewards};
use crate::calendar::civil_from_days;
use crate::shop::{
    bought_count, good_window_open, skin_exists, store_key, value_i64, ShopListKind, ShopTables,
};
use dtnext_rules_core::character::{
    CHARACTER_TABLE as CHAR_TABLE, CHARS_CONTAINER as CHAR_CONTAINER,
};
use dtnext_rules_core::item::{is_consumable_type, Resource};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::reward::{merge_item, ITEM_TYPE_ENUM};
use dtnext_rules_core::tables::{
    GACHA_CLASS, GACHA_TABLE, ITEMS_CONTAINER as ITEM_CONTAINER, ITEM_TABLE,
};

mod collectibles;
mod packs;
pub(crate) use collectibles::blindbox_open;
pub(super) use collectibles::owns_skin;
use collectibles::{buy_furni_good, buy_furni_group, buy_gacha_skin_good, buy_skin_good};
pub use collectibles::{
    decompose_potential_item, redeem_review_skin, review_skin_voucher_detail, use_voucher_skin,
    REVIEW_SKIN_VOUCHER,
};
pub use packs::gp_good_can_buy_without_payment;
pub(super) use packs::{
    accepts_ticket, buy_cash_good, buy_gp_good, diamond_level_gp_price, gp_purchase_limit_reached,
    gp_ticket_price, is_free_gp, PackPayment,
};
pub(crate) use packs::{gp_pack_rewards, shop_items};

mod purchase {
    use super::{
        buy_cash_good, buy_furni_good, buy_furni_group, buy_gacha_skin_good, buy_gp_good,
        buy_skin_good, buy_store_good, prepare_store_purchase, BuyOutcome, PackPayment,
    };
    use crate::{GachaTables, PlayerEdit, ShopListKind, ShopTables};
    use dtnext_rules_core::prelude::*;

    #[derive(Debug, Clone)]
    pub enum ShopPurchase {
        Store {
            kind: ShopListKind,
            good_id: String,
            count: i64,
        },
        FurniGood {
            good_id: String,
            buy_count: i64,
            cost_type: Option<String>,
        },
        FurniGroup {
            group_id: Option<String>,
            goods: Value,
            cost_type: Option<String>,
        },
        Skin {
            good_id: String,
        },
        GachaSkin {
            good_id: String,
        },
        Cash {
            good_id: String,
        },
        Gp {
            good_id: String,
        },
        GpWithTicket {
            good_id: String,
            ticket_id: String,
        },
    }

    impl ShopPurchase {
        pub fn check_goods<E>(
            &self,
            mut check: impl FnMut(&str) -> Result<(), E>,
        ) -> Result<(), E> {
            match self {
                Self::FurniGroup { goods, .. } => {
                    for row in goods.array_items() {
                        if let Some(id) = row["id"].as_str() {
                            check(id)?;
                        }
                    }
                    Ok(())
                }
                Self::Store { good_id, .. }
                | Self::FurniGood { good_id, .. }
                | Self::Skin { good_id }
                | Self::GachaSkin { good_id }
                | Self::Cash { good_id }
                | Self::Gp { good_id }
                | Self::GpWithTicket { good_id, .. } => check(good_id),
            }
        }
    }

    pub struct ShopInputs<'a> {
        pub package: Option<&'a Package>,
        pub shop: &'a ShopTables,
        pub gacha: Option<&'a GachaTables>,
        pub voucher: Option<&'a crate::VoucherTable>,
        pub free_cash: bool,
        pub gacha_skin_seed: Option<u64>,
    }

    pub fn purchase_shop_good(
        player: PlayerEdit<'_>,
        inputs: ShopInputs<'_>,
        now: i64,
        purchase: &ShopPurchase,
    ) -> RuleResult<BuyOutcome> {
        let state = player.state;
        // Day/contract settlement is a wallet transition, not payment for this order.
        if let ShopPurchase::Store { kind, count, .. } = purchase {
            prepare_store_purchase(state, &inputs, now, *kind, *count)?;
        }
        let before = (!matches!(
            purchase,
            ShopPurchase::Cash { .. } | ShopPurchase::Gp { .. } | ShopPurchase::GpWithTicket { .. }
        ))
        .then(|| state.fork());
        let ShopInputs {
            package,
            shop,
            free_cash,
            gacha_skin_seed,
            ..
        } = inputs;
        let outcome = match purchase {
            ShopPurchase::Store {
                kind,
                good_id,
                count,
            } => buy_store_good(state, &inputs, now, *kind, good_id, *count),
            ShopPurchase::FurniGood {
                good_id,
                buy_count,
                cost_type,
            } => buy_furni_good(
                state,
                package,
                now,
                shop,
                good_id,
                *buy_count,
                cost_type.as_deref(),
            ),
            ShopPurchase::FurniGroup {
                group_id,
                goods,
                cost_type,
            } => buy_furni_group(
                state,
                package,
                now,
                shop,
                group_id.as_deref(),
                goods,
                cost_type.as_deref(),
            ),
            ShopPurchase::Skin { good_id } => buy_skin_good(state, package, now, shop, good_id),
            ShopPurchase::GachaSkin { good_id } => {
                let seed = gacha_skin_seed.or_internal("缺少盲盒抽取种子")?;
                buy_gacha_skin_good(state, package, shop, now, good_id, seed)
            }
            ShopPurchase::Cash { good_id } => {
                buy_cash_good(state, package, now, shop, good_id, free_cash)
            }
            ShopPurchase::Gp { good_id } => buy_gp_good(
                state,
                package,
                now,
                shop,
                good_id,
                PackPayment::Direct {
                    paid_or_developer: free_cash,
                },
            ),
            ShopPurchase::GpWithTicket { good_id, ticket_id } => buy_gp_good(
                state,
                package,
                now,
                shop,
                good_id,
                PackPayment::Ticket(ticket_id),
            ),
        }?;
        let outcome = outcome.require_accepted()?;
        if let Some(before) = before {
            super::transaction::record_exchange(before, state, now, purchase, &outcome)?;
        }
        Ok(outcome)
    }
}

mod transaction {
    // 只比较玩家物品总量，避免暴露订单标识或把限时物品实例变化算成收支。
    use super::{BuyOutcome, ShopPurchase};
    use crate::journey_receipts::{record, Receipt};
    use dtnext_rules_core::prelude::*;
    use dtnext_state::WalletCurrency;

    fn label(currency: WalletCurrency) -> &'static str {
        use WalletCurrency::*;
        match currency {
            Gold => "龙门币",
            AndroidDiamond => "安卓源石",
            IosDiamond => "iOS 源石",
            DiamondShard => "合成玉",
            HggShard => "高级凭证",
            LggShard => "资质凭证",
            ClassicShard => "通用凭证",
            SocialPoint => "信用",
            PracticeTicket => "演习券",
            RecruitLicense => "招聘许可",
            InstantFinishTicket => "加急许可",
            GachaTicket => "寻访券",
            TenGachaTicket => "十连券",
            ClassicGachaTicket => "中坚寻访券",
            ClassicTenGachaTicket => "中坚十连券",
            Ap => "理智",
        }
    }

    fn total(state: &mut PlayerState, id: &str) -> Option<i64> {
        state
            .object_keys(&["consumable", id])
            .unwrap_or_default()
            .into_iter()
            .try_fold(0_i64, |sum, inst| {
                let count = state.get_i64(&["consumable", id, &inst, "count"])?;
                sum.checked_add(count.max(0))
            })
    }

    // 只记录扣款，收入沿用发货结果。第九项用于标记前八项展示不全。
    pub fn net_debits(
        mut before: PlayerState,
        after: &mut PlayerState,
        pool: Option<&str>,
    ) -> Vec<(String, i64, i64)> {
        let mut amounts = Vec::new();
        for currency in WalletCurrency::ALL {
            let a = before.wallet_balance(currency);
            let b = after.wallet_balance(currency);
            if b < a {
                amounts.push((label(currency).to_owned(), a, b));
            }
        }
        if let Some(pool) = pool {
            let path = ["gacha", "limit", pool, "leastFree"];
            let a = before.get_i64(&path).unwrap_or_default();
            let b = after.get_i64(&path).unwrap_or_default();
            if b < a {
                amounts.push(("本池免费次数".to_owned(), a, b));
            }
        }
        for key in ["consumable", "inventory"] {
            if before.shares_partition(after, key) {
                continue;
            }
            let mut ids = before.object_keys(&[key]).unwrap_or_default();
            ids.sort_unstable();
            for id in ids {
                if amounts.len() > 8 {
                    return amounts;
                }
                if id.len() > 96
                    || !id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
                {
                    continue;
                }
                let (a, b) = if key == "inventory" {
                    (before.inventory_count(&id), after.inventory_count(&id))
                } else {
                    let (Some(a), Some(b)) = (total(&mut before, &id), total(after, &id)) else {
                        continue;
                    };
                    (a, b)
                };
                if b < a {
                    amounts.push((id, a, b));
                }
            }
        }
        amounts
    }

    pub(super) fn record_exchange(
        before: PlayerState,
        state: &mut PlayerState,
        now: i64,
        request: &ShopPurchase,
        result: &BuyOutcome,
    ) -> RuleResult {
        let (subject, action) = match request {
            ShopPurchase::Store { good_id, count, .. } => {
                (good_id.clone(), format!("商店兑换 {count} 份"))
            }
            ShopPurchase::FurniGood {
                good_id, buy_count, ..
            } => (good_id.clone(), format!("购买家具 {buy_count} 份")),
            ShopPurchase::FurniGroup { goods, .. } => (
                "家具组合".to_owned(),
                format!("组合兑换 · {} 项", goods.as_array().map_or(0, Vec::len)),
            ),
            ShopPurchase::Skin { good_id } => (good_id.clone(), "兑换时装".to_owned()),
            ShopPurchase::GachaSkin { good_id } => (good_id.clone(), "时装抽取".to_owned()),
            ShopPurchase::Cash { .. }
            | ShopPurchase::Gp { .. }
            | ShopPurchase::GpWithTicket { .. } => return Ok(()),
        };
        let mut gifts = result
            .items
            .iter()
            .map(|r| (r.id.clone(), r.count))
            .collect::<Vec<_>>();
        if let Some(id) = &result.skin_id {
            if !gifts.iter().any(|(key, _)| key == id) {
                gifts.push((id.clone(), 1));
            }
        }
        let amounts = net_debits(before, state, None);
        record(
            state,
            Receipt {
                at: now,
                kind: "store".into(),
                subject,
                action,
                amounts,
                gifts,
                ..Default::default()
            },
        )
    }
}

pub use purchase::{purchase_shop_good, ShopInputs, ShopPurchase};
pub use transaction::net_debits;

/// 购买结果：`accepted = false` 表示业务拒绝且未提交状态；调用方必须返回明确错误。
#[derive(Debug, Clone, Default)]
pub struct BuyOutcome {
    pub accepted: bool,
    pub items: Vec<GrantedItem>,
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

    fn accepted(items: Vec<GrantedItem>) -> Self {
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

const ITEM_TYPE_FIELD: &str = "ItemType";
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
    let package = package?;
    let record = package.record(ITEM_TABLE, ITEM_CONTAINER, item_id)?;
    let ty = record.i64(ITEM_TYPE_FIELD).unwrap_or(-1);
    package.enum_name(ITEM_TYPE_ENUM, ty).map(str::to_string)
}

fn charge(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    currency: &Currency,
    amount: i64,
) -> RuleResult<bool> {
    if amount <= 0 {
        return Ok(true);
    }
    let resource = match currency {
        Currency::SocialPoint => Resource::Wallet(dtnext_state::WalletCurrency::SocialPoint),
        Currency::Item { id, ty } => {
            let resolved = item_type_of(package, id).or_else(|| ty.clone());
            let ty = resolved.as_deref().unwrap_or("");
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

fn field_i64(value: &Value, key: &str) -> Option<i64> {
    value.get(key).and_then(value_i64)
}

fn open_good<'a>(table: &'a Value, list: &str, id: &str, now: i64) -> Option<&'a Value> {
    table
        .field_array(list)?
        .iter()
        .find(|good| good.field_str("goodId") == Some(id) && good_window_open(good, now))
}

fn good_item(good: &Value) -> Option<(&str, &str, i64)> {
    let item = good.get("item")?;
    let count = field_i64(item, "count").unwrap_or(1).max(0);
    Some((item.field_str("id")?, item.field_str("type")?, count))
}

fn positive_count(count: i64) -> RuleResult<i64> {
    if count <= 0 || count > i64::from(i32::MAX) {
        return Err(RuleError::bad_request(format!("非法购买数量：{count}")));
    }
    Ok(count)
}

/// 限购校验：负数表示不限，0 表示无库存；已购与本次之和必须不超过限额。
fn exceeds_avail(
    state: &mut PlayerState,
    store: &str,
    good_id: &str,
    count: i64,
    avail: i64,
) -> bool {
    if avail < 0 {
        return false;
    }
    bought_count(state, store, good_id)
        .checked_add(count)
        .is_none_or(|total| total > avail)
}

fn record_purchase(state: &mut PlayerState, store: &str, good_id: &str, count: i64) -> RuleResult {
    add_purchase(state, &["shop", store, "info"], good_id, count)
}

fn add_purchase(state: &mut PlayerState, path: &[&str], id: &str, count: i64) -> RuleResult {
    // 读取整店，但只写 info 叶子，避免 Raw 遮住 progressInfo 等子路径。
    let mut node = state.get(&path[..path.len() - 1]).unwrap_or_default();
    let mut rows = match node.get_mut("info").map(Value::take) {
        Some(Value::Array(rows)) => rows,
        _ => Vec::new(),
    };
    if let Some(row) = rows.iter_mut().find(|row| row.field_str("id") == Some(id)) {
        row["count"] = json!(field_i64(row, "count").unwrap_or(0) + count);
    } else {
        rows.push(json!({ "id": id, "count": count }));
    }
    state.set_value(path, Value::Array(rows))?;
    Ok(())
}

const RESET_OFFSET_SECS: i64 = 4 * 3600;

fn month_index(now: i64) -> i64 {
    let days = crate::reset::game_day_key(now);
    let (year, month, _) = civil_from_days(days);
    year * 100 + month
}

/// PRTS 采购凭证区仅月度模组数据块每月恢复 4 次兑换，Perm 和 Temp 不定期轮换。
fn reset_es_month_purchases(state: &mut PlayerState) -> RuleResult<bool> {
    let info = some_or!(
        state.get(&["shop", "ES", "info"]).filter(Value::is_array),
        return Ok(false)
    );
    let list = info.as_array().expect("info was filtered to array");
    let kept: Vec<Value> = list
        .iter()
        .filter(|entry| {
            !entry
                .field_str("id")
                .is_some_and(|id| id.starts_with("ES_xShdShopMonth"))
        })
        .cloned()
        .collect();
    if kept.len() == list.len() {
        return Ok(false);
    }
    state.set_value(&["shop", "ES", "info"], Value::Array(kept))?;
    Ok(true)
}

// HS 与 CLASSIC 的阶梯编号不同步，月度商品须按显式整月窗口识别。
fn covers_shop_month(good: &Value, month: i64) -> bool {
    let (Some(start), Some(end)) = (
        field_i64(good, "goodStartTime"),
        field_i64(good, "goodEndTime"),
    ) else {
        return false;
    };
    start > 0
        && end >= start
        && end < i64::MAX - RESET_OFFSET_SECS
        && month_index(start) == month
        && month_index(start - 1) != month
        && month_index(end) == month
        && month_index(end + 1) != month
}

fn reset_voucher_month(
    state: &mut PlayerState,
    tables: &ShopTables,
    kind: ShopListKind,
    month: i64,
) -> RuleResult {
    let store = store_key(kind);
    let table = tables.table(kind);
    let goods = some_or!(table.field_array("goodList"), return Ok(()));
    let mut materials = Vec::new();
    for good in goods.iter().filter(|row| covers_shop_month(row, month)) {
        if let Some(key) = good
            .field_str("progressGoodId")
            .filter(|key| !key.is_empty())
        {
            let path = ["shop", store, "progressInfo", key];
            let Some(Value::Object(mut entry)) = state.get(&path) else {
                continue;
            };
            let count = entry.get("count").and_then(value_i64).unwrap_or(0);
            let order = entry.get("order").and_then(value_i64).unwrap_or(1);
            if count != 0 || order != 1 {
                entry.insert("count".to_string(), json!(0));
                entry.insert("order".to_string(), json!(1));
                state.set_value(&path, Value::Object(entry))?;
            }
        } else if kind == ShopListKind::High && good["item"]["type"] == "MATERIAL" {
            if let Some(id) = good.field_str("goodId") {
                materials.push(id);
            }
        }
    }
    if !materials.is_empty() {
        let path = ["shop", store, "info"];
        if let Some(Value::Array(mut info)) = state.get(&path) {
            let mut changed = false;
            for row in &mut info {
                if row
                    .field_str("id")
                    .is_some_and(|id| materials.contains(&id))
                    && field_i64(row, "count").is_some_and(|count| count > 0)
                {
                    row["count"] = json!(0);
                    changed = true;
                }
            }
            if changed {
                state.set_value(&path, Value::Array(info))?;
            }
        }
    }
    Ok(())
}

pub fn refresh_monthly_shop(
    state: &mut PlayerState,
    tables: &ShopTables,
    now: i64,
) -> RuleResult<bool> {
    let month = month_index(now);
    let stored = crate::ext::ext_get_i64(state, &["shop", "lsResetMonth"]);
    if stored == Some(month) {
        return Ok(false);
    }
    if let Some(stored) = stored {
        if stored > month {
            return Ok(false);
        }
    } else {
        // 导入时只记基线，不能用 LS 阶梯编号反推月份。
        crate::ext::ext_set_i64(state, &["shop", "lsResetMonth"], month)?;
        // 隐藏基线同样是持久化变更；调用方必须提交收据，跨月才能正确识别重置。
        return Ok(true);
    }
    // 已结束的 LS 仍需购买记录展示售罄，等 refresh_ls_shop 切换期次再清空。
    if !tables.low_shop_unavailable(now) && state.get(&["shop", "LS", "info"]).is_some() {
        state.set_value(&["shop", "LS", "info"], json!([]))?;
    }
    reset_voucher_month(state, tables, ShopListKind::High, month)?;
    reset_voucher_month(state, tables, ShopListKind::Classic, month)?;
    reset_es_month_purchases(state)?;
    crate::ext::ext_set_i64(state, &["shop", "lsResetMonth"], month)?;
    Ok(true)
}

fn prepare_store_purchase(
    state: &mut PlayerState,
    inputs: &ShopInputs<'_>,
    now: i64,
    kind: ShopListKind,
    count: i64,
) -> RuleResult {
    use ShopListKind::*;
    let ShopInputs {
        package,
        shop: tables,
        ..
    } = *inputs;
    positive_count(count)?;
    if matches!(kind, Low | High | Classic | Extra) {
        refresh_monthly_shop(state, tables, now)?;
    }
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
    let table = match kind {
        Social => Cow::Owned(
            tables
                .social_list(package, state, now)
                .map_err(RuleError::internal)?,
        ),
        Lmtgs => Cow::Owned(crate::limited_shop::list_body(tables, gacha, now)),
        Low if tables.low_shop_unavailable(now) => return Ok(BuyOutcome::rejected()),
        Low => tables.low_at(now),
        Rep => Cow::Owned(tables.rep_list_at(now)),
        High | Classic | Extra => tables.exchange_at(kind, package, gacha, now),
        _ => Cow::Borrowed(tables.table(kind)),
    };
    let good = some_or!(
        open_good(&table, "goodList", good_id, now),
        return Ok(BuyOutcome::rejected())
    );
    let voucher_shop = matches!(kind, High | Classic);
    if voucher_shop {
        if let Some(id) = good.field_str("progressGoodId").filter(|id| !id.is_empty()) {
            RuleError::reject_if(count != 1, "阶梯商品一次只能购买一档")?;
            return buy_progress_tier(state, package, now, &table, kind, id);
        }
    }
    let (item_id, item_ty, quantity) = some_or!(good_item(good), return Ok(BuyOutcome::rejected()));
    if voucher_shop
        && item_ty == "CHAR_SKIN"
        && !crate::shop::voucher_skin_can_acquire(package, state, item_id)
    {
        return Ok(BuyOutcome::rejected());
    }
    if kind == Low {
        let group_id = good
            .field_str("groupId")
            .or_internal("资质凭证商品缺少分组")?;
        let total = state.get_i64_or_zero(&["shop", "LS", "lggCostTotal"]);
        let unlocked = crate::shop::availability::eligible_group(state, &table, now, total);
        let ids = table["groups"].as_array().or_internal("资质凭证缺少阶段")?;
        let rank = |g: Option<&str>| ids.iter().position(|row| row.as_str() == g);
        if rank(Some(group_id)).is_none() || rank(Some(group_id)) > rank(unlocked) {
            return Ok(BuyOutcome::rejected());
        }
    }
    let price = field_i64(good, "price");
    let (currency, price) = match kind {
        High | Classic => (voucher_currency(kind), price.or_internal("商品缺少价格")?),
        Low => (Currency::item("4005", Some("LGG_SHD")), price.unwrap_or(0)),
        Extra => (Currency::item("4006", Some("MATERIAL")), price.unwrap_or(0)),
        Epgs => (Currency::item("EPGS_COIN", None), price.unwrap_or(0)),
        Rep => (Currency::item("REP_COIN", None), price.unwrap_or(0)),
        Social => (Currency::SocialPoint, price.unwrap_or(0)),
        Lmtgs => {
            let price = &good["price"];
            let Some(id) = price.field_str("id") else {
                return Ok(BuyOutcome::rejected());
            };
            (
                Currency::item(id, price.field_str("type")),
                field_i64(price, "count").unwrap_or(0),
            )
        }
        _ => {
            return Err(RuleError::bad_request(format!(
                "商店种类不支持购买：{kind:?}"
            )))
        }
    };
    let selected;
    let (item_id, item_ty) = if voucher_shop
        && matches!(
            item_ty,
            "CLASSIC_FES_PICK_TIER_5" | "CLASSIC_FES_PICK_TIER_6"
        ) {
        let (Some(package), Some(gacha)) = (package, gacha) else {
            return Ok(BuyOutcome::rejected());
        };
        let Some(id) = chosen_festival_shop_char(state, package, gacha, now, item_id, item_ty)
        else {
            return Ok(BuyOutcome::rejected());
        };
        if quantity != 1 || count != 1 {
            return Ok(BuyOutcome::rejected());
        }
        selected = id;
        (selected.as_str(), "CHAR")
    } else {
        (item_id, item_ty)
    };
    let delivery = Delivery {
        id: item_id,
        ty: item_ty,
        quantity,
        voucher: voucher.filter(|_| kind == Low),
    };
    let store = store_key(kind);
    let order = StoreOrder {
        store,
        good_id,
        count,
        price,
        currency,
        avail: field_i64(good, "availCount").unwrap_or(-1),
        delivery,
    };
    let outcome = order.settle(state, package, now)?;
    if !outcome.accepted {
        return Ok(outcome);
    }
    if kind == Low {
        let previous = state.get_i64_or_zero(&["shop", "LS", "lggCostTotal"]);
        let total = previous
            .checked_add(checked_product(price, count)?)
            .filter(|value| *value <= i64::from(i32::MAX))
            .or_internal("资质凭证累计消费超出 Int32")?;
        state.set_i64(&["shop", "LS", "lggCostTotal"], total)?;
        if let Some(id) = crate::shop::availability::eligible_group(state, &table, now, total) {
            state.set_value(&["shop", "LS", "curGroupId"], json!(id))?;
        }
    }
    if kind == Social {
        let cost = price.saturating_mul(count);
        apply_social_extras(state, good, item_id, item_ty, count, cost, now)?;
        if let Some(pkg) = package {
            dtnext_rules_core::mission::on_shop_purchase(state, pkg, now, store, cost)?;
        }
    }
    Ok(outcome)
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
    let mut matches = package.keys(GACHA_TABLE, RELATE)?.into_iter().filter(|id| {
        package
            .record(GACHA_TABLE, RELATE, id)
            .and_then(|row| row.str(field))
            == Some(item_id)
    });
    let pool_id = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    let pool = gacha.pool(&pool_id).filter(|pool| {
        pool.rule_type == "FESCLASSIC" && (pool.open_time..=pool.end_time).contains(&now)
    })?;
    let locked = crate::gacha::selected_up(gacha, state, pool)?;
    let char_id = locked
        .get(rank.to_string())?
        .as_array()?
        .first()?
        .as_str()?;
    (crate::gacha::char_rarity(package, char_id) == Some(rank)).then(|| char_id.to_owned())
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
            super::shop_items::grant_rewards_with_voucher(state, package, voucher, now, &[reward])?,
        ));
    }
    let package = package.or_internal("missing shop character content")?;
    if !(1..=8).contains(&reward.count)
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
        |s, p, n, id| crate::char_grant::grant_shop(s, p, n, id, classic),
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

struct StoreOrder<'a> {
    store: &'a str,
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
        if exceeds_avail(state, store, good_id, count, avail) {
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
            record_purchase(candidate, store, good_id, count)?;
            let outcome = grant_single_shop_reward(
                candidate,
                package,
                delivery.voucher,
                now,
                RewardBundle::new(delivery.id, qty, delivery.ty),
                store == "CLASSIC",
            )?;
            record_voucher_mission(candidate, package, now, store, total)?;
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

fn apply_social_extras(
    state: &mut PlayerState,
    good: &Value,
    item_id: &str,
    item_ty: &str,
    count: i64,
    price: i64,
    now: i64,
) -> RuleResult {
    let node = state.get(&["shop", "SOCIAL"]).unwrap_or_else(|| json!({}));
    let map = node.as_object().cloned().unwrap_or_default();
    let cost = map.get("costSocialPoint").and_then(value_i64).unwrap_or(0);
    state.set_value(
        &["shop", "SOCIAL", "costSocialPoint"],
        json!(cost.saturating_add(price)),
    )?;
    if item_ty == "CHAR" {
        let mut purchases = map
            .field_object("charPurchase")
            .cloned()
            .unwrap_or_default();
        let cur = purchases.get(item_id).and_then(value_i64).unwrap_or(0);
        purchases.insert(item_id.to_string(), json!(cur.saturating_add(count)));
        state.set_value(
            &["shop", "SOCIAL", "charPurchase"],
            Value::Object(purchases),
        )?;
    }
    // curShopId 恒指向当天信用商店（客户端据此判断是否已跨日）。
    let shop_id = match good
        .field_str("curShopId")
        .filter(|value| !value.is_empty())
    {
        Some(value) => value.to_string(),
        None => crate::credit_shop::social_prefix(now),
    };
    state.set_value(&["shop", "SOCIAL", "curShopId"], json!(shop_id))?;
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
    let mut progress = state
        .get(&["shop", store, "progressInfo"])
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    let entry = &progress[progress_good_id];
    let mut order = entry.get("order").and_then(value_i64).unwrap_or(1).max(1);
    let bought_times = entry.get("count").and_then(value_i64).unwrap_or(0);
    let shared =
        package.and_then(|pkg| crate::crisis::shop::shared_key(pkg, progress_good_id, tiers));
    if let Some(cc) = shared.as_ref() {
        order = order.max(crate::crisis::shop::contract_order(state, cc));
    }
    let tier = some_or!(
        tiers.get((order - 1) as usize),
        return Ok(BuyOutcome::rejected())
    );
    let (item_id, item_ty, item_count) =
        some_or!(good_item(tier), return Ok(BuyOutcome::rejected()));
    // count 记录完成整条阶梯的次数；最后一档买完不能再买。
    if bought_times > 0 {
        return Ok(BuyOutcome::rejected());
    }
    let price = field_i64(tier, "price").or_internal("阶梯商品缺少价格")?;
    let currency = voucher_currency(kind);
    atomic_purchase(state, |candidate| {
        if !charge(candidate, package, now, &currency, price)? {
            return Ok(BuyOutcome::rejected());
        }
        let next = if (order as usize) < tiers.len() {
            json!({ "order": order + 1, "count": bought_times })
        } else {
            json!({ "order": order, "count": bought_times + 1 })
        };
        progress[progress_good_id] = next;
        candidate.set_value(&["shop", store, "progressInfo"], progress)?;
        let outcome = if item_count > 0 {
            grant_single_shop_reward(
                candidate,
                package,
                None,
                now,
                RewardBundle::new(item_id, item_count, item_ty),
                false,
            )?
        } else {
            BuyOutcome::accepted(Vec::new())
        };
        if shared.is_some() {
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

fn purchased_contains(state: &mut PlayerState, store: &str, good_id: &str) -> bool {
    let info = some_or!(
        state.get(&["shop", store, "info"]).filter(Value::is_array),
        return false
    );
    info.array_items()
        .any(|entry| entry.field_str("id") == Some(good_id))
}

/// 家具币与源石均须使用客户端明确选择的计价方式，零价表示该方式不可用。
pub(super) fn atomic_purchase(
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
