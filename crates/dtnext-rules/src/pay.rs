//! /pay/* —— 支付订单：下单、确认发货与订单文件。
//!
//! 语义对齐参考实现 D:/develop/DoctorateTs/app/game/modules/pay：
//! - 商品表 data/shop/AllProductList.json（productList 386 条，形状可信/数值不可信），
//!   下单必须命中在售商品且 storeId 与 goodId 一致；
//! - 分片保存订单，状态机为 created -> paid -> delivered；客户端不能写付款状态。
//! - CS_ 发放现金包（含首充双倍），GP_ 发放组合包。常规月卡按内容包 ID 单独识别，
//!   只接受已付款且金额匹配的订单，不走开发免支付模式。
//! - 新发货由分片原子落盘。旧 WAL 仍按原发货路径重放，不为旧记录补造订阅。

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::blob_source::{BlobSource, DirSource};
use crate::calendar::civil_from_days;
use crate::grant::{grant_rewards, RewardBundle};
use crate::item::GrantedItem;
use crate::random::splitmix64;
use crate::shop::ShopTables;
use crate::shop_buy::{buy_cash_good, buy_gp_good};
use crate::RuleError;

/// 商品表文件名（与 data/shop/*.json 同目录）。
const FILE_PRODUCTS: &str = "AllProductList.json";
/// 订单状态：已创建。
pub const STATUS_CREATED: &str = "created";
/// 订单状态：已支付。
pub const STATUS_PAID: &str = "paid";
/// 订单状态：已发货。
pub const STATUS_DELIVERED: &str = "delivered";
/// 现金包前缀。
const PREFIX_CASH: &str = "CS_";
/// 组合包前缀。
const PREFIX_GP: &str = "GP_";

static ORDER_COUNTER: AtomicU64 = AtomicU64::new(0);

/// 商品位（AllProductList.productList 一条）。
#[derive(Debug, Clone, Default)]
pub struct PayProduct {
    pub store_id: i64,
    pub product_id: String,
    pub price: i64,
    pub name: String,
    pub on_sale: bool,
    pub platform: i64,
}

/// 支付商品表（只读）。
#[derive(Debug, Clone, Default)]
pub struct PayTables {
    products: Vec<PayProduct>,
}

impl PayTables {
    /// 从 data/shop 目录加载 AllProductList.json。
    pub fn from_dir(dir: &Path) -> Result<Self, RuleError> {
        Self::from_source(&DirSource::new(dir))
    }

    /// 从任意字节源加载商品表；缺 blob/解析失败返回 internal 错误。
    pub fn from_source(src: &dyn BlobSource) -> Result<Self, RuleError> {
        let Some(bytes) = src.blob(FILE_PRODUCTS) else {
            return Err(RuleError::internal(format!(
                "读取支付商品表失败: {FILE_PRODUCTS}"
            )));
        };
        let raw: Value = serde_json::from_slice(&bytes).map_err(|err| {
            RuleError::internal(format!("解析支付商品表失败 {FILE_PRODUCTS}: {err}"))
        })?;
        Ok(Self::from_value(&raw))
    }

    /// 从商品表文件加载；缺失/解析失败返回 internal 错误。
    pub fn from_file(path: &Path) -> Result<Self, RuleError> {
        let text = std::fs::read_to_string(path).map_err(|err| {
            RuleError::internal(format!("读取支付商品表失败 {}: {err}", path.display()))
        })?;
        let raw: Value = serde_json::from_str(&text).map_err(|err| {
            RuleError::internal(format!("解析支付商品表失败 {}: {err}", path.display()))
        })?;
        Ok(Self::from_value(&raw))
    }

    /// 从已解析 JSON 构造。
    pub fn from_value(raw: &Value) -> Self {
        let list = raw
            .get("productList")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let products = list
            .iter()
            .filter_map(|item| {
                let store_id = item.get("store_id").and_then(Value::as_i64)?;
                Some(PayProduct {
                    store_id,
                    product_id: item
                        .get("product_id")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    price: item.get("price").and_then(Value::as_i64).unwrap_or(0),
                    name: item
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    on_sale: item.get("status").and_then(Value::as_i64) == Some(1),
                    platform: item.get("platform").and_then(Value::as_i64).unwrap_or(1),
                })
            })
            .collect();
        Self { products }
    }

    /// 商品数量。
    pub fn product_count(&self) -> usize {
        self.products.len()
    }

    /// 按商品位 id 查找。
    pub fn product(&self, store_id: i64) -> Option<&PayProduct> {
        self.products.iter().find(|p| p.store_id == store_id)
    }
}

