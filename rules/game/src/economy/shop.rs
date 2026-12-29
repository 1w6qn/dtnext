pub(crate) mod availability;
pub mod buy;
mod catalog;
pub(crate) mod history;
mod lists;
mod packs;
mod recurring;
mod shelf;
mod skins;
pub mod template;

use packs::retain_local_gp;
pub(super) use packs::find_gp_pack;
pub use shelf::{refresh_gp_shop, refresh_ls_shop};
pub(crate) use shelf::active_unlocked_low_groups;
pub(super) use shelf::shelf_time;
pub(crate) use skins::{skin_exists, voucher_skin_can_acquire};

// GP 分组沿用客户端字段拼写 condtionTriggerGroup。

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use crate::gacha::GachaTables;
use crate::ConfigBlobs;
pub use dtnext_data::shop_schedule::ShopListKind;
use dtnext_data::shop_schedule::{ListWindowPolicy, ShopSchedule};
use dtnext_rules_core::backflow::{pack_offer, PackOffer};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::tables::SHOP_CLIENT_TABLE as SHOP_TABLE;

pub(crate) use history::PurchaseHistory;
pub use catalog::{credit as credit_shop, limited as limited_shop};
use catalog::{
    describe_rename_expiry, gp_good_known, level_gp_series, low_local, supplement_local_level_gp,
};

pub use dtnext_rules_core::character::{SKINS_CONTAINER as SKIN_CONTAINER, SKIN_TABLE};
/// GP 礼包目录（内容包 `shop_client_table`）：只提供 goodId/展示名/条件类型，无价格/items。
const SHOP_GP_CONTAINER: &str = "ShopGPDataDict";
const GP_PERIODS: [(&str, &str); 2] = [("weeklyGroup", "weekly"), ("monthlyGroup", "monthly")];
const GP_LISTS: [(&str, &str); 3] = [
    ("monthlySub", "monthlySub"),
    ("levelGP", "level"),
    ("oneTimeGP", "oneTime"),
];

const FILE_LOW: &str = "LowGoodList.json";
const FILE_HIGH: &str = "HighGoodList.json";
const FILE_CLASSIC: &str = "ClassicGoodList.json";
const FILE_EXTRA: &str = "ExtraGoodList.json";
const FILE_LMTGS: &str = "LMTGSGoodList.json";
const FILE_EPGS: &str = "EPGSGoodList.json";
const FILE_REP: &str = "RepGoodList.json";
const FILE_SKIN: &str = "SkinGoodList.json";
const FILE_CASH: &str = "CashGoodList.json";
const FILE_GP: &str = "GPGoodList.json";
const FILE_FURNI: &str = "FurniGoodList.json";
const FILE_SCHEDULE: &str = "shop-schedule.json";

pub(crate) fn store_key(kind: ShopListKind) -> &'static str {
    match kind {
        ShopListKind::Low => "LS",
        ShopListKind::High => "HS",
        ShopListKind::Classic => "CLASSIC",
        ShopListKind::Extra => "ES",
        ShopListKind::Lmtgs => "LMTGS",
        ShopListKind::Epgs => "EPGS",
        ShopListKind::Rep => "REP",
        ShopListKind::Skin | ShopListKind::VoucherSkin => "SKIN",
        ShopListKind::Cash => "CASH",
        ShopListKind::Gp => "GP",
        ShopListKind::Furni => "FURNI",
        ShopListKind::Social => "SOCIAL",
    }
}

#[derive(Debug, Clone, Default)]
pub struct ShopTables {
    original: bool,
    pub(super) voucher: Option<Arc<crate::VoucherTable>>,
    exchange_facts: Value,
    low: Value,
    low_local: Value,
    credit_local: Option<availability::CreditShelf>,
    high: Value,
    classic: Value,
    extra: Value,
    lmtgs: Value,
    epgs: Value,
    rep: Value,
    skin: Value,
    cash: Value,
    gp: Value,
    furni: Value,
    schedule: Option<ShopSchedule>,
}

