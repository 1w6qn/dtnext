//! 商店购买、凭证兑换与潜能道具分解（客户端 2.7.71）。
//! 列表和购买共用商品目录与限定池货单。分片负责付款、收据和候选态提交。
//! GP 直接领取仅限明确零价且有限购的礼包，月卡只通过已付款订单发货。

use dtnext_rules_core::backflow::{pack_offer, PackOffer};
use dtnext_data::Package;
use dtnext_rules_core::character::{CHARACTER_TABLE as CHAR_TABLE, CHARS_CONTAINER as CHAR_CONTAINER};
use dtnext_rules_core::reward::{merge_item, ITEM_TYPE_ENUM, RewardBundle};
use dtnext_rules_core::tables::{
    ITEM_TABLE, ITEMS_CONTAINER as ITEM_CONTAINER, GACHA_TABLE, GACHA_CLASS,
};
use dtnext_rules_core::item::{is_consumable_type, Resource};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::calendar::civil_from_days;
use crate::shop::{bought_count, good_window_open, skin_exists, store_key, ShopListKind, ShopTables};
use super::shop_items::{charge_consumable, grant_rewards};
use crate::template_shop::act38side as firework_exchange;
use crate::{GrantedItem, RuleError};

mod purchase;
mod transaction;
pub use transaction::net_debits;
pub use purchase::{purchase_shop_good, ShopInputs, ShopPurchase};

/// 购买结果：`accepted = false` 表示业务拒绝且未提交状态；调用方必须返回明确错误。
#[derive(Debug, Clone, Default)]
pub struct BuyOutcome {
    pub accepted: bool,
    pub items: Vec<GrantedItem>,
    pub reward_items: Vec<Value>,
    /// 中坚甄选合同对应原生 RewardItemModel.charGet。
    pub selected_char: Option<crate::char_grant::CharGetOutcome>,
    /// `/shop/buyGachaSkinGood` 的皮肤 id（无盲盒数据时为 None）。
    pub skin_id: Option<String>,
}

