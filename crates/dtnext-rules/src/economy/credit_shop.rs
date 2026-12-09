//! 信用交易所（信用商店）商品生成与每日重置（切片 103）。
//!
//! 语义来源：PRTS「采购中心 / 信用交易所」+ 参考实现
//! D:/develop/DoctorateTs/app/game/modules/shop/logic/social.ts。要点：
//! - 每日 04:00（本地时区 UTC+8）重置购买记录 shop.SOCIAL.info，并把 curShopId 指向当天
//!   SOCIAL<YYYYMMDD>；日序号记在 dnExt.shop.socialDay（服务端专用、不下发），WAL 重放确定；
//! - 商品不在内容包里：内容包 shop_client_table 只有干员解锁组与展示元数据，常规物资从
//!   data/shop/credit-shop-rows.json 的 7 行候选池按当天日期种子抽选，每日 10 件
//!   （有干员合同时 1 件合同 + 9 件物资），每件当日限购 1 次；
//! - 折扣以 -50%/-75% 为主，约 10% 概率 -95%/-99% 特价（仅允许特价的物资可出），
//!   同一天内多个特价只保留 1 个（其余降为 -75%）；
//! - 干员合同：shop_client_table.CreditUnlockGroup 按组顺序取第一个未满 6 个信物的干员，
//!   价格按该干员累计消费档位（PRTS 价格表），占第 1 栏位；
//! - 累计信用消费 shop.SOCIAL.costSocialPoint 与信物数 shop.SOCIAL.charPurchase 由购买路径写档。

use std::path::Path;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::blob_source::{BlobSource, DirSource};
use crate::calendar::civil_from_days;
use crate::RuleError;

/// 信用交易所候选池文件（内容包外置数据，data/shop 下）。
pub const FILE_ROWS: &str = "credit-shop-rows.json";
/// 内容包商店客户端表与类名（干员解锁组来源）。
pub const SHOP_CLIENT_TABLE: &str = "shop_client_table";
pub const SHOP_CLIENT_CLASS: &str = "clz_Torappu_ShopClientData";
pub const CREDIT_UNLOCK_FIELD: &str = "CreditUnlockGroup";
/// 内容包物品表（名称与入账类型）。
pub const ITEM_TABLE: &str = "item_table";
pub const ITEM_CONTAINER: &str = "Items";
pub const ITEM_TYPE_ENUM: &str = "enum__Torappu_ItemType";
/// 内容包角色表（合同展示名）。
pub const CHARACTER_TABLE: &str = "character_table";
pub const CHARACTER_CONTAINER: &str = "Characters";
/// 干员合同入账类型与信物上限（PRTS：每名信用干员可买 6 个信物满潜）。
pub const CHAR_TYPE: &str = "CHAR";
pub const CONTRACT_MAX: i64 = 6;
/// 每日重置锚点：本地时区 04:00。
pub const RESET_OFFSET_SECS: i64 = 4 * 3600;
/// dnExt 下的信用商店日序号。
const DAY_KEY: [&str; 2] = ["shop", "socialDay"];

/// 候选池条目（rows JSON 的单个物资）。
#[derive(Debug, Clone, Default)]
pub struct CreditEntry {
    pub id: String,
    pub count: i64,
    pub origin_price: i64,
    pub allow95: bool,
    pub allow99: bool,
}

/// 信用交易所候选池（rows：7 行并列随机抽取项）。
#[derive(Debug, Clone, Default)]
pub struct CreditRows {
    rows: Vec<Vec<CreditEntry>>,
}

impl CreditRows {
    /// 从 data/shop 目录加载候选池；文件缺失按空池处理（列表退化为静态基座）。
    pub fn from_dir(dir: &Path) -> Result<Self, RuleError> {
        Self::from_source(&DirSource::new(dir))
    }

    /// 从任意字节源加载候选池；缺 blob 按空池处理，与 `from_dir` 行为一致。
    pub fn from_source(src: &dyn BlobSource) -> Result<Self, RuleError> {
        let Some(bytes) = src.blob(FILE_ROWS) else {
            return Ok(Self::default());
        };
        let value: Value = dtnext_json::from_slice(&bytes)
            .map_err(|err| RuleError::internal(format!("解析信用交易所候选池失败: {err}")))?;
        Ok(Self::from_value(&value))
    }

