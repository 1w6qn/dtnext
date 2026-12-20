// 只有分片能确认付款，客户端提交的商品信息不能证明已支付。

use std::sync::atomic::{AtomicU64, Ordering};

use dtnext_data::Package;
use dtnext_rules_core::character::{GAME_DATA_CLASS, GAME_DATA_TABLE};
use dtnext_rules_core::reward::GrantedItem;
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::calendar::civil_from_days;
use crate::grant::grant_rewards;
use crate::random::splitmix64;
use crate::shop::ShopTables;
use crate::shop_buy::{atomic_purchase, buy_cash_good, buy_gp_good};
use crate::{ConfigBlobs, RuleError};

const FILE_PRODUCTS: &str = "AllProductList.json";
pub const STATUS_CREATED: &str = "created";
pub const STATUS_PAID: &str = "paid";
pub const STATUS_DELIVERED: &str = "delivered";
const PREFIX_CASH: &str = "CS_";
const PREFIX_GP: &str = "GP_";

static ORDER_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Deserialize)]
pub struct PayProduct {
    pub store_id: i64,
    pub product_id: String,
    pub price: i64,
    pub name: String,
    #[serde(rename = "status", deserialize_with = "on_sale")]
    pub on_sale: bool,
    pub platform: i64,
}

fn on_sale<'de, D: serde::Deserializer<'de>>(status: D) -> Result<bool, D::Error> {
    i64::deserialize(status).map(|value| value == 1)
}

#[derive(Debug, Clone, Deserialize)]
pub struct PayTables {
    #[serde(rename = "productList")]
    products: Vec<PayProduct>,
}

impl PayTables {
    pub fn from_source(src: &ConfigBlobs) -> Result<Option<Self>, RuleError> {
        src.get(FILE_PRODUCTS).map(|bytes| {
            dtnext_json::from_slice(bytes).map_err(|err| {
                RuleError::internal(format!("解析支付商品表失败 {FILE_PRODUCTS}: {err}"))
            })
        }).transpose()
    }

    pub fn product_count(&self) -> usize {
        self.products.len()
    }