/// 一条支付订单。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PayOrder {
    #[serde(default)]
    pub order_id: String,
    #[serde(default)]
    pub uid: i64,
    #[serde(default)]
    pub store_id: i64,
    #[serde(default)]
    pub good_id: String,
    #[serde(default)]
    pub amount: i64,
    #[serde(default)]
    pub product_name: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub delivered_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external: Option<ExternalPayOrder>,
    #[serde(default)]
    pub developer: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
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
    #[serde(default)]
    pub presented: bool,
}

impl PayOrder {
    pub fn delivered(&self) -> bool {
        self.status == STATUS_DELIVERED
    }
}

/// 读取订单文件；不存在返回空列表。
pub fn load_orders(path: &Path) -> Result<Vec<PayOrder>, RuleError> {
    match std::fs::read_to_string(path) {
        Ok(text) => {
            if text.trim().is_empty() {
                return Ok(Vec::new());
            }
            serde_json::from_str(&text).map_err(|err| {
                RuleError::internal(format!("解析支付订单文件失败 {}: {err}", path.display()))
            })
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(err) => Err(RuleError::internal(format!(
            "读取支付订单文件失败 {}: {err}",
            path.display()
        ))),
    }
}

/// 覆盖写订单文件（父目录不存在时创建）。
pub fn save_orders(path: &Path, orders: &[PayOrder]) -> Result<(), RuleError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| {
            RuleError::internal(format!("创建支付订单目录失败 {}: {err}", parent.display()))
        })?;
    }
    let body = serde_json::to_vec(orders)
        .map_err(|err| RuleError::internal(format!("序列化支付订单失败: {err}")))?;
    std::fs::write(path, body)
        .map_err(|err| RuleError::internal(format!("写入支付订单失败 {}: {err}", path.display())))
}

/// 未确认（未发货）订单 id 列表。
pub fn unconfirmed_order_ids(
    orders: &[PayOrder],
    uid: i64,
    now: i64,
    developer: bool,
) -> Vec<String> {
    orders
        .iter()
        .filter(|order| {
            uid > 0
                && order.uid == uid
                && ((order.status == STATUS_PAID && !order.delivered())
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

/// 确认发货结果。
#[derive(Debug, Clone, Default)]
pub struct PayConfirmOutcome {
    pub result: i64,
    pub good_id: String,
    pub items: Vec<GrantedItem>,
    pub check_in_items: Vec<GrantedItem>,
}

impl PayConfirmOutcome {
    fn ok(good_id: &str, items: Vec<GrantedItem>) -> Self {
        Self {
            result: 0,
            good_id: good_id.to_string(),
            items,
            check_in_items: Vec::new(),
        }
    }

    fn reject(good_id: &str) -> Self {
        Self {
            result: 1,
            good_id: good_id.to_string(),
            items: Vec::new(),
            check_in_items: Vec::new(),
        }
    }
}

/// 确认订单并发货：状态机 + 商品复核 + 按前缀发货；成功才把订单标记 delivered。
pub fn confirm_order(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    tables: &PayTables,
    shop_tables: &ShopTables,
    orders: &mut [PayOrder],
    uid: i64,
    order_id: &str,
    fake_mode: bool,
) -> Result<PayConfirmOutcome, RuleError> {
    let Some(index) = orders.iter().position(|order| order.order_id == order_id) else {
        return Ok(PayConfirmOutcome::reject(""));
    };
    if uid <= 0 || orders[index].uid != uid {
        return Ok(PayConfirmOutcome::reject(""));
    }
    if orders[index].delivered() {
        return Ok(PayConfirmOutcome::reject(&orders[index].good_id));
    }
    let order = &orders[index];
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
    let store_id = orders[index].store_id;
    let good_id = orders[index].good_id.clone();
    let current = tables.product(store_id);
    let valid = current.is_some_and(|product| {
        product.on_sale && product.product_id == good_id && product.price == orders[index].amount
    });
    if !valid && orders[index].external.is_none() {
        return Ok(PayConfirmOutcome::reject(&good_id));
    }
    let outcome = if let Some(package) = package.filter(|package| {
        crate::shop::monthly_sub_good_id(Some(package)).as_deref() == Some(good_id.as_str())
    }) {
        // 月卡只认可信的 paid 订单，不走用于开发的免支付发货。
        let order = &orders[index];
        if order.status != STATUS_PAID
            || (order.external.is_none()
                && current
                    .is_none_or(|product| product.price <= 0 || product.price != order.amount))
        {
            return Ok(PayConfirmOutcome::reject(&good_id));
        }
        let Some(outcome) = deliver_subscription(state, package, now, shop_tables, &good_id)?
        else {
            return Ok(PayConfirmOutcome::reject(&good_id));
        };
        outcome
    } else {
        let Some(items) = deliver(state, package, now, shop_tables, &good_id)? else {
            return Ok(PayConfirmOutcome::reject(&good_id));
        };
        PayConfirmOutcome::ok(&good_id, items)
    };
    orders[index].status = STATUS_DELIVERED.to_string();
    orders[index].delivered_at = Some(now);
    orders[index].receipt = Some(PayReceipt {
        items: outcome.items.clone(),
        check_in_items: outcome.check_in_items.clone(),
        presented: false,
    });
    Ok(outcome)
}

/// WAL 重放：按记录重新执行一次发货（不查订单状态/支付模式/商品表），并把订单标记 delivered。
pub fn replay_confirm(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    shop_tables: &ShopTables,
    orders: &mut Vec<PayOrder>,
    order_id: &str,
    good_id: &str,
    store_id: i64,
    amount: i64,
    product_name: &str,
) -> Result<PayConfirmOutcome, RuleError> {
    let Some(items) = deliver(state, package, now, shop_tables, good_id)? else {
        return Ok(PayConfirmOutcome::reject(good_id));
    };
    match orders.iter_mut().find(|order| order.order_id == order_id) {
        Some(order) => {
            order.status = STATUS_DELIVERED.to_string();
            order.delivered_at = Some(now);
        }
        None => orders.push(PayOrder {
            order_id: order_id.to_string(),
            uid: 0,
            store_id,
            good_id: good_id.to_string(),
            amount,
            product_name: product_name.to_string(),
            status: STATUS_DELIVERED.to_string(),
            created_at: now,
            delivered_at: Some(now),
            ..PayOrder::default()
        }),
    }
    Ok(PayConfirmOutcome::ok(good_id, items))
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
            crate::battle::GAME_DATA_TABLE,
            crate::battle::GAME_DATA_CLASS,
        )
        .and_then(|row| row.i64("MonthlySubRemainTimeLimitDays"))
        .filter(|days| *days >= 30)
    else {
        return Ok(None);
    };
    let offset = crate::checkin::DAILY_REFRESH_OFFSET_SECS;
    let day = now.saturating_add(offset).div_euclid(DAY);
    let day_start = day.saturating_mul(DAY).saturating_sub(offset);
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
        check_in_items,
        ..PayConfirmOutcome::ok(good_id, items)
    }))
}