impl ShopTables {
    pub fn from_source(
        src: &ConfigBlobs,
        voucher: Option<Arc<crate::VoucherTable>>,
    ) -> RuleResult<Self> {
        let mut cash = load_source(src, FILE_CASH)?;
        sanitize_cash_goods(&mut cash);
        let schedule = load_schedule(src)?;
        let mut gp = load_source(src, FILE_GP)?;
        supplement_local_level_gp(src, &mut gp)?;
        let low = load_source(src, FILE_LOW)?;
        let low_local = load_source(src, low_local::FILE)?;
        Ok(Self {
            original: false,
            voucher,
            exchange_facts: Value::Null,
            low,
            low_local,
            credit_local: None,
            high: load_source(src, FILE_HIGH)?,
            classic: load_source(src, FILE_CLASSIC)?,
            extra: load_source(src, FILE_EXTRA)?,
            lmtgs: load_source(src, FILE_LMTGS)?,
            epgs: load_source(src, FILE_EPGS)?,
            rep: load_source(src, FILE_REP)?,
            skin: load_source(src, FILE_SKIN)?,
            cash,
            gp,
            furni: load_source(src, FILE_FURNI)?,
            schedule,
        })
    }

    pub fn original_catalog(&self) -> bool {
        self.original
    }

    pub(crate) fn table(&self, kind: ShopListKind) -> &Value {
        match kind {
            ShopListKind::Low => &self.low,
            ShopListKind::High => &self.high,
            ShopListKind::Classic => &self.classic,
            ShopListKind::Extra => &self.extra,
            ShopListKind::Lmtgs => &self.lmtgs,
            ShopListKind::Epgs => &self.epgs,
            ShopListKind::Rep => &self.rep,
            ShopListKind::Skin | ShopListKind::VoucherSkin => &self.skin,
            ShopListKind::Cash => &self.cash,
            ShopListKind::Gp => &self.gp,
            ShopListKind::Furni => &self.furni,
            ShopListKind::Social => &Value::Null,
        }
    }

    pub fn purchase_state(
        &self,
        state: &mut PlayerState,
        good_id_map: &Value,
        package: Option<&Package>,
        gacha: Option<&GachaTables>,
        now: i64,
    ) -> Value {
        let mut result = Map::new();
        if let Some(map) = good_id_map.as_object() {
            for (store, ids) in map {
                let Some(ids) = ids.as_array() else { continue };
                let history = PurchaseHistory::load(state, store);
                let mut purchased: BTreeMap<String, i64> = history.counts()
                    .into_iter()
                    .map(|(id, n)| (id.to_owned(), n))
                    .collect();
                let catalog = match store.as_str() {
                    "HS" => Some(self.exchange_at(ShopListKind::High, package, gacha, now)),
                    "CLASSIC" => Some(self.exchange_at(ShopListKind::Classic, package, gacha, now)),
                    _ => None,
                };
                // 阶梯完成只记在 progressInfo；同一套时装也可能在另一家店取得。
                // 两者都不能靠补写本店购买流水来表示。
                if let Some(catalog) = catalog {
                    for good in catalog["goodList"].array_items() {
                        let Some(id) = good["goodId"].as_str() else {
                            continue;
                        };
                        let completed = good["progressGoodId"]
                            .as_str()
                            .and_then(|key| state.get_i64(&["shop", store, "progressInfo", key, "count"]))
                            .is_some_and(|count| count > 0);
                        let owned = good["item"]["type"] == "CHAR_SKIN"
                            && good["item"]["id"]
                                .as_str()
                                .is_some_and(|skin| state.owns_skin(skin));
                        if completed || owned {
                            purchased.insert(id.to_owned(), 1);
                        }
                    }
                }
                for id in ids {
                    let Some(id) = id.as_str() else { continue };
                    let state_code = if purchased.get(id).is_some_and(|count| *count > 0) {
                        -1
                    } else {
                        1
                    };
                    result.insert(id.to_string(), json!(state_code));
                }
            }
        }
        json!({ "result": Value::Object(result) })
    }
}

// PRTS「源石交易所」的 doubleCount 是首充总量。6 元档为 1+2，其余翻倍档为基础量的两倍。
pub(crate) fn cash_good_amounts(good: &Value) -> Option<(i64, i64, i64)> {
    let diamonds = good.field_i64("diamondNum")?;
    let plus = good.field_i64("plusNum")?;
    let double = good.field_i64("doubleCount")?;
    // 单档基础量与赠送量上限：官方最大 130/55，留一个数量级余量但仍拒绝 99999 这类测试值。
    const MAX_CASH_DIAMONDS: i64 = 1_000;
    const MAX_CASH_BONUS: i64 = 1_000;
    if !(1..=MAX_CASH_DIAMONDS).contains(&diamonds)
        || !(0..=MAX_CASH_BONUS).contains(&plus)
        || (double != 0 && double != diamonds * 2 && !(diamonds == 1 && double == 3))
    {
        return None;
    }
    Some((diamonds, plus, double))
}

pub(super) fn value_i64(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_f64().map(|f| f.round() as i64))
}