    /// 从 JSON 视图构造（rows 数组，每行为物资数组）。
    pub fn from_value(value: &Value) -> Self {
        let mut rows = Vec::new();
        if let Some(list) = value.get("rows").and_then(Value::as_array) {
            for row in list {
                let Some(entries) = row.as_array() else {
                    continue;
                };
                let mut out = Vec::new();
                for entry in entries {
                    let Some(id) = entry.get("id").and_then(Value::as_str) else {
                        continue;
                    };
                    out.push(CreditEntry {
                        id: id.to_string(),
                        count: entry.get("count").and_then(Value::as_i64).unwrap_or(1),
                        origin_price: entry
                            .get("originPrice")
                            .and_then(Value::as_i64)
                            .unwrap_or(0),
                        allow95: entry
                            .get("allow95")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                        allow99: entry
                            .get("allow99")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                    });
                }
                if !out.is_empty() {
                    rows.push(out);
                }
            }
        }
        Self { rows }
    }

    /// 候选池是否为空（为空时调用方退回静态基座）。
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// 候选池行数（诊断用）。
    pub fn row_count(&self) -> usize {
        self.rows.len()
    }
}

/// 日期种子伪随机（线性同余）：同日稳定、次日自然轮换。
struct Rng {
    state: u32,
}

impl Rng {
    fn new(seed: &str) -> Self {
        let mut state = 0u32;
        for ch in seed.chars() {
            state = state.wrapping_mul(31).wrapping_add(ch as u32);
        }
        Self { state }
    }

    fn next(&mut self) -> f64 {
        self.state = self
            .state
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        self.state as f64 / 4_294_967_296.0
    }
}

/// 本地时区（UTC+8）04:00 重置边界下的日序号。
pub fn day_index(now: i64) -> i64 {
    (now + RESET_OFFSET_SECS).div_euclid(86_400)
}

/// 当天信用商店 ID（SOCIAL<YYYYMMDD>，商品 goodId 前缀）。
pub fn social_prefix(now: i64) -> String {
    let (year, month, day) = civil_from_days(day_index(now));
    format!("SOCIAL{year}{month:02}{day:02}")
}

/// 每日重置：跨日时清空 shop.SOCIAL.info 并把 curShopId 指向当天。
///
/// 幂等：日序号相同直接返回 false；序号记在 dnExt.shop.socialDay，重启/重放确定。
///
/// 首次见到存档（没有 dnExt 日序号）时先看 `shop.SOCIAL.curShopId`：官服每次下发列表都会
/// 把它写成 `SOCIAL<yyyymmdd>`（官方存档实测 `SOCIAL20261111`），所以它是可信的「存档当日」
/// 锚点。当天一致 ⇒ 只补基线、不清档；否则才按跨日清档。旧实现无条件先清空，导入官服存档
/// 时会把当天已购记录（3 条）洗掉（2026-11-12 官服存档对拍，shop 分区 SOCIAL.info 差异）。
pub fn refresh_daily(state: &mut PlayerState, now: i64) -> Result<bool, RuleError> {
    let day = day_index(now);
    if crate::ext::ext_get_i64(state, &DAY_KEY) == Some(day) {
        return Ok(false);
    }
    let today = social_prefix(now);
    let saved_shop = state
        .get(&["shop", "SOCIAL", "curShopId"])
        .and_then(|value| value.as_str().map(str::to_string));
    if saved_shop.as_deref() == Some(today.as_str()) {
        crate::ext::ext_set_i64(state, &DAY_KEY, day)?;
        return Ok(true);
    }
    state.set_value(&["shop", "SOCIAL", "info"], json!([]))?;
    state.set_value(&["shop", "SOCIAL", "curShopId"], json!(today))?;
    crate::ext::ext_set_i64(state, &DAY_KEY, day)?;
    Ok(true)
}

/// 内容包物品 → (展示名, 入账类型)。
fn item_meta(package: Option<&Package>, item_id: &str) -> (String, String) {
    let Some(package) = package else {
        return (item_id.to_string(), "MATERIAL".to_string());
    };
    let Some(record) = package.record(ITEM_TABLE, ITEM_CONTAINER, item_id) else {
        return (item_id.to_string(), "MATERIAL".to_string());
    };
    let name = record.str("Name").unwrap_or(item_id).to_string();
    let ty = record
        .i64("ItemType")
        .and_then(|value| package.enum_name(ITEM_TYPE_ENUM, value))
        .unwrap_or("MATERIAL")
        .to_string();
    (name, ty)
}

/// 干员展示名（合同 displayName）。
fn char_name(package: Option<&Package>, char_id: &str) -> String {
    package
        .and_then(|package| package.record(CHARACTER_TABLE, CHARACTER_CONTAINER, char_id))
        .and_then(|record| record.str("Name"))
        .map(str::to_string)
        .unwrap_or_else(|| char_id.to_string())
}