impl BuyOutcome {
    pub fn require_accepted(self) -> Result<Self, RuleError> {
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
            reward_items: Vec::new(),
            selected_char: None,
            skin_id: None,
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

/// 货币来源（扣费口径）。
#[derive(Debug, Clone)]
enum Currency {
    /// 物品货币：id + 物品类型提示（类型优先从内容包 item_table 反查）。
    Item { id: String, ty: Option<String> },
    /// 信用（status.socialPoint）。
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

/// 内容包 → 物品类型名。
fn item_type_of(package: Option<&Package>, item_id: &str) -> Option<String> {
    let package = package?;
    let record = package.record(ITEM_TABLE, ITEM_CONTAINER, item_id)?;
    let ty = record.i64(ITEM_TYPE_FIELD).unwrap_or(-1);
    package.enum_name(ITEM_TYPE_ENUM, ty).map(str::to_string)
}

/// 扣费：余额不足返回 false（业务拒绝，不写存档）；足够则按同一来源扣减。
fn charge(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    currency: &Currency,
    amount: i64,
) -> Result<bool, RuleError> {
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

/// JSON 数字（整数或整值浮点）→ i64。
fn value_i64(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_f64().map(|f| f.round() as i64))
}

fn field_i64(value: &Value, key: &str) -> Option<i64> {
    value.get(key).and_then(value_i64)
}

fn field_str<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

/// 在 `goodList` / `goods` 数组中按 goodId 找商品。
fn find_good_list_good(table: &Value, list_key: &str, good_id: &str) -> Option<Value> {
    table
        .get(list_key)
        .and_then(Value::as_array)
        .and_then(|goods| {
            goods
                .iter()
                .find(|good| field_str(good, "goodId") == Some(good_id))
                .cloned()
        })
}

/// 商品条目里的 `item` 三元组（id/type/count）。
fn good_item(good: &Value) -> Option<(String, String, i64)> {
    let item = good.get("item")?;
    let id = field_str(item, "id")?.to_string();
    let ty = field_str(item, "type")?.to_string();
    let count = field_i64(item, "count").unwrap_or(1).max(0);
    Some((id, ty, count))
}

/// 正整数校验（非法 → 400，与客户端/参考实现一致）。
fn positive_count(count: i64) -> Result<i64, RuleError> {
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

/// 写购买记录 `shop.<store>.info = [{id, count}]`（累加；保留存档其它字段）。
fn record_purchase(
    state: &mut PlayerState,
    store: &str,
    good_id: &str,
    count: i64,
) -> Result<(), RuleError> {
    // 只写 info 叶子，整店写成 Raw 会阻断 progressInfo 等子路径。
    let mut node = state.get(&["shop", store]).unwrap_or_else(|| json!({}));
    if !node.is_object() {
        node = json!({});
    }
    let info = node
        .as_object_mut()
        .expect("node was forced to object")
        .entry("info".to_string())
        .or_insert_with(|| json!([]));
    if !info.is_array() {
        *info = json!([]);
    }
    let list = info.as_array_mut().expect("info was forced to array");
    let mut found = false;
    for entry in list.iter_mut() {
        if !entry.is_object() {
            continue;
        }
        if field_str(entry, "id") == Some(good_id) {
            let cur = field_i64(entry, "count").unwrap_or(0);
            entry["count"] = json!(cur + count);
            found = true;
            break;
        }
    }
    if !found {
        list.push(json!({ "id": good_id, "count": count }));
    }
    state.set_value(&["shop", store, "info"], node["info"].clone())?;
    Ok(())
}

/// GP 分档已购次数（`shop.GP[sub].info`）。
fn gp_purchase_count(state: &mut PlayerState, sub: &str, good_id: &str) -> i64 {
    let Some(node) = state.get(&["shop", "GP", sub]) else {
        return 0;
    };
    let Some(info) = node.get("info").filter(|info| info.is_array()) else {
        return 0;
    };
    let mut best = 0;
    for entry in info.as_array().into_iter().flatten() {
        if field_str(entry, "id") == Some(good_id) {
            best = best.max(field_i64(entry, "count").unwrap_or(0));
        }
    }
    best
}

/// 写 GP 分档购买记录 `shop.GP[sub].info`。
fn record_gp_purchase(state: &mut PlayerState, sub: &str, good_id: &str) -> Result<(), RuleError> {
    let mut node = state.get(&["shop", "GP", sub]).unwrap_or_else(|| json!({}));
    if !node.is_object() {
        node = json!({});
    }
    let info = node
        .as_object_mut()
        .expect("node was forced to object")
        .entry("info".to_string())
        .or_insert_with(|| json!([]));
    if !info.is_array() {
        *info = json!([]);
    }
    let list = info.as_array_mut().expect("info was forced to array");
    let mut found = false;
    for entry in list.iter_mut() {
        if !entry.is_object() {
            continue;
        }
        if field_str(entry, "id") == Some(good_id) {
            let cur = field_i64(entry, "count").unwrap_or(0);
            entry["count"] = json!(cur + 1);
            found = true;
            break;
        }
    }
    if !found {
        list.push(json!({ "id": good_id, "count": 1 }));
    }
    state.set_value(&["shop", "GP", sub, "info"], node["info"].clone())?;
    Ok(())
}

/// 在全部分档里按 goodId 找 GP 礼包：返回（礼包条目, 存档分档键）。
fn find_gp_pack(gp: &Value, good_id: &str) -> Option<(Value, String)> {
    for (sub, group) in [("weekly", "weeklyGroup"), ("monthly", "monthlyGroup")] {
        if let Some(pack) = gp
            .get(group)
            .and_then(|value| value.get("packages"))
            .and_then(|packages| packages.get(good_id))
        {
            return Some((pack.clone(), sub.to_string()));
        }
    }
    for (sub, key) in [
        ("monthlySub", "monthlySub"),
        ("level", "levelGP"),
        ("oneTime", "oneTimeGP"),
        ("choose", "chooseGroup"),
        ("backflow", "condtionTriggerGroup"),
    ] {
        let Some(list) = gp.get(key).and_then(Value::as_array) else {
            continue;
        };
        if let Some(pack) = list
            .iter()
            .find(|pack| field_str(pack, "goodId") == Some(good_id))
        {
            return Some((pack.clone(), sub.to_string()));
        }
    }
    None
}

/// GP 礼包 `items` → 奖励定义（类型缺失时按 item_table 反查）。
pub(crate) fn gp_pack_rewards(package: Option<&Package>, pack: &Value) -> Vec<RewardBundle> {
    let Some(items) = pack.get("items").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(id) = field_str(item, "id").filter(|id| !id.is_empty()) else {
            return Vec::new();
        };
        let count = field_i64(item, "count").unwrap_or(0);
        let ty = field_str(item, "type")
            .map(str::to_string)
            .or_else(|| item_type_of(package, id))
            .unwrap_or_default();
        if count <= 0 || ty.is_empty() { return Vec::new(); }
        out.push(RewardBundle::new(id, count, ty));
    }
    out
}

/// 组合包票券（GIFTPACKAGE_TKT）可兑价格档：取 `Usage` 文案里 `￥` 之后的数字。
pub(super) fn gp_ticket_price(package: &Package, ticket_id: &str) -> Option<i64> {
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

/// 按 UTC+8 的 04:00 划分结算日。
const RESET_OFFSET_SECS: i64 = 4 * 3600;

/// 月序号（年 * 100 + 月），按本地时区 04:00 重置边界计算。
fn month_index(now: i64) -> i64 {
    let days = (now + RESET_OFFSET_SECS).div_euclid(86_400);
    let (year, month, _) = civil_from_days(days);
    year * 100 + month
}

/// PRTS 采购凭证区仅月度模组数据块每月恢复 4 次兑换，Perm 和 Temp 不定期轮换。
fn reset_es_month_purchases(state: &mut PlayerState) -> Result<bool, RuleError> {
    let Some(info) = state.get(&["shop", "ES", "info"]).filter(Value::is_array) else {
        return Ok(false);
    };
    let list = info.as_array().expect("info was filtered to array");
    let kept: Vec<Value> = list
        .iter()
        .filter(|entry| {
            !entry
                .get("id")
                .and_then(Value::as_str)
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

// 同月 HS 与 CLASSIC 的阶梯编号并不同步。只认整月的显式售卖窗口，
// 不从编号推算月份，也不把常驻或随卡池轮换的商品当作月度商品。
fn covers_shop_month(good: &Value, month: i64) -> bool {
    let (Some(start), Some(end)) = (field_i64(good, "goodStartTime"), field_i64(good, "goodEndTime")) else {
        return false;
    };
    start > 0 && end >= start && end < i64::MAX - RESET_OFFSET_SECS
        && month_index(start) == month && month_index(start - 1) != month
        && month_index(end) == month && month_index(end + 1) != month
}

fn reset_voucher_month(
    state: &mut PlayerState,
    tables: &ShopTables,
    kind: ShopListKind,
    month: i64,
) -> Result<(), RuleError> {
    let store = store_key(kind);
    let table = tables.table(kind);
    let Some(goods) = table.get("goodList").and_then(Value::as_array) else {
        return Ok(());
    };
    let mut materials = Vec::new();
    for good in goods.iter().filter(|row| covers_shop_month(row, month)) {
        if let Some(key) = field_str(good, "progressGoodId").filter(|key| !key.is_empty()) {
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
            if let Some(id) = field_str(good, "goodId") {
                materials.push(id);
            }
        }
    }
    if !materials.is_empty() {
        let path = ["shop", store, "info"];
        if let Some(Value::Array(mut info)) = state.get(&path) {
            let mut changed = false;
            for row in &mut info {
                if field_str(row, "id").is_some_and(|id| materials.contains(&id))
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
) -> Result<bool, RuleError> {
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
        // 导入时只记基线。存档 lastRefreshTs 在 2025-10 时 LS 编号曾为 69，不能用阶梯编号反推月份。
        crate::ext::ext_set_i64(state, &["shop", "lsResetMonth"], month)?;
        // 隐藏基线同样是持久化变更；调用方必须提交收据，跨月才能正确识别重置。
        return Ok(true);
    }
    // 已结束的 LS 仍需购买记录展示售罄，等 refresh_ls_shop 切换期次再清空。
    if !crate::is_managed_maxed_sandbox(state)
        && !tables.low_shop_ended(now) && state.get(&["shop", "LS", "info"]).is_some() {
        state.set_value(&["shop", "LS", "info"], json!([]))?;
    }
    reset_voucher_month(state, tables, ShopListKind::High, month)?;
    reset_voucher_month(state, tables, ShopListKind::Classic, month)?;
    reset_es_month_purchases(state)?;
    crate::ext::ext_set_i64(state, &["shop", "lsResetMonth"], month)?;
    Ok(true)
}

fn buy_store_good(
    state: &mut PlayerState,
    inputs: &ShopInputs<'_>,
    now: i64,
    kind: ShopListKind,
    good_id: &str,
    count: i64,
) -> Result<BuyOutcome, RuleError> {
    let ShopInputs { package, shop: tables, gacha, voucher, .. } = *inputs;
    let count = positive_count(count)?;
    if matches!(
        kind,
        ShopListKind::Low | ShopListKind::High | ShopListKind::Classic | ShopListKind::Extra
    ) {
        refresh_monthly_shop(state, tables, now)?;
    }
    if kind == ShopListKind::Low && crate::is_managed_maxed_sandbox(state) {
        return purchase_local_green(state, tables, package, voucher, now, good_id, count);
    }
    if kind == ShopListKind::Low {
        // 先切换期次，避免旧账本误判新商品已购。
        crate::shop::refresh_ls_shop(state, tables, now)?;
    }
    if kind == ShopListKind::Social {
        crate::credit_shop::refresh_daily(state, now)?;
    }
    let generated;
    let table = if kind == ShopListKind::Social {
        generated = tables.social_list(package, state, now);
        &generated
    } else if kind == ShopListKind::Lmtgs {
        // 展示与合法兑换使用同一份已验证目录，不从寻访资料推测商品。
        generated = crate::limited_shop::list_body(tables, gacha, now);
        &generated
    } else if kind == ShopListKind::Rep {
        generated = tables.rep_list_at(now);
        &generated
    } else {
        tables.table(kind)
    };
    if kind == ShopListKind::Low {
        // 期次截止后不再售卖（官方 getLowGoodList 的 shopEndTime）。
        if tables.low_shop_ended(now) {
            return Ok(BuyOutcome::rejected());
        }
    }
    if kind == ShopListKind::High || kind == ShopListKind::Classic {
        let Some(good) = find_good_list_good(table, "goodList", good_id) else {
            return Ok(BuyOutcome::rejected());
        };
        if !good_window_open(&good, now) {
            return Ok(BuyOutcome::rejected());
        }
        if let Some(progress_good_id) = field_str(&good, "progressGoodId") {
            if !progress_good_id.is_empty() {
                if count != 1 {
                    return Err(RuleError::bad_request("阶梯商品一次只能购买一档"));
                }
                return buy_progress_tier(state, package, now, table, kind, progress_good_id);
            }
        }
        let Some((item_id, item_ty, item_count)) = good_item(&good) else {
            return Ok(BuyOutcome::rejected());
        };
        if item_ty == "CHAR_SKIN" && owns_skin(state, &item_id) {
            return Ok(BuyOutcome::rejected());
        }
        let price =
            field_i64(&good, "price").ok_or_else(|| RuleError::internal("商品缺少价格"))?;
        let avail = field_i64(&good, "availCount").unwrap_or(-1);
        let currency = match kind {
            ShopListKind::High => Currency::item("4004", Some("HGG_SHD")),
            _ => Currency::item("classic_normal_ticket", Some("CLASSIC_SHD")),
        };
        let store = store_key(kind);
        if matches!(item_ty.as_str(), "CLASSIC_FES_PICK_TIER_5" | "CLASSIC_FES_PICK_TIER_6") {
            let (Some(package), Some(gacha)) = (package, gacha) else {
                return Ok(BuyOutcome::rejected());
            };
            let Some(char_id) = chosen_festival_shop_char(
                state, package, gacha, now, &item_id, &item_ty,
            ) else {
                return Ok(BuyOutcome::rejected());
            };
            if item_count != 1 || count != 1 || exceeds_avail(state, store, good_id, count, avail) {
                return Ok(BuyOutcome::rejected());
            }
            return atomic_purchase(state, |candidate| {
                let cost = checked_product(price, count)?;
                if !charge(candidate, Some(package), now, &currency, cost)? {
                    return Ok(BuyOutcome::rejected());
                }
                record_purchase(candidate, store, good_id, count)?;
                let got = crate::char_grant::grant_festival_shop_char(
                    candidate, package, now, &char_id, kind == ShopListKind::Classic,
                )?;
                let mut outcome = BuyOutcome::accepted(vec![GrantedItem {
                    id: char_id,
                    count: 1,
                    ty: "CHAR".into(),
                }]);
                outcome.selected_char = Some(got);
                record_voucher_mission(candidate, Some(package), now, store, cost)?;
                Ok(outcome)
            });
        }
        let Some(outcome) = settle_flat_good(
            state,
            package,
            None,
            now,
            store,
            good_id,
            count,
            price,
            avail,
            &currency,
            (&item_id, &item_ty, item_count),
        )?
        else {
            return Ok(BuyOutcome::rejected());
        };
        return Ok(outcome);
    }

    let Some(good) = find_good_list_good(table, "goodList", good_id) else {
        return Ok(BuyOutcome::rejected());
    };
    if !good_window_open(&good, now) {
        return Ok(BuyOutcome::rejected());
    }
    let Some((item_id, item_ty, item_count)) = good_item(&good) else {
        return Ok(BuyOutcome::rejected());
    };
    if kind == ShopListKind::Low {
        let group_id = field_str(&good, "groupId")
            .ok_or_else(|| RuleError::internal("资质凭证商品缺少分组"))?;
        let threshold = table
            .get("groupsInfo")
            .and_then(Value::as_array)
            .and_then(|groups| {
                groups
                    .iter()
                    .find(|group| field_str(group, "groupId") == Some(group_id))
            })
            .and_then(|group| field_i64(group, "lggThreshold"))
            .ok_or_else(|| RuleError::internal("资质凭证分组缺少消费门槛"))?;
        if state.get_i64(&["shop", "LS", "lggCostTotal"]).unwrap_or(0) < threshold {
            return Ok(BuyOutcome::rejected());
        }
    }
    let store = store_key(kind);
    let avail = field_i64(&good, "availCount").unwrap_or(-1);
    let (currency, price) = match kind {
        ShopListKind::Low => (
            Currency::item("4005", Some("LGG_SHD")),
            field_i64(&good, "price").unwrap_or(0),
        ),
        ShopListKind::Extra => (
            Currency::item("4006", Some("MATERIAL")),
            field_i64(&good, "price").unwrap_or(0),
        ),
        ShopListKind::Epgs => (
            Currency::item("EPGS_COIN", None),
            field_i64(&good, "price").unwrap_or(0),
        ),
        ShopListKind::Rep => (
            Currency::item("REP_COIN", None),
            field_i64(&good, "price").unwrap_or(0),
        ),
        ShopListKind::Lmtgs => {
            let Some(price) = good.get("price") else {
                return Ok(BuyOutcome::rejected());
            };
            let Some(price_id) = field_str(price, "id") else {
                return Ok(BuyOutcome::rejected());
            };
            let price_ty = field_str(price, "type");
            let price_count = field_i64(price, "count").unwrap_or(0);
            (Currency::item(price_id, price_ty), price_count)
        }
        ShopListKind::Social => (
            Currency::SocialPoint,
            field_i64(&good, "price").unwrap_or(0),
        ),
        _ => {
            return Err(RuleError::bad_request(format!(
                "商店种类不支持购买：{kind:?}"
            )));
        }
    };
    let Some(outcome) = settle_flat_good(
        state,
        package,
        voucher.filter(|_| kind == ShopListKind::Low),
        now,
        store,
        good_id,
        count,
        price,
        avail,
        &currency,
        (&item_id, &item_ty, item_count),
    )?
    else {
        return Ok(BuyOutcome::rejected());
    };
    if kind == ShopListKind::Low {
        let previous = state.get_i64(&["shop", "LS", "lggCostTotal"]).unwrap_or(0);
        let total = previous
            .checked_add(checked_product(price, count)?)
            .filter(|value| *value <= i64::from(i32::MAX))
            .ok_or_else(|| RuleError::internal("资质凭证累计消费超出 Int32"))?;
        state.set_i64(&["shop", "LS", "lggCostTotal"], total)?;
        if let Some(group) =
            table
                .get("groupsInfo")
                .and_then(Value::as_array)
                .and_then(|groups| {
                    groups
                        .iter()
                        .filter(|group| {
                            field_i64(group, "lggThreshold")
                                .is_some_and(|threshold| threshold <= total)
                        })
                        .max_by_key(|group| field_i64(group, "lggThreshold").unwrap_or(0))
                })
        {
            if let Some(id) = field_str(group, "groupId") {
                state.set_value(&["shop", "LS", "curGroupId"], json!(id))?;
            }
        }
    }
    if kind == ShopListKind::Social {
        apply_social_extras(
            state,
            &good,
            &item_id,
            &item_ty,
            count,
            price.saturating_mul(count),
            now,
        )?;
    }
    if let (ShopListKind::Social, Some(pkg)) = (kind, package) {
        dtnext_rules_core::mission::on_shop_purchase(state, pkg, now, store, price.saturating_mul(count))?;
    }
    Ok(outcome)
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
    let mut matches = package
        .keys(GACHA_TABLE, RELATE)?
        .into_iter()
        .filter(|id| {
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
/// Mixed goods and festival contracts use their existing settlement paths.
fn grant_single_shop_reward(
    state: &mut PlayerState,
    package: Option<&Package>,
    voucher: Option<&crate::VoucherTable>,
    now: i64,
    reward: RewardBundle,
) -> Result<BuyOutcome, RuleError> {
    if reward.item_type != "CHAR" {
        return Ok(BuyOutcome::accepted(super::shop_items::grant_rewards_with_voucher(
            state, package, voucher, now, &[reward],
        )?));
    }
    let package = package.ok_or_else(|| RuleError::internal("missing shop character content"))?;
    if !(1..=8).contains(&reward.count)
        || package.record(CHAR_TABLE, CHAR_CONTAINER, &reward.id).is_none()
    {
        return Err(RuleError::internal("invalid shop character reward"));
    }
    let expected = reward.count as usize;
    let granted = crate::grant::grant_rewards_with_chars(state, package, now, &[reward])?;
    if granted.reward_items.len() != expected {
        return Err(RuleError::internal("incomplete shop character reward"));
    }
    let mut outcome = BuyOutcome::accepted(granted.items);
    outcome.reward_items = granted.reward_items;
    Ok(outcome)
}

fn purchase_local_green(
    state: &mut PlayerState, tables: &ShopTables, package: Option<&Package>,
    voucher: Option<&crate::VoucherTable>, now: i64, good_id: &str, count: i64,
) -> Result<BuyOutcome, RuleError> {
    use crate::shop::local_green;
    let Some(package) = package else { return Ok(BuyOutcome::rejected()); };
    let table = tables.local_green_list(now);
    let Some(good) = find_good_list_good(&table, "goodList", good_id) else {
        return Ok(BuyOutcome::rejected());
    };
    let Some((item_id, item_ty, unit_count)) = good_item(&good) else {
        return Ok(BuyOutcome::rejected());
    };
    let price = checked_product(field_i64(&good, "price").unwrap_or(-1), count)?;
    let qty = checked_product(unit_count, count)?;
    let max = field_i64(&good, "availCount").unwrap_or(0);
    if qty <= 0 || qty > i64::from(i32::MAX) || count > max {
        return Ok(BuyOutcome::rejected());
    }
    let ledger = local_green::ledger(state, now);
    let Some(mut info) = ledger["info"].as_array().cloned() else {
        return Ok(BuyOutcome::rejected());
    };
    let row = info.iter().position(|entry| field_str(entry, "id") == Some(good_id));
    let bought = row.and_then(|i| field_i64(&info[i], "count")).unwrap_or(0);
    let Some(after) = bought.checked_add(count).filter(|value| bought >= 0 && *value <= max) else {
        return Ok(BuyOutcome::rejected());
    };
    let total = ledger["lggCostTotal"].as_i64().unwrap_or(0).checked_add(price)
        .filter(|value| *value <= i64::from(i32::MAX))
        .ok_or_else(|| RuleError::internal("Local green shelf spending overflow"))?;
    let entry = json!({"id":good_id,"count":after});
    if let Some(i) = row { info[i] = entry; } else { info.push(entry); }
    let id = local_green::ledger_id(now);
    atomic_purchase(state, |candidate| {
        if !charge(candidate, Some(package), now, &Currency::item("4005", Some("LGG_SHD")), price)? {
            return Ok(BuyOutcome::rejected());
        }
        let outcome = grant_single_shop_reward(candidate, Some(package), voucher, now,
            RewardBundle::new(item_id, qty, item_ty))?;
        candidate.set_value(&["dnExt","shop","localGreen",&id], json!({"info":info,"lggCostTotal":total}))?;
        Ok(outcome)
    })
}

#[allow(clippy::too_many_arguments)]
fn settle_flat_good(
    state: &mut PlayerState,
    package: Option<&Package>,
    voucher: Option<&crate::VoucherTable>,
    now: i64,
    store: &str,
    good_id: &str,
    count: i64,
    unit_price: i64,
    avail: i64,
    currency: &Currency,
    item: (&str, &str, i64),
) -> Result<Option<BuyOutcome>, RuleError> {
    if exceeds_avail(state, store, good_id, count, avail) {
        return Ok(None);
    }
    let total = checked_product(unit_price, count)?;
    let qty = checked_product(item.2, count)?;
    if qty <= 0 || qty > i64::from(i32::MAX) {
        return Err(RuleError::internal("商品奖励数量无效或超出 Int32"));
    }
    let outcome = atomic_purchase(state, |candidate| {
        if !charge(candidate, package, now, currency, total)? {
            return Ok(BuyOutcome::rejected());
        }
        record_purchase(candidate, store, good_id, count)?;
        let (item_id, item_ty, _) = item;
        let outcome = grant_single_shop_reward(
            candidate, package, voucher, now, RewardBundle::new(item_id, qty, item_ty),
        )?;
        record_voucher_mission(candidate, package, now, store, total)?;
        Ok(outcome)
    })?;
    Ok(outcome.accepted.then_some(outcome))
}

// 普通商品、阶梯和自选合同均在实际扣费且发货成功后计一次，不按购买份数计。
fn record_voucher_mission(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    store: &str,
    cost: i64,
) -> Result<(), RuleError> {
    if let Some(pkg) = package.filter(|_| cost > 0) {
        if matches!(store, "LS" | "HS" | "ES") {
            dtnext_rules_core::mission::on_shop_purchase(state, pkg, now, store, 0)?;
        }
        crate::mission::on_newcomer_voucher_exchange(state, pkg, now, store)?;
    }
    Ok(())
}

/// 信用商店附加写档：累计信用消费（干员解锁进度数据源）+ 干员合同购买数 + curShopId。
fn apply_social_extras(
    state: &mut PlayerState,
    good: &Value,
    item_id: &str,
    item_ty: &str,
    count: i64,
    price: i64,
    now: i64,
) -> Result<(), RuleError> {
    let node = state.get(&["shop", "SOCIAL"]).unwrap_or_else(|| json!({}));
    let map = node.as_object().cloned().unwrap_or_default();
    let cost = map.get("costSocialPoint").and_then(value_i64).unwrap_or(0);
    state.set_value(
        &["shop", "SOCIAL", "costSocialPoint"],
        json!(cost.saturating_add(price)),
    )?;
    if item_ty == "CHAR" {
        let mut purchases = map
            .get("charPurchase")
            .and_then(Value::as_object)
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
    let shop_id = match field_str(good, "curShopId").filter(|value| !value.is_empty()) {
        Some(value) => value.to_string(),
        None => crate::credit_shop::social_prefix(now),
    };
    state.set_value(&["shop", "SOCIAL", "curShopId"], json!(shop_id))?;
    Ok(())
}
/// 高级/通用凭证区的进度商品：一次推进一档（count 固定 1 档）。
fn buy_progress_tier(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    table: &Value,
    kind: ShopListKind,
    progress_good_id: &str,
) -> Result<BuyOutcome, RuleError> {
    let store = store_key(kind);
    let Some(tiers) = table
        .get("progressGoodList")
        .and_then(|list| list.get(progress_good_id))
        .and_then(Value::as_array)
    else {
        return Ok(BuyOutcome::rejected());
    };
    let mut progress = state
        .get(&["shop", store, "progressInfo"])
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    let entry = progress
        .get(progress_good_id)
        .cloned()
        .unwrap_or_else(|| json!({}));
    let mut order = entry.get("order").and_then(value_i64).unwrap_or(1).max(1);
    let bought_times = entry.get("count").and_then(value_i64).unwrap_or(0);
    let erato = progress_good_id == firework_exchange::ERATO_CERT_PROGRESS
        && tiers
            .first()
            .and_then(good_item)
            .is_some_and(|(id, ty, _)| id == firework_exchange::ERATO && ty == "CHAR");
    if erato {
        order = order.max(firework_exchange::erato_order(state));
    }
    let Some(tier) = tiers.get((order - 1) as usize) else {
        return Ok(BuyOutcome::rejected());
    };
    let Some((item_id, item_ty, item_count)) = good_item(tier) else {
        return Ok(BuyOutcome::rejected());
    };
    // count 记录完成整条阶梯的次数；最后一档买完不能再买。
    if bought_times > 0 {
        return Ok(BuyOutcome::rejected());
    }
    let price = field_i64(tier, "price").ok_or_else(|| RuleError::internal("阶梯商品缺少价格"))?;
    let currency = match kind {
        ShopListKind::High => Currency::item("4004", Some("HGG_SHD")),
        _ => Currency::item("classic_normal_ticket", Some("CLASSIC_SHD")),
    };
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
                candidate, package, None, now, RewardBundle::new(item_id, item_count, item_ty),
            )?
        } else {
            BuyOutcome::accepted(Vec::new())
        };
        if erato {
            firework_exchange::refresh_firework_exchange(candidate)?;
        }
        record_voucher_mission(candidate, package, now, store, price)?;
        Ok(outcome)
    })
}

/// 源石充值只在分片已确认支付或允许开发直购时发货。
pub(super) fn buy_cash_good(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    tables: &ShopTables,
    good_id: &str,
    free_cash: bool,
) -> Result<BuyOutcome, RuleError> {
    if !free_cash {
        return Ok(BuyOutcome::rejected());
    }
    let table = tables.table(ShopListKind::Cash);
    let Some(list) = table.get("goodList").and_then(Value::as_array) else {
        return Ok(BuyOutcome::rejected());
    };
    let good = list
        .iter()
        .find(|good| field_str(good, "goodId") == Some(good_id))
        .or_else(|| {
            list.iter().find(|good| {
                field_str(good, "goodId").is_some_and(|id| strip_revision_suffix(id) == good_id)
            })
        });
    let Some(good) = good else {
        return Ok(BuyOutcome::rejected());
    };
    // 历史订单可能引用加载时已剔除的测试礼包，发货前复核。
    if !crate::shop::cash_good_sellable(good) {
        return Ok(BuyOutcome::rejected());
    }
    let Some(raw_id) = field_str(good, "goodId") else {
        return Ok(BuyOutcome::rejected());
    };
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

/// 去掉 `_r<版本>` 后缀（现金商品记账键用产品规范 id）。
pub fn strip_revision_suffix(good_id: &str) -> &str {
    let Some(pos) = good_id.rfind("_r") else {
        return good_id;
    };
    let tail = &good_id[pos + 2..];
    if !tail.is_empty() && tail.chars().all(|ch| ch.is_ascii_digit()) {
        return &good_id[..pos];
    }
    good_id
}

/// 存档里某商店是否已购过某 goodId。
fn purchased_contains(state: &mut PlayerState, store: &str, good_id: &str) -> bool {
    let Some(info) = state.get(&["shop", store, "info"]).filter(Value::is_array) else {
        return false;
    };
    info.as_array()
        .into_iter()
        .flatten()
        .any(|entry| field_str(entry, "id") == Some(good_id))
}

/// 家具币与源石均须使用客户端明确选择的计价方式，零价表示该方式不可用。
fn furniture_price(good: &Value, cost_type: Option<&str>) -> Result<(Currency, i64), RuleError> {
    let (currency, key) = match cost_type {
        Some("COIN_FURN") => (Currency::item(FURNI_COIN, Some("MATERIAL")), "priceCoin"),
        Some("DIAMOND") => (Currency::item(DIAMOND, Some("DIAMOND")), "priceDia"),
        _ => {
            return Err(RuleError::bad_request(
                "家具支付方式必须为 COIN_FURN 或 DIAMOND",
            ))
        }
    };
    let price = field_i64(good, key)
        .filter(|price| *price > 0)
        .ok_or_else(|| RuleError::bad_request("商品不支持该支付方式"))?;
    Ok((currency, price))
}

/// 家具商店单件购买，校验完整商品后再扣费发货。
fn buy_furni_good(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    tables: &ShopTables,
    good_id: &str,
    buy_count: i64,
    cost_type: Option<&str>,
) -> Result<BuyOutcome, RuleError> {
    let buy_count = positive_count(buy_count)?;
    let Some(good) = find_good_list_good(tables.table(ShopListKind::Furni), "goods", good_id)
    else {
        return Ok(BuyOutcome::rejected());
    };
    if !good_window_open(&good, now) {
        return Ok(BuyOutcome::rejected());
    }
    let furni_id = field_str(&good, "furniId")
        .filter(|id| !id.is_empty())
        .ok_or_else(|| RuleError::internal("家具商品缺少家具定义"))?;
    let (currency, price) = furniture_price(&good, cost_type)?;
    let Some(outcome) = settle_flat_good(
        state,
        package,
        None,
        now,
        "FURNI",
        good_id,
        buy_count,
        price,
        field_i64(&good, "count").unwrap_or(-1),
        &currency,
        (furni_id, "FURN", 1),
    )?
    else {
        return Ok(BuyOutcome::rejected());
    };
    Ok(outcome)
}

/// 家具组购买：同一商品先聚合；组归属、窗口、限购与整单余额全部满足后结算。
fn buy_furni_group(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    tables: &ShopTables,
    group_id: Option<&str>,
    goods: &Value,
    cost_type: Option<&str>,
) -> Result<BuyOutcome, RuleError> {
    let Some(goods) = goods.as_array().filter(|goods| !goods.is_empty()) else {
        return Ok(BuyOutcome::rejected());
    };
    let table = tables.table(ShopListKind::Furni);
    let Some(group) = table
        .get("groups")
        .and_then(Value::as_array)
        .and_then(|groups| {
            groups.iter().find(|group| {
                field_str(group, "packageId") == group_id.filter(|id| !id.is_empty())
            })
        })
    else {
        return Ok(BuyOutcome::rejected());
    };
    if !good_window_open(group, now) {
        return Ok(BuyOutcome::rejected());
    }
    let Some(members) = group.get("goodList").and_then(Value::as_array) else {
        return Ok(BuyOutcome::rejected());
    };
    let mut counts = std::collections::BTreeMap::<String, i64>::new();
    for entry in goods {
        let id = field_str(entry, "id")
            .filter(|id| !id.is_empty())
            .ok_or_else(|| RuleError::bad_request("家具商品编号无效"))?;
        if !members
            .iter()
            .any(|member| field_str(member, "goodId") == Some(id))
        {
            return Ok(BuyOutcome::rejected());
        }
        let count = positive_count(field_i64(entry, "count").unwrap_or(0))?;
        let total = counts
            .get(id)
            .copied()
            .unwrap_or(0)
            .checked_add(count)
            .ok_or_else(|| RuleError::bad_request("家具数量溢出"))?;
        positive_count(total)?;
        counts.insert(id.to_string(), total);
    }
    let mut plan = Vec::new();
    let mut total = 0i64;
    let mut currency = None;
    for (id, count) in counts {
        let Some(good) = find_good_list_good(table, "goods", &id) else {
            return Ok(BuyOutcome::rejected());
        };
        if !good_window_open(&good, now)
            || exceeds_avail(
                state,
                "FURNI",
                &id,
                count,
                field_i64(&good, "count").unwrap_or(-1),
            )
        {
            return Ok(BuyOutcome::rejected());
        }
        let furni = field_str(&good, "furniId")
            .filter(|id| !id.is_empty())
            .ok_or_else(|| RuleError::internal("家具商品缺少家具定义"))?
            .to_string();
        let (pay, price) = furniture_price(&good, cost_type)?;
        currency = Some(pay);
        total = total
            .checked_add(checked_product(price, count)?)
            .ok_or_else(|| RuleError::bad_request("家具购买总额溢出"))?;
        plan.push((id, furni, count));
    }
    if !charge(
        state,
        package,
        now,
        &currency.expect("nonempty goods"),
        total,
    )? {
        return Ok(BuyOutcome::rejected());
    }
    let mut items = Vec::new();
    for (id, furni, count) in plan {
        record_purchase(state, "FURNI", &id, count)?;
        for item in grant_rewards(
            state,
            package,
            now,
            &[RewardBundle::new(furni, count, "FURN")],
        )? {
            merge_item(&mut items, item);
        }
    }
    Ok(BuyOutcome::accepted(items))
}

/// 皮肤商店购买：仅接受在售目录商品，使用配置价格，不为目录外皮肤编造售价。
fn buy_skin_good(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    tables: &ShopTables,
    good_id: &str,
) -> Result<BuyOutcome, RuleError> {
    let table = tables.table(ShopListKind::Skin);
    let Some(good) = find_good_list_good(table, "goodList", good_id) else {
        return Ok(BuyOutcome::rejected());
    };
    if !good_window_open(&good, now) || field_str(&good, "currencyUnit") != Some("DIAMOND") {
        return Ok(BuyOutcome::rejected());
    }
    let Some(skin_id) = field_str(&good, "skinId").map(str::to_string) else {
        return Ok(BuyOutcome::rejected());
    };
    let price =
        field_i64(&good, "price").ok_or_else(|| RuleError::internal("皮肤商品缺少价格"))?;
    if price <= 0 {
        return Err(RuleError::internal("皮肤商品价格无效"));
    }
    if !skin_exists(package, &skin_id) {
        return Ok(BuyOutcome::rejected());
    }
    if owns_skin(state, &skin_id) {
        return Ok(BuyOutcome::rejected());
    }
    let currency = Currency::item(DIAMOND, Some("DIAMOND"));
    if !charge(state, package, now, &currency, price)? {
        return Ok(BuyOutcome::rejected());
    }
    record_purchase(state, "SKIN", good_id, 1)?;
    let items = grant_rewards(
        state,
        package,
        now,
        &[RewardBundle::new(skin_id, 1, "CHAR_SKIN")],
    )?;
    Ok(BuyOutcome::accepted(items))
}

pub const REVIEW_SKIN_VOUCHER: &str = "voucher_skin_2";

/// 最新已生效的罗德岛风尚回顾，不使用普通商店的 isRedeem 白名单。
pub fn review_skin_voucher_detail(
    package: Option<&Package>, tables: &ShopTables, now: i64,
) -> Option<Value> {
    let rows = tables.table(ShopListKind::Skin).get("reviewVoucherPeriods")?.as_array()?;
    let package = package?;
    if item_type_of(Some(package), REVIEW_SKIN_VOUCHER).as_deref() != Some("VOUCHER_SKIN_V2") {
        return None;
    }
    let row = rows.iter().filter(|row| {
        row["startTs"].as_i64().is_some_and(|start| start > 0 && start <= now)
    }).max_by_key(|row| row["startTs"].as_i64())?;
    let items = row["skinIds"].as_array()?;
    let mut unique = std::collections::BTreeSet::new();
    if items.is_empty() || items.len() > 512 {
        return None;
    }
    let mut grants = Vec::new();
    for item in items {
        let id = item.as_str().filter(|id| !id.is_empty())?;
        if !skin_exists(Some(package), id) || !unique.insert(id) {
            return None;
        }
        grants.push(json!({"id":id,"count":1,"type":"CHAR_SKIN"}));
    }
    Some(json!({
        "voucherType":"SKIN_VOUCHER", "pickNum":1, "voucherBgDec":"",
        "extraDataDic":{}, "itemList":grants,
        "validTimeInfo":{"startTs":-1,"endTs":-1},
        "voucherDescDetail":row["description"].as_str().unwrap_or("")
    }))
}

pub fn redeem_review_skin(
    state: &mut PlayerState, package: Option<&Package>, tables: &ShopTables, now: i64,
    skin_id: &str, inst_id: Option<i64>,
) -> Result<BuyOutcome, RuleError> {
    atomic_purchase(state, |state| {
        let permitted = review_skin_voucher_detail(package, tables, now)
            .and_then(|value| value["itemList"].as_array().cloned())
            .is_some_and(|items| items.iter().any(|item| item["id"].as_str() == Some(skin_id)));
        if !permitted || inst_id.is_none() || owns_skin(state, skin_id) {
            return Ok(BuyOutcome::rejected());
        }
        if !charge_consumable(state, now, REVIEW_SKIN_VOUCHER, inst_id, 1)? {
            return Ok(BuyOutcome::rejected());
        }
        let items = grant_rewards(state, package, now, &[RewardBundle::new(skin_id, 1, "CHAR_SKIN")])?;
        if items.is_empty() {
            return Ok(BuyOutcome::rejected());
        }
        Ok(BuyOutcome::accepted(items))
    })
}

pub(super) fn owns_skin(state: &mut PlayerState, id: &str) -> bool {
    state.get_i64(&["skin", "characterSkins", id]).unwrap_or(0) > 0
}

fn blindbox_options<'a>(package: &Package, row: &'a Value) -> Option<Vec<(&'a str, u64)>> {
    let skins = row.pointer("/gachaItemInfo/skins")?.as_array()?;
    let weights = row["weights"].as_object()?;
    let size = skins.len();
    if skins.is_empty() || size > 512 || size != weights.len() {
        return None;
    }
    let mut ids = std::collections::BTreeSet::new();
    let mut options = Vec::with_capacity(size);
    for skin in skins {
        let id = skin["skinId"].as_str().filter(|id| !id.is_empty())?;
        if !ids.insert(id) || !skin_exists(Some(package), id) {
            return None;
        }
        let weight = weights.get(id)?.as_u64().filter(|n| (1..=1_000_000_000).contains(n))?;
        options.push((id, weight));
    }
    Some(options)
}

pub(crate) fn blindbox_open(package: Option<&Package>, row: &Value, now: i64) -> bool {
    let Some(package) = package else { return false; };
    matches!((row["startDateTime"].as_i64(), row["endDateTime"].as_i64()),
        (Some(start), Some(end)) if start > 0 && start <= now && now <= end && start < end)
        && row["goodId"].as_str().is_some_and(|id| !id.is_empty())
        && row["currencyUnit"].as_str() == Some("DIAMOND_SHD")
        && row["price"].as_i64().is_some_and(|n| (1..=i64::from(i32::MAX)).contains(&n))
        && row["count"].as_i64().is_some_and(|n| (1..=100).contains(&n))
        && row.pointer("/gachaItemInfo/chooseSkinVoucherId").and_then(Value::as_str) == Some(REVIEW_SKIN_VOUCHER)
        && blindbox_options(package, row).is_some()
}

fn buy_gacha_skin_good(
    state: &mut PlayerState, package: Option<&Package>, tables: &ShopTables,
    now: i64, good_id: &str, seed: u64,
) -> Result<BuyOutcome, RuleError> {
    let Some(package) = package else { return Ok(BuyOutcome::rejected()); };
    let mut rows = tables.table(ShopListKind::Skin).get("gachaGoodList")
        .and_then(Value::as_array).into_iter().flatten()
        .filter(|row| row["goodId"].as_str() == Some(good_id));
    let Some(row) = rows.next().filter(|row| rows.next().is_none() && blindbox_open(Some(package), row, now))
    else {
        return Ok(BuyOutcome::rejected());
    };
    let cap = row["count"].as_i64().unwrap_or_default();
    if exceeds_avail(state, "SKIN", good_id, 1, cap)
        || review_skin_voucher_detail(Some(package), tables, now).is_none()
    {
        return Ok(BuyOutcome::rejected());
    }
    let pool = blindbox_options(package, row).expect("validated blindbox");
    let eligible: Vec<_> = pool.into_iter().filter(|(id, _)| !owns_skin(state, id)).collect();
    let (skin_id, reward) = if eligible.is_empty() {
        (None, RewardBundle::new(REVIEW_SKIN_VOUCHER, 1, "VOUCHER_SKIN_V2"))
    } else {
        let total: u64 = eligible.iter().map(|item| item.1).sum();
        let mut draw = crate::random::splitmix64(seed) % total;
        let id = eligible.into_iter().find_map(|(id, weight)| {
            if draw < weight { Some(id) } else { draw -= weight; None }
        }).expect("positive blindbox weights");
        (Some(id.to_owned()), RewardBundle::new(id, 1, "CHAR_SKIN"))
    };
    if !charge(state, Some(package), now, &Currency::item("4003", Some("DIAMOND_SHD")),
        row["price"].as_i64().unwrap_or_default())? {
        return Ok(BuyOutcome::rejected());
    }
    let items = grant_rewards(state, Some(package), now, &[reward])?;
    if items.is_empty() {
        return Ok(BuyOutcome::rejected());
    }
    record_purchase(state, "SKIN", good_id, 1)?;
    Ok(BuyOutcome { accepted: true, items, reward_items: Vec::new(), selected_char: None, skin_id })
}

/// 仅显式零价、有限购的非月卡礼包可免收据领取。
pub fn gp_good_is_free(tables: &ShopTables, good_id: &str) -> bool {
    find_gp_pack(tables.table(ShopListKind::Gp), good_id)
        .is_some_and(|(pack, sub)| sub != "monthlySub" && is_free_gp(&pack))
}

pub(super) fn is_free_gp(pack: &Value) -> bool {
    pack.get("price").and_then(Value::as_i64) == Some(0)
        && field_i64(pack, "availCount").is_some_and(|count| count > 0)
}

pub(super) fn buy_gp_good(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    tables: &ShopTables,
    good_id: &str,
    paid_or_developer: bool,
) -> Result<BuyOutcome, RuleError> {
    crate::shop::refresh_gp_shop(state, tables, now)?;
    let gp = tables.table(ShopListKind::Gp);
    let Some((pack, sub)) = find_gp_pack(gp, good_id) else {
        return Ok(BuyOutcome::rejected());
    };
    // 月卡（monthlySub）只随列表下发展示，官方出售走充值通道，不提供购买入口。
    if sub == "monthlySub" || (!paid_or_developer && !is_free_gp(&pack)) {
        return Ok(BuyOutcome::rejected());
    }
    if !tables.gp_pack_sellable(package, state, now, good_id, &pack, &sub) {
        return Ok(BuyOutcome::rejected());
    }
    if sub == "backflow" {
        let Some(package) = package else { return Ok(BuyOutcome::rejected()); };
        let Some(offer) = pack_offer(state, package, now, good_id) else {
            return Ok(BuyOutcome::rejected());
        };
        let mut items = match offer {
            PackOffer::Progress { .. } => Vec::new(),
            PackOffer::Once { .. } => {
                let rewards = gp_pack_rewards(Some(package), &pack);
                if rewards.is_empty() { return Ok(BuyOutcome::rejected()); }
                crate::grant::grant_activity_rewards(state, package, now, "backflow", &rewards, None)?
            }
        };
        let Some(reward) = crate::backflow::mark_pack_purchased(state, package, now, good_id)? else {
            return Ok(BuyOutcome::rejected());
        };
        dtnext_rules_core::reward::merge_items(&mut items, reward.items);
        return Ok(BuyOutcome::accepted(items));
    }
    let avail = field_i64(&pack, "availCount").unwrap_or(0);
    if avail > 0 && gp_purchase_count(state, &sub, good_id) + 1 > avail {
        return Ok(BuyOutcome::rejected());
    }
    let rewards = gp_pack_rewards(package, &pack);
    if rewards.is_empty() {
        return Ok(BuyOutcome::rejected());
    }
    if avail > 0 {
        record_gp_purchase(state, &sub, good_id)?;
    }
    let items = grant_rewards(state, package, now, &rewards)?;
    Ok(BuyOutcome::accepted(items))
}

/// 用组合包票券（GIFTPACKAGE_TKT）兑换 GP 礼包：券价格档必须与礼包 `price` 相等；
/// 月卡（monthlySub）仅供列表展示，不提供购买入口。
fn buy_gp_good_with_ticket(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    tables: &ShopTables,
    good_id: &str,
    ticket_id: &str,
) -> Result<BuyOutcome, RuleError> {
    crate::shop::refresh_gp_shop(state, tables, now)?;
    let Some(package) = package else {
        return Err(RuleError::internal("内容包未加载，无法校验组合包票券"));
    };
    let gp = tables.table(ShopListKind::Gp);
    let Some((pack, sub)) = find_gp_pack(gp, good_id) else {
        return Ok(BuyOutcome::rejected());
    };
    if matches!(sub.as_str(), "monthlySub" | "backflow") {
        return Ok(BuyOutcome::rejected());
    }
    if !tables.gp_pack_sellable(Some(package), state, now, good_id, &pack, &sub) {
        return Ok(BuyOutcome::rejected());
    }
    let Some(pack_price) = field_i64(&pack, "price") else {
        return Ok(BuyOutcome::rejected());
    };
    let Some(ticket_price) = gp_ticket_price(package, ticket_id) else {
        return Ok(BuyOutcome::rejected());
    };
    if ticket_price != pack_price {
        return Ok(BuyOutcome::rejected());
    }
    let avail = field_i64(&pack, "availCount").unwrap_or(0);
    if avail > 0 && gp_purchase_count(state, &sub, good_id) + 1 > avail {
        return Ok(BuyOutcome::rejected());
    }
    let rewards = gp_pack_rewards(Some(package), &pack);
    if rewards.is_empty() {
        return Ok(BuyOutcome::rejected());
    }
    let ticket_ty = item_type_of(Some(package), ticket_id);
    let currency = Currency::Item {
        id: ticket_id.to_string(),
        ty: ticket_ty,
    };
    if !charge(state, Some(package), now, &currency, 1)? {
        return Ok(BuyOutcome::rejected());
    }
    if avail > 0 {
        record_gp_purchase(state, &sub, good_id)?;
    }
    let items = grant_rewards(state, Some(package), now, &rewards)?;
    Ok(BuyOutcome::accepted(items))
}

/// 按干员稀有度将潜能道具分解为凭证。
pub fn decompose_potential_item(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    classic: bool,
    char_inst_ids: &[String],
) -> Result<BuyOutcome, RuleError> {
    atomic_purchase(state, |state| {
        let Some(converters) = potential_converters(package, classic) else {
            return Ok(BuyOutcome::rejected());
        };
        if char_inst_ids.is_empty() {
            return Err(RuleError::bad_request("未指定要分解的干员信物"));
        }
        let mut seen: Vec<String> = Vec::new();
        let mut costs: Vec<(String, i64)> = Vec::new();
        let mut rewards: Vec<RewardBundle> = Vec::new();
        for inst_id in char_inst_ids {
            let Some(char_id) = state.get_str(&["troop", "chars", inst_id.as_str(), "charId"])
            else {
                return Err(RuleError::bad_request("干员实例不存在"));
            };
            let Some(char) = package.record(CHAR_TABLE, CHAR_CONTAINER, &char_id) else {
                continue;
            };
            let max_potential = char
                .i64("MaxPotentialLevel")
                .filter(|maximum| *maximum > 0)
                .ok_or_else(|| RuleError::internal("干员潜能配置缺失"))?;
            if state
                .get_i64(&["troop", "chars", inst_id.as_str(), "potentialRank"])
                .unwrap_or(0)
                < max_potential
            {
                return Err(RuleError::bad_request("只能兑换满潜能干员多余的信物"));
            }
            let rarity = char.i64("Rarity").unwrap_or(0); // 一星的 FlatBuffers 默认槽位可缺省。
            let field = if classic {
                "ClassicPotentialItemId"
            } else {
                "PotentialItemId"
            };
            let Some(potential_item_id) = char.str(field) else {
                continue;
            };
            if potential_item_id.is_empty() || seen.iter().any(|known| known == potential_item_id) {
                continue;
            }
            seen.push(potential_item_id.to_string());
            let count = state.inventory_count(potential_item_id);
            if count <= 0 || count > i64::from(i32::MAX) {
                continue;
            }
            let Some((conv_id, conv_count)) = converters.get(&rarity) else {
                continue;
            };
            costs.push((potential_item_id.to_string(), count));
            rewards.push(RewardBundle::new(
                conv_id,
                checked_product(*conv_count, count)?,
                item_type_of(Some(package), conv_id).unwrap_or_default(),
            ));
        }
        if costs.is_empty() {
            return Ok(BuyOutcome::accepted(Vec::new()));
        }
        for (item_id, count) in &costs {
            Resource::Inventory(item_id).debit(state, Some((package, now)), item_id, *count)?;
        }
        let items = grant_rewards(state, Some(package), now, &rewards)?;
        Ok(BuyOutcome::accepted(items))
    })
}

/// 潜能道具转换表（`gacha_table.{Potential,ClassicPotential}MaterialConverter.Items`，按稀有度索引）。
fn potential_converters(
    package: &Package,
    classic: bool,
) -> Option<std::collections::BTreeMap<i64, (String, i64)>> {
    let root = package.root_record(GACHA_TABLE, GACHA_CLASS)?;
    let field = if classic {
        "ClassicPotentialMaterialConverter"
    } else {
        "PotentialMaterialConverter"
    };
    let list = root.table(field)?.list("Items")?;
    let mut out = std::collections::BTreeMap::new();
    for index in 0..list.len() {
        let entry = list.table(index)?;
        let rarity = entry.i64("Key").unwrap_or(0); // FlatBuffers 默认 Key=0 可不存槽位。
        let bundle = entry.table("Value")?;
        let id = bundle.str("Id")?.to_string();
        let count = bundle.i64("Count").unwrap_or(1);
        if out.insert(rarity, (id, count)).is_some() {
            return None;
        }
    }
    Some(out)
}

/// 普通皮肤券兑换：在售、isRedeem、未拥有、券类型与指定有效实例均须匹配。
pub fn use_voucher_skin(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    tables: &ShopTables,
    good_id: &str,
    skin_id_hint: Option<&str>,
    item_id_hint: Option<&str>,
    inst_id: Option<i64>,
) -> Result<BuyOutcome, RuleError> {
    if item_id_hint == Some(REVIEW_SKIN_VOUCHER) {
        return match skin_id_hint {
            Some(id) if good_id == id || good_id.strip_prefix("SS_") == Some(id) =>
                redeem_review_skin(state, package, tables, now, id, inst_id),
            _ => Ok(BuyOutcome::rejected()),
        };
    }
    atomic_purchase(state, |state| {
        if inst_id.is_none()
            || skin_id_hint.is_none_or(str::is_empty)
            || item_id_hint.is_none_or(str::is_empty)
        {
            return Err(RuleError::bad_request(
                "皮肤兑换必须指定物品、皮肤与有效实例编号",
            ));
        }

        let table = tables.table(ShopListKind::Skin);
        let Some(good) = find_good_list_good(table, "goodList", good_id) else {
            return Ok(BuyOutcome::rejected());
        };
        if !good_window_open(&good, now) {
            return Ok(BuyOutcome::rejected());
        }
        let redeem = good
            .get("isRedeem")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !redeem {
            return Ok(BuyOutcome::rejected());
        }
        let Some(currency_unit) = field_str(&good, "currencyUnit") else {
            return Ok(BuyOutcome::rejected());
        };
        // currencyUnit 是客户端 ShopCurrencyUnit 枚举，TICKET 不是物品 ID。
        if !matches!(currency_unit, "CASH" | "DIAMOND" | "TICKET" | "DIAMOND_SHD") {
            return Ok(BuyOutcome::rejected());
        }
        let item_id = item_id_hint.expect("validated itemId");
        // 普通时装自选券只兑目录中明确标记 isRedeem 的在售商品；
        // V2 回顾券另有当期回顾范围，不能拿普通目录推导其资格。
        if item_id != "voucher_skin" || item_type_of(package,item_id).as_deref() != Some("VOUCHER_SKIN") {
            return Ok(BuyOutcome::rejected());
        }
        let skin_id = field_str(&good, "skinId")
            .or_else(|| skin_id_hint.filter(|id| !id.is_empty()))
            .map(str::to_string);
        let Some(skin_id) = skin_id else {
            return Ok(BuyOutcome::rejected());
        };
        if !skin_exists(package, &skin_id) {
            return Ok(BuyOutcome::rejected());
        }
        let owned_path = ["skin", "characterSkins", skin_id.as_str()];
        if state.get_i64(&owned_path).unwrap_or(0) > 0 {
            return Ok(BuyOutcome::rejected());
        }
        if skin_id_hint.is_some_and(|hint| hint != skin_id) {
            return Ok(BuyOutcome::rejected());
        }
        if !charge_consumable(state, now, item_id, inst_id, 1)? {
            return Ok(BuyOutcome::rejected());
        }
        record_purchase(state, "SKIN", good_id, 1)?;
        let items = grant_rewards(
            state,
            package,
            now,
            &[RewardBundle::new(skin_id, 1, "CHAR_SKIN")],
        )?;
        Ok(BuyOutcome::accepted(items))
    })
}

/// 支付发货、券兑换与分解在拒绝时保留调用方状态。
pub(super) fn atomic_purchase(
    state: &mut PlayerState,
    apply: impl FnOnce(&mut PlayerState) -> Result<BuyOutcome, RuleError>,
) -> Result<BuyOutcome, RuleError> {
    let mut next = state.fork();
    let outcome = apply(&mut next)?;
    if outcome.accepted {
        *state = next;
    }
    Ok(outcome)
}

fn checked_product(price: i64, count: i64) -> Result<i64, RuleError> {
    if price < 0 || count <= 0 {
        return Err(RuleError::internal("商品价格或数量无效"));
    }
    price
        .checked_mul(count)
        .ok_or_else(|| RuleError::bad_request("购买总额溢出"))
}