/// 按 goodId 前缀发货；返回 None 表示发货失败（订单保留）。
fn deliver(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    shop_tables: &ShopTables,
    good_id: &str,
) -> Result<Option<Vec<GrantedItem>>, RuleError> {
    if let Some(_rest) = good_id.strip_prefix(PREFIX_CASH) {
        let outcome = buy_cash_good(state, package, now, shop_tables, good_id, true)?;
        if !outcome.accepted {
            return Ok(None);
        }
        return Ok(Some(outcome.items));
    }
    if let Some(_rest) = good_id.strip_prefix(PREFIX_GP) {
        let outcome = buy_gp_good(state, package, now, shop_tables, good_id, true)?;
        if !outcome.accepted || outcome.items.is_empty() {
            return Ok(None);
        }
        return Ok(Some(outcome.items));
    }
    Ok(None)
}

/// 订单号：14 位 UTC 时间 + 18 位随机数字。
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

/// UTC 时间戳格式化为 14 位 YYYYMMDDhhmmss。
pub fn utc_datetime14(ts: i64) -> String {
    let days = ts.div_euclid(86_400);
    let secs = ts.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let hour = secs / 3600;
    let minute = (secs % 3600) / 60;
    let second = secs % 60;
    format!("{year:04}{month:02}{day:02}{hour:02}{minute:02}{second:02}")
}

/// 把响应里的 items 转成 ItemBundle JSON 数组。
pub fn items_json(items: &[GrantedItem]) -> Value {
    Value::Array(items.iter().map(GrantedItem::to_json).collect())
}

/// 把订单转成存档 JSON（调试/重放用）。
pub fn order_json(order: &PayOrder) -> Value {
    json!({
        "orderId": order.order_id,
        "uid": order.uid,
        "storeId": order.store_id,
        "goodId": order.good_id,
        "amount": order.amount,
        "productName": order.product_name,
        "status": order.status,
        "createdAt": order.created_at,
        "deliveredAt": order.delivered_at,
    })
}

/// 记录奖励到 GrantedItem（供重放/校验使用）。
pub fn reward_items(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    rewards: &[RewardBundle],
) -> Result<Vec<GrantedItem>, RuleError> {
    grant_rewards(state, package, now, rewards)
}