/// 干员合同累计消费档位价格（PRTS 采购中心：信用干员价格随累计信用消费提升）。
fn contract_price(unlock_num: i64) -> i64 {
    const TIERS: [(i64, i64); 13] = [
        (0, 100),
        (200, 120),
        (500, 140),
        (1000, 160),
        (1500, 160),
        (2000, 180),
        (3000, 200),
        (4000, 200),
        (5000, 240),
        (6000, 240),
        (7000, 240),
        (8500, 240),
        (10000, 300),
    ];
    let mut price = 300;
    for (num, value) in TIERS {
        if unlock_num >= num {
            price = value;
        }
    }
    price
}

/// 干员合同（当前可兑换干员）。
struct Contract {
    char_id: String,
    display_name: String,
    price: i64,
    avail: i64,
}

/// 存档某干员已购信物数（shop.SOCIAL.charPurchase）。
pub fn purchased_count(state: &mut PlayerState, char_id: &str) -> i64 {
    state
        .get(&["shop", "SOCIAL", "charPurchase", char_id])
        .and_then(|value| value.as_i64())
        .unwrap_or(0)
}

/// 读存档信物数（shop.SOCIAL.charPurchase）。
fn char_purchase(state: &mut PlayerState) -> Map<String, Value> {
    state
        .get(&["shop", "SOCIAL", "charPurchase"])
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default()
}

/// 累计消费（存档优先，否则按已购信物档位推导）。
fn derived_costs(package: Option<&Package>, purchases: &Map<String, Value>) -> (i64, String) {
    let mut cost = 0i64;
    let mut group = "creditGroup1".to_string();
    let Some(package) = package else {
        return (cost, group);
    };
    let Some(groups) = package.keys(SHOP_CLIENT_TABLE, CREDIT_UNLOCK_FIELD) else {
        return (cost, group);
    };
    for group_id in groups {
        let Some(record) = package.record(SHOP_CLIENT_TABLE, CREDIT_UNLOCK_FIELD, &group_id) else {
            continue;
        };
        let Some(entries) = record.list("CharDict") else {
            continue;
        };
        let mut seen: Vec<String> = Vec::new();
        for i in 0..entries.len() {
            let Some(entry) = entries.table(i) else {
                continue;
            };
            let Some(char_id) = entry.str("CharId").map(str::to_string) else {
                continue;
            };
            if seen.iter().any(|known| known == &char_id) {
                continue;
            }
            seen.push(char_id.clone());
            let bought = purchases.get(&char_id).and_then(Value::as_i64).unwrap_or(0);
            if bought <= 0 {
                continue;
            }
            if group_id == "creditGroup2" {
                group = "creditGroup2".to_string();
            }
            let mut tiers: Vec<i64> = Vec::new();
            for j in 0..entries.len() {
                let Some(other) = entries.table(j) else {
                    continue;
                };
                if other.str("CharId") == Some(char_id.as_str()) {
                    tiers.push(other.i64("UnlockNum").unwrap_or(0));
                }
            }
            if tiers.is_empty() {
                continue;
            }
            let index = (bought - 1).min(tiers.len() as i64 - 1).max(0) as usize;
            cost = cost.max(tiers[index]);
        }
    }
    (cost, group)
}

/// 当前干员合同：组顺序上第一个未满 6 个信物的干员。
fn current_contract(
    package: Option<&Package>,
    purchases: &Map<String, Value>,
    spent: i64,
) -> Option<Contract> {
    let package = package?;
    let groups = package.keys(SHOP_CLIENT_TABLE, CREDIT_UNLOCK_FIELD)?;
    for group_id in groups {
        let Some(record) = package.record(SHOP_CLIENT_TABLE, CREDIT_UNLOCK_FIELD, &group_id) else {
            continue;
        };
        let Some(entries) = record.list("CharDict") else {
            continue;
        };
        let mut seen: Vec<String> = Vec::new();
        for i in 0..entries.len() {
            let Some(entry) = entries.table(i) else {
                continue;
            };
            let Some(char_id) = entry.str("CharId").map(str::to_string) else {
                continue;
            };
            if seen.iter().any(|known| known == &char_id) {
                continue;
            }
            seen.push(char_id.clone());
            let bought = purchases.get(&char_id).and_then(Value::as_i64).unwrap_or(0);
            if bought >= CONTRACT_MAX {
                continue;
            }
            return Some(Contract {
                display_name: char_name(Some(package), &char_id),
                char_id,
                // 官方口径：干员合同价格随「累计信用消费」提升（PRTS 采购中心价格表），
                // 与当前干员已购信物数无关。
                price: contract_price(spent),
                avail: (CONTRACT_MAX - bought).max(0),
            });
        }
    }
    None
}

/// 单个物资的折扣力度（0.5/0.75 主档，允许特价的物资约 3%/6% 概率 -99%/-95%）。
fn discount(rng: &mut Rng, entry: &CreditEntry) -> f64 {
    let roll = rng.next();
    if entry.allow99 && roll < 0.03 {
        return 0.99;
    }
    if entry.allow95 && roll < 0.06 {
        return 0.95;
    }
    if roll < 0.45 {
        0.5
    } else {
        0.75
    }
}

