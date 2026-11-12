//! /pay/* —— 支付订单：下单、确认发货与订单文件。
//!
//! 语义对齐参考实现 D:/develop/DoctorateTs/app/game/modules/pay：
//! - 商品表 data/shop/AllProductList.json（productList 386 条，形状可信/数值不可信），
//!   下单必须命中在售商品且 storeId 与 goodId 一致；
//! - 订单持久化到外部 JSON 文件（data/pay/orders.json），状态机 created -> paid -> delivered；
//!   本地缺省 fake 模式：created/paid 均可直接发货，real 模式只认 paid；
//! - 发货按 goodId 前缀：CS_ 走现金包（钻石，含首充双倍），GP_ 走组合包；
//!   GP_ 且无发放项（月卡等）拒绝且订单保留；
//! - 重放（WAL）不查静态表：按记录里的 orderId/goodId/storeId 重新执行一次发货并标记 ordered，
//!   订单文件缺失时用记录补建条目。

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::blob_source::{BlobSource, DirSource};
use crate::grant::{grant_rewards, RewardBundle};
use crate::item::GrantedItem;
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
                    on_sale: item.get("status").and_then(Value::as_i64).unwrap_or(1) == 1,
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
    std::fs::write(path, body).map_err(|err| {
        RuleError::internal(format!("写入支付订单失败 {}: {err}", path.display()))
    })
}

/// 未确认（未发货）订单 id 列表。
pub fn unconfirmed_order_ids(orders: &[PayOrder], uid: i64) -> Vec<String> {
    orders
        .iter()
        .filter(|order| order.uid == uid && !order.delivered())
        .map(|order| order.order_id.clone())
        .collect()
}

/// 下单结果。
#[derive(Debug, Clone, Default)]
pub struct PayCreateOutcome {
    pub accepted: bool,
    pub order_id: String,
    pub extension: Option<String>,
}

/// 下单：校验商品位与 goodId，写一条 created 订单并给出支付扩展参数。
pub fn create_order(
    tables: &PayTables,
    uid: i64,
    store_id: i64,
    good_id: &str,
    now: i64,
    orders: &mut Vec<PayOrder>,
) -> PayCreateOutcome {
    let Some(product) = tables.product(store_id) else {
        return PayCreateOutcome::default();
    };
    if !product.on_sale || good_id.trim().is_empty() {
        return PayCreateOutcome::default();
    }
    if !product.product_id.is_empty() && product.product_id != good_id {
        return PayCreateOutcome::default();
    }
    // 订单号必须跨进程唯一：冻结时间下仅靠时间+计数器会与历史订单撞号，因此对已有订单去重。
    let (order_id, seed) = loop {
        let seed = order_seed(uid, now);
        let order_id = format!("{}{}", utc_datetime14(now), random_digits(seed, 18));
        if !orders.iter().any(|order| order.order_id == order_id) {
            break (order_id, seed);
        }
    };
    let extension = json!({
        "appCode": random_hex(seed, 16),
        "amount": product.price,
        "productName": product.name,
        "extension": { "appStoreProductId": good_id },
        "uid": random_digits(seed ^ 0x5DEECE66D, 13),
        "outOrderId": order_id,
        "ts": now,
        "platform": product.platform,
        "sign": random_hex(seed ^ 0xA5A5A5A5, 32),
    });
    orders.push(PayOrder {
        order_id: order_id.clone(),
        uid,
        store_id,
        good_id: good_id.to_string(),
        amount: product.price,
        product_name: product.name.clone(),
        status: STATUS_CREATED.to_string(),
        created_at: now,
        delivered_at: None,
    });
    PayCreateOutcome {
        accepted: true,
        order_id,
        extension: Some(extension.to_string()),
    }
}

/// 确认发货结果。
#[derive(Debug, Clone, Default)]
pub struct PayConfirmOutcome {
    pub result: i64,
    pub good_id: String,
    pub items: Vec<GrantedItem>,
}

impl PayConfirmOutcome {
    fn ok(good_id: &str, items: Vec<GrantedItem>) -> Self {
        Self {
            result: 0,
            good_id: good_id.to_string(),
            items,
        }
    }

    fn reject(good_id: &str) -> Self {
        Self {
            result: 1,
            good_id: good_id.to_string(),
            items: Vec::new(),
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
    if orders[index].uid != uid {
        return Ok(PayConfirmOutcome::reject(""));
    }
    if orders[index].delivered() {
        let good_id = orders[index].good_id.clone();
        return Ok(PayConfirmOutcome::reject(&good_id));
    }
    if !fake_mode && orders[index].status != STATUS_PAID {
        let good_id = orders[index].good_id.clone();
        return Ok(PayConfirmOutcome::reject(&good_id));
    }
    let store_id = orders[index].store_id;
    let good_id = orders[index].good_id.clone();
    let current = tables.product(store_id);
    let valid = current.is_some_and(|product| {
        product.on_sale && !product.product_id.is_empty() && product.product_id == good_id
    });
    if !valid {
        return Ok(PayConfirmOutcome::reject(&good_id));
    }
    let Some(items) = deliver(state, package, now, shop_tables, &good_id)? else {
        return Ok(PayConfirmOutcome::reject(&good_id));
    };
    orders[index].status = STATUS_DELIVERED.to_string();
    orders[index].delivered_at = Some(now);
    Ok(PayConfirmOutcome::ok(&good_id, items))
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
        }),
    }
    Ok(PayConfirmOutcome::ok(good_id, items))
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

fn splitmix64(seed: u64) -> u64 {
    let mut z = seed.wrapping_add(0x9E3779B97F4A7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
    z ^ (z >> 31)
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

fn random_hex(seed: u64, len: usize) -> String {
    const HEX: [char; 16] = [
        '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', 'a', 'b', 'c', 'd', 'e', 'f',
    ];
    let mut out = String::with_capacity(len);
    let mut state = seed;
    for _ in 0..len {
        state = splitmix64(state);
        out.push(HEX[(state % 16) as usize]);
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

/// 1970-01-01 起的天数转 (年, 月, 日)。
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    if month <= 2 {
        year += 1;
    }
    (year, month, day)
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
pub fn reward_items(state: &mut PlayerState, package: Option<&Package>, now: i64, rewards: &[RewardBundle]) -> Result<Vec<GrantedItem>, RuleError> {
    grant_rewards(state, package, now, rewards)
}