    pub fn product(&self, store_id: i64) -> Option<&PayProduct> {
        self.products.iter().find(|p| p.store_id == store_id)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PayOrder {
    pub order_id: String,
    pub uid: i64,
    pub store_id: i64,
    pub good_id: String,
    pub amount: i64,
    pub product_name: String,
    pub status: String,
    pub created_at: i64,
    pub delivered_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external: Option<ExternalPayOrder>,
    pub developer: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub receipt: Option<PayReceipt>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalPayOrder {
    pub channel: String,
    pub merchant: String,
    pub request_id: String,
    pub expires_at: i64,
    pub transaction_id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PayReceipt {
    pub items: Vec<GrantedItem>,
    pub check_in_items: Vec<GrantedItem>,
    pub presented: bool,
}

impl PayOrder {
    pub fn delivered(&self) -> bool {
        self.status == STATUS_DELIVERED
    }
}

pub fn unconfirmed_order_ids(
    orders: &[PayOrder],
    uid: i64,
    now: i64,
    developer: bool,
) -> Vec<String> {
    orders
        .iter()
        .filter(|order| {
            order.uid == uid
                && (order.status == STATUS_PAID
                    || (order.delivered() && order.receipt.as_ref().is_some_and(|r| !r.presented))
                    || (developer
                        && order.developer
                        && order.status == STATUS_CREATED
                        && now < order.created_at.saturating_add(900)))
        })
        .map(|order| order.order_id.clone())
        .collect()
}

/// 创建仅供本地测试的订单；同一商品的短时重试复用未完成订单。
pub fn create_order(
    tables: &PayTables,
    uid: i64,
    store_id: i64,
    good_id: &str,
    now: i64,
    orders: &[PayOrder],
) -> Option<(PayOrder, bool)> {
    let product = tables.product(store_id).filter(|product| {
        uid > 0
            && store_id > 0
            && product.on_sale
            && product.price >= 0
            && !good_id.is_empty()
            && product.product_id == good_id
    })?;
    if let Some(order) = orders.iter().find(|order| {
        order.uid == uid
            && order.developer
            && order.store_id == store_id
            && order.good_id == good_id
            && order.status == STATUS_CREATED
            && now < order.created_at.saturating_add(900)
    }) {
        return Some((order.clone(), false));
    }
    let order_id = loop {
        let order_id = gen_order_id(uid, now);
        if !orders.iter().any(|order| order.order_id == order_id) {
            break order_id;
        }
    };
    Some((
        PayOrder {
            order_id,
            uid,
            store_id,
            good_id: good_id.to_string(),
            amount: product.price,
            product_name: product.name.clone(),
            status: STATUS_CREATED.to_string(),
            created_at: now,
            developer: true,
            ..PayOrder::default()
        },
        true,
    ))
}

#[derive(Debug, Clone, Default)]
pub struct PayConfirmOutcome {
    pub extended_monthly_sub: bool,
    pub result: i64,
    pub good_id: String,
    pub items: Vec<GrantedItem>,
    pub check_in_items: Vec<GrantedItem>,
}

impl PayConfirmOutcome {
    pub fn subscription_notice(&self) -> Option<serde_json::Value> {
        self.extended_monthly_sub.then(|| json!({"path":"extendMonthlySub","payload":{}}))
    }

    pub fn defer_subscription_notice(&self, state: &mut PlayerState) -> Result<(), RuleError> {
        if let Some(message) = self.subscription_notice() {
            crate::system_push::enqueue_messages(state, vec![message])?;
        }
        Ok(())
    }

    fn ok(good_id: &str, items: Vec<GrantedItem>) -> Self {
        Self {
            result: 0,
            extended_monthly_sub: false,
            good_id: good_id.to_string(),
            items,
            check_in_items: Vec::new(),
        }
    }

    pub fn reject(good_id: &str) -> Self {
        Self {
            result: 1,
            extended_monthly_sub: false,
            good_id: good_id.to_string(),
            items: Vec::new(),
            check_in_items: Vec::new(),
        }
    }
}

pub fn confirm_order(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    tables: Option<&PayTables>,
    shop_tables: &ShopTables,
    order: &mut PayOrder,
    fake_mode: bool,
) -> Result<PayConfirmOutcome, RuleError> {
    let eligible_developer = fake_mode
        && order.developer
        && order.external.is_none()
        && order.status == STATUS_CREATED
        && now < order.created_at.saturating_add(900);
    let verified_paid = order.status == STATUS_PAID
        && order.amount > 0
        && !order.developer
        && order
            .external
            .as_ref()
            .is_none_or(|ext| ext.transaction_id.is_some());
    if !eligible_developer && !verified_paid {
        return Ok(PayConfirmOutcome::reject(&order.good_id));
    }
    let good_id = &order.good_id;
    if order.external.is_none() {
        let tables = tables.ok_or_else(|| RuleError::internal("支付商品表未加载"))?;
        if !tables.product(order.store_id).is_some_and(|product| {
            product.on_sale && product.product_id == *good_id && product.price == order.amount
        }) {
            return Ok(PayConfirmOutcome::reject(good_id));
        }
    }
    let outcome = if let Some(package) = package.filter(|package| {
        crate::shop::monthly_sub_good_id(Some(package)).as_deref() == Some(good_id.as_str())
    }) {
        // 月卡只认可信的 paid 订单，不走用于开发的免支付发货。
        if !verified_paid {
            return Ok(PayConfirmOutcome::reject(good_id));
        }
        let Some(outcome) = deliver_subscription(state, package, now, shop_tables, good_id)?
        else {
            return Ok(PayConfirmOutcome::reject(good_id));
        };
        outcome
    } else {
        let Some(items) = deliver(state, package, now, shop_tables, good_id)? else {
            return Ok(PayConfirmOutcome::reject(good_id));
        };
        PayConfirmOutcome::ok(good_id, items)
    };
    order.status = STATUS_DELIVERED.to_string();
    order.delivered_at = Some(now);
    order.receipt = Some(PayReceipt {
        items: outcome.items.clone(),
        check_in_items: outcome.check_in_items.clone(),
        presented: false,
    });
    Ok(outcome)
}

fn deliver_subscription(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    shop: &ShopTables,
    good_id: &str,
) -> Result<Option<PayConfirmOutcome>, RuleError> {
    const DAY: i64 = 86_400;
    const DURATION: i64 = 30 * DAY;
    const START: &[&str] = &["status", "monthlySubscriptionStartTime"];
    const END: &[&str] = &["status", "monthlySubscriptionEndTime"];
    let Some(pack) = shop
        .table(crate::shop::ShopListKind::Gp)
        .get("monthlySub")
        .and_then(Value::as_array)
        .and_then(|rows| {
            rows.iter()
                .find(|row| row["goodId"].as_str() == Some(good_id))
        })
    else {
        return Ok(None);
    };
    let rewards = crate::shop_buy::gp_pack_rewards(Some(package), pack);
    if rewards.is_empty()
        || rewards
            .iter()
            .any(|item| item.count <= 0 || item.item_type.is_empty())
    {
        return Ok(None);
    }
    let Some(max_days) = package
        .root_record(
            GAME_DATA_TABLE,
            GAME_DATA_CLASS,
        )
        .and_then(|row| row.i64("MonthlySubRemainTimeLimitDays"))
        .filter(|days| *days >= 30)
    else {
        return Ok(None);
    };
    let day = crate::reset::game_day_key(now);
    let day_start = crate::reset::game_day_start_from_key(day);
    let old_start = state.get_i64(START).unwrap_or(0);
    let old_end = state.get_i64(END).unwrap_or(0);
    if old_start > now || (old_end >= now && old_start <= 0) {
        return Ok(None);
    }
    let active = old_end >= now;
    let end = if active {
        old_end.saturating_add(DURATION)
    } else {
        day_start.saturating_add(DURATION).saturating_sub(1)
    };
    // 客户端常量是购买前的剩余天数门槛（当前包 60），本次还会增加 30 日。
    if end.saturating_sub(day_start) >= max_days.saturating_mul(DAY).saturating_add(DURATION) {
        return Ok(None);
    }
    let mut prepared = state.fork();
    if !active {
        prepared.set_i64(START, now)?;
    }
    prepared.set_i64(END, end)?;
    let items = grant_rewards(&mut prepared, Some(package), now, &rewards)?;
    if items.is_empty() {
        return Ok(None);
    }
    // 若今天已签到且此前未享受当天月卡，支付确认补发一次当天奖励。
    let already_signed = crate::ext::ext_get_i64(&mut prepared, &["checkIn", "refreshDay"])
        == Some(day)
        && prepared.get_i64(&["checkIn", "canCheckIn"]) == Some(0);
    let was_active_today = old_start > 0 && old_start <= now && old_end >= day_start;
    let check_in_items = if already_signed && !was_active_today {
        let daily = crate::checkin::subscription_rewards(&mut prepared, package, now)?;
        grant_rewards(&mut prepared, Some(package), now, &daily)?
    } else {
        Vec::new()
    };
    *state = prepared;
    Ok(Some(PayConfirmOutcome {
        extended_monthly_sub: active,
        check_in_items,
        ..PayConfirmOutcome::ok(good_id, items)
    }))
}

fn deliver(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    shop_tables: &ShopTables,
    good_id: &str,
) -> Result<Option<Vec<GrantedItem>>, RuleError> {
    if let Some(_rest) = good_id.strip_prefix(PREFIX_CASH) {
        let outcome = atomic_purchase(state, |candidate| {
            buy_cash_good(candidate, package, now, shop_tables, good_id, true)
        })?;
        if !outcome.accepted {
            return Ok(None);
        }
        return Ok(Some(outcome.items));
    }
    if let Some(_rest) = good_id.strip_prefix(PREFIX_GP) {
        let outcome = atomic_purchase(state, |candidate| {
            buy_gp_good(candidate, package, now, shop_tables, good_id, true)
        })?;
        if !outcome.accepted || outcome.items.is_empty() {
            return Ok(None);
        }
        return Ok(Some(outcome.items));
    }
    Ok(None)
}

pub fn gen_order_id(uid: i64, now: i64) -> String {
    let seed = order_seed(uid, now);
    format!("{}{}", utc_datetime14(now), random_digits(seed, 18))
}

fn order_seed(uid: i64, now: i64) -> u64 {
    let counter = ORDER_COUNTER.fetch_add(1, Ordering::Relaxed);
    splitmix64(now as u64 ^ uid as u64 ^ counter.wrapping_mul(0x9E3779B97F4A7C15))
}

fn random_digits(seed: u64, len: usize) -> String {
    let mut out = String::with_capacity(len);
    let mut state = seed;
    for _ in 0..len {
        state = splitmix64(state);
        out.push(char::from_digit((state % 10) as u32, 10).unwrap_or('0'));
    }
    out
}

pub fn utc_datetime14(ts: i64) -> String {
    let days = ts.div_euclid(86_400);
    let secs = ts.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let hour = secs / 3600;
    let minute = (secs % 3600) / 60;
    let second = secs % 60;
    format!("{year:04}{month:02}{day:02}{hour:02}{minute:02}{second:02}")
}
