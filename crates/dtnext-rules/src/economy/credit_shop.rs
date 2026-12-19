//! 信用交易所每日 04:00（中国时间）刷新物资。
//!
//! 按 PRTS《采购中心·信用交易所/干员兑换》，次日消费达标的下一份合同才会在
//! 第 1 栏出现，未买不换、当天售罄不补。顺序及门槛取同版本资源包 CreditUnlockGroup；
//! 普通商品从 shop/credit-shop-rows.json 的候选池中按日期确定。

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::calendar::civil_from_days;
use crate::{ConfigBlobs, RuleError};

pub const FILE_ROWS: &str = "credit-shop-rows.json";
/// 内容包商店客户端表与类名（干员解锁组来源）。
pub use dtnext_rules_core::tables::{SHOP_CLIENT_TABLE, SHOP_CLIENT_CLASS};
pub const CREDIT_UNLOCK_FIELD: &str = "CreditUnlockGroup";
/// 内容包物品表（名称与入账类型）。
pub use dtnext_rules_core::tables::{ITEM_TABLE, ITEMS_CONTAINER as ITEM_CONTAINER};
pub use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
/// 内容包角色表（合同展示名）。
pub use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER as CHARACTER_CONTAINER};
/// 干员合同入账类型与信物上限（PRTS：每名信用干员可买 6 个信物满潜）。
pub const CHAR_TYPE: &str = "CHAR";
/// 每日重置锚点：本地时区 04:00。
pub const RESET_OFFSET_SECS: i64 = 4 * 3600;
/// dnExt 下的信用商店日序号。
const DAY_KEY: [&str; 2] = ["shop", "socialDay"];
const SPENT_KEY: [&str; 2] = ["shop", "socialDayOpeningSpent"];

/// 提供同一内容包声明的结转阈值。尚未确认首次跨日提醒及余额例外，不执行扣减。
pub fn diagnostic_credit_limit(package: &Package) -> Option<i64> {
    use dtnext_rules_core::character::{GAME_DATA_CLASS, GAME_DATA_TABLE};

    package.root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)?
        .i64("CreditLimit")
        .filter(|limit| *limit > 0)
}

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
    /// 缺少候选池时只展示静态商品。
    pub fn from_source(src: &ConfigBlobs) -> Result<Self, RuleError> {
        let Some(bytes) = src.get(FILE_ROWS) else {
            return Ok(Self::default());
        };
        let value: Value = dtnext_json::from_slice(bytes)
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

/// 跨日清空购买记录。导入时若缺少 dnExt 日序，以 SOCIAL<yyyymmdd> 判断是否保留当天记录
/// （2026-11-12 官服存档对拍）。
pub fn refresh_daily(state: &mut PlayerState, now: i64) -> Result<bool, RuleError> {
    let day = day_index(now);
    if crate::ext::ext_get_i64(state, &DAY_KEY) == Some(day) {
        return snapshot_contract_spend(state);
    }
    let today = social_prefix(now);
    let saved_shop = state
        .get(&["shop", "SOCIAL", "curShopId"])
        .and_then(|value| value.as_str().map(str::to_string));
    if saved_shop.as_deref() == Some(today.as_str()) {
        snapshot_contract_spend(state)?;
        crate::ext::ext_set_i64(state, &DAY_KEY, day)?;
        return Ok(true);
    }
    state.set_value(&["shop", "SOCIAL", "info"], json!([]))?;
    state.set_value(&["shop", "SOCIAL", "curShopId"], json!(today))?;
    let spent = state.get_i64(&["shop", "SOCIAL", "costSocialPoint"]);
    crate::ext::ext_set(state, &SPENT_KEY, json!(spent))?;
    crate::ext::ext_set_i64(state, &DAY_KEY, day)?;
    Ok(true)
}

fn snapshot_contract_spend(state: &mut PlayerState) -> Result<bool, RuleError> {
    if crate::ext::ext_get(state, &SPENT_KEY).is_some() {
        return Ok(false);
    }
    let spent = state.get_i64(&["shop", "SOCIAL", "costSocialPoint"]);
    crate::ext::ext_set(state, &SPENT_KEY, json!(spent))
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

/// 客户端 CreditUnlockGroup 提供门槛和顺序，没有报价。报价不随当天消费改变。
#[derive(serde::Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CreditShopRules {
    shelf_slots: usize,
    by_unlock_spend: std::collections::BTreeMap<String, i64>,
    #[serde(default, rename = "source")]
    _source: Option<String>,
}

fn credit_rules(package: Option<&Package>) -> std::sync::Arc<CreditShopRules> {
    const BUNDLED: &[u8] = include_bytes!("../../../../data/rule-data/credit-shop-rules.json");
    static BASELINE: std::sync::OnceLock<std::sync::Arc<CreditShopRules>> = std::sync::OnceLock::new();
    let baseline = || BASELINE.get_or_init(|| {
        std::sync::Arc::new(dtnext_json::from_slice(BUNDLED).expect("bundled credit shop rules"))
    }).clone();
    let Some(package) = package else { return baseline() };
    package.cached_projection(|| {
        let Some(bytes) = package.rule_data("credit-shop-rules") else { return baseline() };
        match dtnext_json::from_slice::<CreditShopRules>(bytes) {
            Ok(rules) if (1..=64).contains(&rules.shelf_slots)
                && rules.by_unlock_spend.iter().all(|(threshold, price)| {
                    threshold.parse::<i64>().is_ok_and(|value| value >= 0 && value.to_string() == threshold.as_str())
                        && *price > 0
                }) => std::sync::Arc::new(rules),
            _ => {
                tracing::warn!("invalid credit shop rule configuration");
                baseline()
            }
        }
    }).as_ref().clone()
}

pub(crate) fn shelf_slots(package: Option<&Package>) -> usize {
    credit_rules(package).shelf_slots
}

struct ContractTier {
    group: String,
    char_id: String,
    unlock: i64,
}

fn contract_tiers(package: Option<&Package>, now: i64) -> Vec<ContractTier> {
    let Some(package) = package else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    for group in package.keys(SHOP_CLIENT_TABLE, CREDIT_UNLOCK_FIELD).unwrap_or_default() {
        let Some(record) = package.record(SHOP_CLIENT_TABLE, CREDIT_UNLOCK_FIELD, &group) else {
            continue;
        };
        let started = record.i64("StartDateTime").unwrap_or(0);
        if started > now {
            continue;
        }
        let Some(entries) = record.list("CharDict") else {
            continue;
        };
        for i in 0..entries.len() {
            let Some(entry) = entries.table(i) else {
                continue;
            };
            let Some(char_id) = entry.str("CharId").filter(|id| !id.is_empty()) else {
                continue;
            };
            let unlock = entry.i64("UnlockNum").unwrap_or(0);
            rows.push((
                started,
                entry.i64("SortId").unwrap_or(i as i64),
                ContractTier { group: group.clone(), char_id: char_id.to_string(), unlock },
            ));
        }
    }
    rows.sort_by(|a, b| (a.0, &a.2.group, a.1).cmp(&(b.0, &b.2.group, b.1)));
    rows.into_iter().map(|(_, _, tier)| tier).collect()
}

/// Real purchases and their derived spend are never affected by this view.
/// Fail closed if a matching, fully provided instance cannot be proven.
fn supplied_contracts<'a>(
    state: &mut PlayerState,
    package: Option<&Package>,
    tiers: &'a [ContractTier],
) -> std::collections::BTreeSet<&'a str> {
    let Some(package) = package.filter(|_| crate::is_managed_maxed_sandbox(state)) else {
        return Default::default();
    };
    tiers.iter().map(|tier| tier.char_id.as_str())
        .collect::<std::collections::BTreeSet<_>>().into_iter()
        .filter(|id| has_full_potential(state, package, id))
        .collect()
}