/// 按当天种子生成常规物资（count 件，折扣高优先排序）。
fn normal_goods(
    rows: &CreditRows,
    package: Option<&Package>,
    prefix: &str,
    count: usize,
) -> Vec<Value> {
    let mut rng = Rng::new(prefix);
    let mut picked: Vec<(CreditEntry, f64)> = Vec::new();
    for _ in 0..count {
        if rows.rows.is_empty() {
            break;
        }
        let row_index = (rng.next() * rows.rows.len() as f64) as usize;
        let row = &rows.rows[row_index.min(rows.rows.len() - 1)];
        if row.is_empty() {
            continue;
        }
        let entry_index = (rng.next() * row.len() as f64) as usize;
        picked.push((row[entry_index.min(row.len() - 1)].clone(), 0.0));
    }
    if picked.is_empty() {
        return Vec::new();
    }
    // 打折商品数 3..=7（不超过 count），Fisher-Yates 选下标。
    let total = picked.len();
    let disc_count = total.min(3 + (rng.next() * 5.0) as usize);
    let mut indices: Vec<usize> = (0..total).collect();
    for i in (1..total).rev() {
        let j = (rng.next() * (i + 1) as f64) as usize;
        indices.swap(i, j.min(i));
    }
    let mut discounted = vec![false; total];
    for index in indices.iter().take(disc_count) {
        discounted[*index] = true;
    }
    let mut special_seen = false;
    for (index, (entry, value)) in picked.iter_mut().enumerate() {
        if !discounted[index] {
            continue;
        }
        let mut roll = discount(&mut rng, entry);
        if roll >= 0.9 {
            if special_seen {
                roll = 0.75;
            } else {
                special_seen = true;
            }
        }
        *value = roll;
    }
    let mut goods: Vec<(Value, f64, usize)> = Vec::new();
    for (index, (entry, roll)) in picked.iter().enumerate() {
        let (name, ty) = item_meta(package, &entry.id);
        let price = (entry.origin_price as f64 * (1.0 - roll)).round() as i64;
        let good = json!({
            "goodId": format!("{prefix}_T2_goods_{}_{}", index + 1, index + 1),
            "displayName": name,
            "originPrice": entry.origin_price,
            "price": price,
            "discount": roll,
            "slotId": index + 1,
            "availCount": 1,
            "item": { "id": entry.id, "count": entry.count, "type": ty },
        });
        goods.push((good, *roll, index));
    }
    goods.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.2.cmp(&b.2))
    });
    goods.into_iter().map(|(good, _, _)| good).collect()
}

/// 信用商店列表响应体（不含 playerDataDelta）：当天商品 + 玩家信物/累计消费/干员组。
pub fn social_good_list(
    state: &mut PlayerState,
    package: Option<&Package>,
    rows: &CreditRows,
    now: i64,
) -> Value {
    let prefix = social_prefix(now);
    let purchases = char_purchase(state);
    let (derived_cost, derived_group) = derived_costs(package, &purchases);
    let saved_cost = state
        .get_i64(&["shop", "SOCIAL", "costSocialPoint"])
        .unwrap_or(0);
    // 存档里的累计信用消费是权威口径（购买路径实时累加）；缺失时才按已购信物档位推导。
    let spent = if saved_cost > 0 {
        saved_cost
    } else {
        derived_cost
    };
    let contract = current_contract(package, &purchases, spent);
    let normal_count = if contract.is_some() { 9 } else { 10 };
    let mut good_list = Vec::new();
    if let Some(contract) = &contract {
        good_list.push(json!({
            "goodId": format!("{prefix}_T1_{}", contract.char_id),
            "displayName": contract.display_name,
            "originPrice": contract.price,
            "price": contract.price,
            "discount": 0.0,
            "slotId": 1,
            "availCount": contract.avail,
            "item": { "id": contract.char_id, "count": 1, "type": CHAR_TYPE },
            "slotItem": {
                "price": contract.price,
                "displayName": contract.display_name,
                "item": { "id": contract.char_id, "count": 1, "type": CHAR_TYPE },
            },
        }));
    }
    let offset = good_list.len();
    for (index, mut good) in normal_goods(rows, package, &prefix, normal_count)
        .into_iter()
        .enumerate()
    {
        if let Some(map) = good.as_object_mut() {
            map.insert("slotId".to_string(), json!(offset + index + 1));
        }
        good_list.push(good);
    }
    json!({
        "goodList": good_list,
        "charPurchase": Value::Object(purchases.clone()),
        "costSocialPoint": spent,
        "creditGroup": derived_group,
        "curShopId": prefix,
    })
}