fn sanitize_cash_goods(cash: &mut Value) {
    let goods = some_or!(
        cash.get_mut("goodList").and_then(Value::as_array_mut),
        return
    );
    goods.retain(|row| cash_good_amounts(row).is_some());
}

fn load_source(src: &ConfigBlobs, name: &str) -> RuleResult<Value> {
    let Some(bytes) = src.get(name) else {
        return Ok(json!({}));
    };
    match dtnext_json::from_slice(bytes) {
        Ok(value @ Value::Object(_)) => Ok(value),
        Ok(_) => Err(RuleError::internal(format!(
            "商店静态表不是 JSON 对象：{name}"
        ))),
        Err(err) => Err(RuleError::internal(format!(
            "商店静态表解析失败 {name}：{err}"
        ))),
    }
}

fn load_schedule(src: &ConfigBlobs) -> RuleResult<Option<ShopSchedule>> {
    let bytes = some_or!(src.get(FILE_SCHEDULE), return Ok(None));
    dtnext_json::from_slice(bytes)
        .map(Some)
        .map_err(|err| RuleError::internal(format!("解析商店窗口配置失败 {FILE_SCHEDULE}: {err}")))
}

fn shop_window_ended(value: &Value, now: i64) -> bool {
    value
        .get("shopEndTime")
        .is_some_and(|value| value.as_i64().is_none_or(|end| end > 0 && now > end))
}

fn default_list_window(kind: ShopListKind) -> ListWindowPolicy {
    match kind {
        ShopListKind::Low => ListWindowPolicy::ShopEnd,
        ShopListKind::Extra | ShopListKind::Skin | ShopListKind::VoucherSkin => {
            ListWindowPolicy::ActiveGoodList
        }
        ShopListKind::Furni => ListWindowPolicy::ActiveGoodsAndGroups,
        _ => ListWindowPolicy::PassThrough,
    }
}

fn ensure_array(value: &mut Value, key: &str) {
    if !value[key].is_array() {
        set_field(value, key, json!([]));
    }
}

fn set_field(value: &mut Value, key: &str, field: Value) {
    if let Some(map) = value.as_object_mut() {
        map.insert(key.to_string(), field);
    }
}

pub(super) fn in_window(good: &Value, start: &[&str], end: &[&str], now: i64) -> bool {
    let field = |keys: &[&str]| keys.iter().find_map(|key| good.get(*key));
    field(start).is_none_or(|v| v.as_i64().is_some_and(|t| t <= 0 || now >= t))
        && field(end).is_none_or(|v| v.as_i64().is_some_and(|t| t <= 0 || now <= t))
}

const GOOD_START: &[&str] = &["goodStartTime", "startTime", "startDateTime", "saleBegin"];
const GOOD_END: &[&str] = &["goodEndTime", "endTime", "endDateTime", "saleEnd", "end"];

/// 商品窗口的 -1、0 或缺失值表示该侧无期限。
pub(crate) fn good_window_open(good: &Value, now: i64) -> bool {
    in_window(good, GOOD_START, GOOD_END, now)
}

fn retain_open_goods(value: &mut Value, now: i64) {
    retain_open_array(value, "goodList", now);
}

fn retain_open_array(value: &mut Value, field: &str, now: i64) {
    let goods = some_or!(value.get_mut(field).and_then(Value::as_array_mut), return);
    goods.retain(|good| good_window_open(good, now));
}

pub fn monthly_sub_good_id(package: Option<&Package>) -> Option<String> {
    let package = package?;
    let root = package.root(SHOP_TABLE)?;
    let id = root.str("ShopMonthlySubGoodId")?;
    if id.is_empty() {
        return None;
    }
    Some(id.to_string())
}

/// 未接入外部支付时，保留客户端货架结构，隐藏只能现金购买的商品。
pub fn project_shop_without_payment(
    kind: ShopListKind,
    body: &mut Value,
    package: Option<&Package>,
    state: &mut PlayerState,
) {
    match kind {
        ShopListKind::Cash => set_field(body, "goodList", json!([])),
        ShopListKind::Gp => {
            let prices = package
                .map(|package| {
                    state
                        .object_rows(&["inventory"])
                        .into_iter()
                        .flatten()
                        .filter(|(_, row)| row.as_i64().is_some_and(|count| count > 0))
                        .filter_map(|(id, _)| {
                            let price = crate::shop_buy::gp_ticket_price(package, id)?;
                            Some((id.to_string(), price))
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            retain_local_gp(body, &prices);
        }
        _ => {}
    }
}

pub(crate) fn next_material_expiry(now: i64) -> i64 {
    recurring::month(now).3.saturating_add(9 * 86_400)
}