pub(crate) fn has_full_potential(state: &mut PlayerState, package: &Package, id: &str) -> bool {
    let Some(row) = package.record(CHARACTER_TABLE, CHARACTER_CONTAINER, id) else {
        return false;
    };
    if row.bool("IsNotObtainable") == Some(true) {
        return false;
    }
    let limit = row.i64("MaxPotentialLevel").unwrap_or(5);
    if !(1..=5).contains(&limit) {
        return false;
    }
    let Some(inst) = state.find_map_str_field(&["troop", "chars"], "charId", |key, char_id| {
        (char_id == id).then(|| key.to_owned())
    }) else {
        return false;
    };
    state.get_i64(&["troop", "chars", &inst, "potentialRank"]) == Some(limit)
}

fn char_purchase(state: &mut PlayerState) -> Map<String, Value> {
    state
        .get(&["shop", "SOCIAL", "charPurchase"])
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default()
}

fn count_owned(purchases: &Map<String, Value>, char_id: &str) -> i64 {
    purchases.get(char_id).and_then(Value::as_i64).unwrap_or(0).max(0)
}

/// 将今日购买还原为开店时的已购数量；本日已售合同仍在原位。
fn opening_purchases(state: &mut PlayerState, prefix: &str, purchases: &Map<String, Value>) -> Map<String, Value> {
    let mut counts = purchases.clone();
    let contract_prefix = format!("{prefix}_T1_");
    let Some(Value::Array(info)) = state.get(&["shop", "SOCIAL", "info"]) else {
        return counts;
    };
    for row in info {
        let Some(id) = row["id"].as_str().and_then(|id| id.strip_prefix(&contract_prefix)) else {
            continue;
        };
        let bought = row["count"].as_i64().unwrap_or(0).max(0);
        let opening = count_owned(&counts, id).saturating_sub(bought).max(0);
        counts.insert(id.to_string(), json!(opening));
    }
    counts
}

fn contract_progress<'a>(
    tiers: &'a [ContractTier],
    purchased: &Map<String, Value>,
    provided: &std::collections::BTreeSet<&str>,
) -> (i64, Option<&'a ContractTier>, &'a str) {
    use std::collections::BTreeMap;

    let mut owned_by_char: BTreeMap<&str, i64> = BTreeMap::new();
    let mut achieved = 0;
    let mut next = None;
    for tier in tiers {
        let remaining = owned_by_char.entry(&tier.char_id)
            .or_insert_with(|| count_owned(purchased, &tier.char_id));
        if *remaining > 0 {
            *remaining -= 1;
            achieved = achieved.max(tier.unlock);
        } else if !provided.contains(tier.char_id.as_str()) {
            next = next.or(Some(tier));
        }
    }
    let group = next.or_else(|| tiers.last()).map_or("creditGroup1", |tier| tier.group.as_str());
    (achieved, next, group)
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
    let tiers = contract_tiers(package, now);
    let ordinary = Default::default();
    let (derived_cost, _, _) = contract_progress(&tiers, &purchases, &ordinary);
    let spent = state
        .get_i64(&["shop", "SOCIAL", "costSocialPoint"])
        .unwrap_or(derived_cost)
        .max(0);
    let opening = opening_purchases(state, &prefix, &purchases);
    let (derived_opening, ordinary_next, ordinary_group) = contract_progress(&tiers, &opening, &ordinary);
    let provided = supplied_contracts(state, package, &tiers);
    let next = if provided.is_empty() {
        ordinary_next
    } else {
        contract_progress(&tiers, &opening, &provided).1
    };
    let group = next.map_or(ordinary_group, |tier| tier.group.as_str());
    let opening_spent = match crate::ext::ext_get(state, &SPENT_KEY) {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0).max(0),
        Some(_) => derived_opening,
        None => spent,
    };
    let rules = credit_rules(package);
    let price = |tier: &ContractTier| {
        (tier.unlock <= opening_spent).then(|| rules.by_unlock_spend.get(&tier.unlock.to_string()).copied()).flatten()
    };
    let contract = next.and_then(|tier| price(tier).map(|price| (tier, price)));
    let normal_count = rules.shelf_slots.saturating_sub(usize::from(contract.is_some()));
    let old_count = rules.shelf_slots.saturating_sub(usize::from(ordinary_next.and_then(price).is_some()));
    let mut good_list = Vec::new();
    if let Some((tier, price)) = contract {
        let name = char_name(package, &tier.char_id);
        let sold = count_owned(&purchases, &tier.char_id) > count_owned(&opening, &tier.char_id);
        good_list.push(json!({
            "goodId": format!("{prefix}_T1_{}", tier.char_id),
            "displayName": name,
            "originPrice": price,
            "price": price,
            "discount": 0.0,
            "slotId": 1,
            "availCount": i64::from(!sold),
            "item": { "id": tier.char_id, "count": 1, "type": CHAR_TYPE },
            "slotItem": {
                "price": price,
                "displayName": name,
                "item": { "id": tier.char_id, "count": 1, "type": CHAR_TYPE },
            },
        }));
    }
    let offset = good_list.len();
    let mut normal = normal_goods(rows, package, &prefix, old_count);
    if old_count < normal_count {
        // Preserve existing T2 ids and prices on the day the optional T1 slot
        // disappears. Fill only its freed space with the next deterministic row.
        normal.extend(normal_goods(rows, package, &prefix, normal_count).into_iter().filter(|row| {
            row["slotId"].as_u64().is_some_and(|slot| slot > old_count as u64)
        }));
    }
    for (index, mut good) in normal.into_iter().take(normal_count).enumerate() {
        if let Some(map) = good.as_object_mut() {
            map.insert("slotId".to_string(), json!(offset + index + 1));
        }
        good_list.push(good);
    }
    json!({
        "goodList": good_list,
        "charPurchase": Value::Object(purchases.clone()),
        "costSocialPoint": spent,
        "creditGroup": group,
        "curShopId": prefix,
    })
}

#[cfg(test)]
mod carryover_tests {
    use super::*;

    #[test]
    #[ignore = "requires DTNEXT_REGRESSION_PACKAGE from the CN 2.8.01 release"]
    fn credit_limit_loads_official_resource_package() {
        use dtnext_rules_core::character::GAME_DATA_TABLE;

        let path = std::env::var_os("DTNEXT_REGRESSION_PACKAGE")
            .expect("set DTNEXT_REGRESSION_PACKAGE to the CN 2.8.01 resource package");
        let package = Package::open_tables(path, &[GAME_DATA_TABLE])
            .expect("open the real gamedata_const FBO");
        assert_eq!(diagnostic_credit_limit(&package), Some(300));
    }
}
