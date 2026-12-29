pub(crate) mod availability;
pub mod buy;
mod catalog;
pub(crate) mod history;
mod recurring;
pub mod template;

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

    /// 复刻补货增加既有商品的总限购量，继续使用同一 goodId 的累计购买记录。
    pub(crate) fn rep_list_at(&self, now: i64) -> Value {
        let mut out = self.rep.clone();
        let increases = some_or!(
            out.as_object_mut()
                .and_then(|table| table.remove("stockIncreases")),
            return out
        );
        let goods = some_or!(
            out.get_mut("goodList").and_then(Value::as_array_mut),
            return out
        );
        for increase in increases.array_items() {
            let Some(changes) = increase.field_object("goods").filter(|_| {
                increase
                    .field_i64("startTime")
                    .is_some_and(|start| (1..=now).contains(&start))
            }) else {
                continue;
            };
            for good in goods.iter_mut() {
                let count = good
                    .field_str("goodId")
                    .and_then(|id| changes.get(id))
                    .and_then(Value::as_i64);
                let avail = good.field_i64("availCount").filter(|avail| *avail >= 0);
                if let Some((avail, count)) = avail.zip(count.filter(|count| *count > 0)) {
                    good["availCount"] = json!(avail.saturating_add(count));
                }
            }
        }
        if self.original {
            goods.retain(|r| r["availCount"].as_i64() != Some(0));
        }
        out
    }

    pub fn loaded_lists(&self) -> usize {
        [
            &self.low,
            &self.high,
            &self.classic,
            &self.extra,
            &self.lmtgs,
            &self.epgs,
            &self.rep,
            &self.skin,
            &self.cash,
            &self.gp,
            &self.furni,
        ]
        .iter()
        .filter(|value| value.as_object().is_some_and(|map| !map.is_empty()))
        .count()
    }

    pub fn social_list(
        &self,
        package: Option<&Package>,
        state: &mut PlayerState,
        now: i64,
    ) -> Result<Value, &'static str> {
        let credit = self
            .credit_local
            .as_ref()
            .ok_or("信用交易所没有与当前资源匹配的信用商品与合同价目表。")?;
        crate::credit_shop::social_good_list(state, package, now, credit)
    }

    pub fn list_body(
        &self,
        kind: ShopListKind,
        package: Option<&Package>,
        state: &mut PlayerState,
        now: i64,
        gacha: Option<&GachaTables>,
    ) -> Result<Value, &'static str> {
        let mut out = match kind {
            ShopListKind::Low => {
                let now = shelf_time(state, now);
                let mut out = self.low_at(now).into_owned();
                availability::low_catalog(&out, now)?;
                ensure_array(&mut out, "newFlag");
                out
            }
            ShopListKind::High | ShopListKind::Classic => {
                let effective = self.exchange_at(kind, package, gacha, now);
                let mut out = copy_good_list(&effective, |rows| {
                    rows.iter()
                        .filter(|row| good_window_open(row, now))
                        .filter(|row| voucher_skin_offer_visible(row, package, state))
                        .cloned()
                        .collect()
                });
                ensure_array(&mut out, "goodList");
                if !out
                    .as_object()
                    .is_some_and(|map| map.get("progressGoodList").is_some_and(Value::is_object))
                {
                    set_field(&mut out, "progressGoodList", json!({}));
                }
                ensure_array(&mut out, "newFlag");
                out
            }
            ShopListKind::Extra => {
                let mut out = self.exchange_at(kind, package, gacha, now).into_owned();
                ensure_array(&mut out, "goodList");
                // PRTS 采购凭证区按批次追加信物，缺少下一批货单时不能顺延旧商品。
                let last_click = state.get_i64_or_zero(&["shop", "ES", "lastClick"]);
                set_field(&mut out, "lastClick", json!(last_click));
                set_field(&mut out, "newFlag", json!([]));
                out
            }
            ShopListKind::Lmtgs => crate::limited_shop::list_body(self, gacha, now),
            ShopListKind::Epgs => {
                // 官方 EPGS 载荷只有 goodList（无 newFlag），字段原样透传。
                let mut out = self.epgs.clone();
                retain_open_goods(&mut out, now);
                ensure_array(&mut out, "goodList");
                out
            }
            ShopListKind::Rep => {
                let mut out = self.rep_list_at(now);
                retain_open_goods(&mut out, now);
                ensure_array(&mut out, "goodList");
                raise_avail_to_bought(&mut out, state, "REP");
                out
            }
            ShopListKind::Skin => {
                let mut out =
                    copy_good_list(&self.skin, |rows| skin_goods(rows, package, false, now));
                let mut blindboxes = Vec::new();
                if let Some(rows) = self.skin.field_array("gachaGoodList") {
                    let voucher = crate::shop_buy::review_skin_voucher_detail(package, self, now);
                    for row in rows
                        .iter()
                        .filter(|row| crate::shop_buy::blindbox_open(package, row, now))
                    {
                        if rows
                            .iter()
                            .filter(|other| other["goodId"] == row["goodId"])
                            .count()
                            != 1
                        {
                            continue;
                        }
                        let mut row = row.clone();
                        if let Some(fields) = row.as_object_mut() {
                            fields.remove("weights");
                            fields.insert(
                                "chooseSkinVoucherInfo".into(),
                                voucher.clone().unwrap_or(Value::Null),
                            );
                        }
                        if voucher.is_some() {
                            blindboxes.push(row);
                        }
                    }
                }
                set_field(&mut out, "gachaGoodList", Value::Array(blindboxes));
                out
            }
            ShopListKind::Cash => {
                let mut out = self.cash.clone();
                ensure_array(&mut out, "goodList");
                out
            }
            ShopListKind::Gp => self.gp_list(package, state, now),
            ShopListKind::Furni => {
                let mut out = self.furni.clone();
                if !out["goods"].is_array() || !out["groups"].is_array() {
                    return Err("家具商店缺少同版单品及套装货单（goods / groups），不能从家具图鉴推断售价。");
                }
                add_furni_image_lists(&mut out);
                out
            }
            ShopListKind::Social => self.social_list(package, state, now)?,
            ShopListKind::VoucherSkin => {
                let goods = match self.skin.get("goodList") {
                    Some(Value::Array(rows)) => Value::Array(skin_goods(rows, package, true, now)),
                    Some(other) => other.clone(),
                    None => Value::Array(Vec::new()),
                };
                Value::Object(Map::from_iter([("goodList".to_owned(), goods)]))
            }
        };
        self.apply_list_window(kind, &mut out, state, now);
        Ok(out)
    }

    pub(crate) fn low_at(&self, now: i64) -> std::borrow::Cow<'_, Value> {
        if self.original {
            return std::borrow::Cow::Owned(recurring::low(&self.low, now));
        }
        if !shop_window_ended(&self.low, now)
            && self.low["groups"]
                .as_array()
                .is_some_and(|groups| !groups.is_empty())
        {
            return std::borrow::Cow::Borrowed(&self.low);
        }
        low_local::catalog(&self.low_local, now).map_or(
            std::borrow::Cow::Borrowed(&self.low),
            std::borrow::Cow::Owned,
        )
    }

    fn apply_list_window(
        &self,
        kind: ShopListKind,
        value: &mut Value,
        state: &mut PlayerState,
        now: i64,
    ) {
        let policy = self
            .schedule
            .as_ref()
            .and_then(|schedule| schedule.list_window(kind))
            .unwrap_or_else(|| default_list_window(kind));
        match policy {
            ListWindowPolicy::PassThrough => {}
            ListWindowPolicy::ShopEnd => {
                if shop_window_ended(value, now) {
                    let goods = some_or!(
                        value.get_mut("goodList").and_then(Value::as_array_mut),
                        return
                    );
                    // 客户端用限购数减去已购数，已结束的分组仍需保留原商品。
                    let history = PurchaseHistory::load(state, store_key(kind));
                    let purchased = history.counts();
                    for good in goods {
                        if let Some(id) = good.field_str("goodId") {
                            let count = purchased.get(id).copied().unwrap_or(0);
                            good["availCount"] = json!(count);
                        }
                    }
                }
            }
            ListWindowPolicy::ActiveGoodList => retain_open_goods(value, now),
            ListWindowPolicy::ActiveGoodsAndGroups => {
                retain_open_array(value, "goods", now);
                retain_open_array(value, "groups", now);
            }
        }
    }

    /// 客户端要求 PeriodicityGroup 非空，回归条件组仅展示可售配置。
    pub fn gp_list(&self, package: Option<&Package>, state: &mut PlayerState, now: i64) -> Value {
        let at = shelf_time(state, now);
        let mut out = self.gp_at(at).into_owned();
        if !out.is_object() {
            out = json!({});
        }
        for (group_key, sub) in GP_PERIODS {
            let group = &mut out[group_key];
            ensure_gp_group(group);
            let group_id = group["groupId"].str_or_empty().to_owned();
            let time = if sub == "monthly" { at } else { now };
            let open = gp_window_open(group, time);
            let packages = group["packages"]
                .as_object_mut()
                .expect("normalized GP packages");
            packages.retain(|good_id, pack| {
                open && matches_gp_group(pack, &group_id)
                    && self.gp_pack_sellable(package, state, time, good_id, pack, sub)
            });
        }
        for (key, sub) in GP_LISTS {
            if let Some(packages) = out.get_mut(key).and_then(Value::as_array_mut) {
                packages.retain(|pack| {
                    let id = pack.field_str("goodId").unwrap_or_default();
                    self.gp_pack_sellable(package, state, now, id, pack, sub)
                });
                if sub == "oneTime" {
                    if let Some(package) = package {
                        for pack in packages.iter_mut() {
                            describe_rename_expiry(package, pack);
                        }
                    }
                }
            } else {
                set_field(&mut out, key, Value::Array(Vec::new()));
            }
        }
        let choices = package
            .filter(|_| self.original)
            .map(|pkg| crate::depot::special_recruit::groups(pkg, state, now))
            .unwrap_or_default();
        set_field(&mut out, "chooseGroup", json!(choices.0));
        let conditional = out["condtionTriggerGroup"]
            .array_items()
            .filter_map(|row| {
                let id = row["goodId"].as_str()?;
                let end = conditional_gp_end(package?, state, now, id, row)?;
                let mut row = row.clone();
                row["endDateTime"] = json!(end - 1);
                Some(row)
            })
            .collect::<Vec<_>>();
        set_field(&mut out, "condtionTriggerGroup", json!(conditional));
        set_field(&mut out, "conditionChooseGroup", json!(choices.1));
        out
    }

    // 月卡不在 ShopGPDataDict 中，商品 ID 取自内容包根字段。
    pub fn gp_pack_sellable(
        &self,
        package: Option<&Package>,
        state: &mut PlayerState,
        now: i64,
        good_id: &str,
        pack: &Value,
        sub: &str,
    ) -> bool {
        if sub == "backflow" {
            return package.is_some_and(|pkg| conditional_gp_end(pkg, state, now, good_id, pack).is_some());
        }
        if !gp_good_known(package, good_id) || !gp_window_open(pack, now) {
            return false;
        }
        if sub == "weekly" || sub == "monthly" && !self.original {
            let key = if sub == "weekly" {
                "weeklyGroup"
            } else {
                "monthlyGroup"
            };
            if !gp_window_open(&self.gp[key], now) {
                return false;
            }
        }
        match sub {
            // 月卡按内容包商品 ID 展示；已付款订单才可从支付确认入口发货。
            "monthlySub" => monthly_sub_good_id(package).is_some_and(|known| known == good_id),
            "level" => {
                let player_level = state.get_i64_or_zero(&["status", "level"]);
                let Some(required) = pack.field_i64("playerLevel") else {
                    return false;
                };
                if required > player_level {
                    return false;
                }
                let series = some_or!(level_gp_series(pack), return true);
                if crate::shop_buy::gp_purchase_limit_reached(state, sub, good_id, pack) {
                    return false;
                }
                let mut offers = self.gp["levelGP"]
                    .array_items()
                    .filter(|row| level_gp_series(row) == Some(series) && gp_window_open(row, now))
                    .filter_map(|row| {
                        Some((
                            row["goodId"].as_str()?,
                            row.field_i64("playerLevel")?,
                            row,
                        ))
                    })
                    .filter(|(id, _, _)| gp_good_known(package, id));
                // A historically sparse catalog may already have issued a
                // later stage. Do not make that player return to earlier rows.
                let last = offers
                    .clone()
                    .filter(|(id, _, row)| {
                        crate::shop_buy::gp_purchase_limit_reached(state, sub, id, row)
                    })
                    .map(|(_, level, _)| level)
                    .max()
                    .unwrap_or(0);
                required > last && !offers.any(|(_, level, _)| level > last && level < required)
            }
            _ => true,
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

/// 补齐 GP 周期组对象（客户端 `PeriodicityGroup` 不能为 null；缺字段按无期限/空包处理）。
fn ensure_gp_group(group: &mut Value) {
    let Some(fields) = group.as_object_mut() else {
        *group = json!({"groupId": "", "startDateTime": -1, "endDateTime": -1, "packages": {}});
        return;
    };
    fields.entry("groupId").or_insert_with(|| json!(""));
    for key in ["startDateTime", "endDateTime"] {
        fields.entry(key).or_insert_with(|| json!(-1));
    }
    if !fields.get("packages").is_some_and(Value::is_object) {
        fields.insert("packages".to_owned(), json!({}));
    }
}

fn gp_window_open(value: &Value, now: i64) -> bool {
    in_window(value, &["startDateTime"], &["endDateTime"], now)
}

fn matches_gp_group(pack: &Value, group_id: &str) -> bool {
    group_id.is_empty() || pack.field_str("groupId").is_none_or(|id| id == group_id)
}

pub(super) fn find_gp_pack<'a>(gp: &'a Value, id: &str) -> Option<(&'a Value, &'static str)> {
    for (key, sub) in GP_PERIODS {
        let group = &gp[key];
        if let Some(pack) = group["packages"].get(id) {
            let group_id = group["groupId"].str_or_empty();
            return matches_gp_group(pack, group_id).then_some((pack, sub));
        }
    }
    GP_LISTS.into_iter()
        .chain([("chooseGroup", "choose"), ("condtionTriggerGroup", "backflow")])
        .find_map(|(key, sub)| {
            gp[key]
                .array_items()
                .find(|pack| pack.field_str("goodId") == Some(id))
                .map(|pack| (pack, sub))
        })
}

fn conditional_gp_end(
    package: &Package,
    state: &mut PlayerState,
    now: i64,
    id: &str,
    pack: &Value,
) -> Option<i64> {
    if !gp_good_known(Some(package), id) || !gp_window_open(pack, now) {
        return None;
    }
    if pack["type"] == 3 {
        return crate::checkin::newbie_offer(state, package, now, id).map(|(_, end)| end);
    }
    match pack_offer(state, package, now, id)? {
        PackOffer::Once { bought, end } => (pack.field_i64("availCount")? > bought).then_some(end),
        PackOffer::Progress { end } => Some(end),
    }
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

// LS 和 GP 只保存当期账本，回拨时沿用已结算的月份。HS、CLASSIC 和 ES 按期次编号保留历史购买记录。
const SHELF_MONTH: &[&str] = &["shop", "lsResetMonth"];

pub(super) fn shelf_time(state: &mut PlayerState, now: i64) -> i64 {
    let baseline = state.get_i64(&["status", "lastRefreshTs"]).unwrap_or(now).max(now);
    let (year, month, start, _) = recurring::month(baseline);
    let stored = crate::ext::ext_get_i64(state, SHELF_MONTH).unwrap_or_default();
    if stored > year * 100 + month {
        let day = crate::calendar::days_from_civil(stored / 100, stored % 100, 1);
        crate::reset::game_day_start_from_key(day)
    } else {
        now.max(start)
    }
}

fn advance_shelf(state: &mut PlayerState, now: i64) -> RuleResult<(i64, bool)> {
    let at = shelf_time(state, now);
    let (year, month, _, _) = recurring::month(at);
    let changed = crate::ext::ext_set_i64(state, SHELF_MONTH, year * 100 + month)?;
    Ok((at, changed))
}

/// 官服 playerDataDelta 显示，周/月礼包仅在新组开放且组 ID 改变时清空对应限购记录。
pub fn refresh_gp_shop(state: &mut PlayerState, tables: &ShopTables, now: i64) -> RuleResult<bool> {
    let (at, mut changed) = advance_shelf(state, now)?;
    let effective = tables.gp_at(at);
    for (group_key, sub) in GP_PERIODS {
        let group = some_or!(effective.get(group_key), continue);
        let group_id = some_or!(group.field_str("groupId"), continue);
        if group_id.is_empty() || !gp_window_open(group, if sub == "monthly" { at } else { now }) {
            continue;
        }
        let current = state
            .get_str(&["shop", "GP", sub, "curGroupId"])
            .unwrap_or_default();
        if current == group_id {
            continue;
        }
        state.set_value(
            &["shop", "GP", sub],
            json!({ "curGroupId": group_id, "info": [] }),
        )?;
        changed = true;
    }
    Ok(changed)
}

pub(crate) fn active_unlocked_low_groups(
    state: &mut PlayerState,
    tables: &ShopTables,
    now: i64,
) -> Vec<String> {
    let now = shelf_time(state, now);
    let low = tables.low_at(now);
    if shop_window_ended(&low, now) {
        return Vec::new();
    }
    let Some(group) = state.get_str(&["shop", "LS", "curGroupId"]) else {
        return Vec::new();
    };
    let Some(groups) = low.field_array("groups") else {
        return Vec::new();
    };
    let Some(end) = groups
        .iter()
        .position(|id| id.as_str() == Some(group.as_str()))
    else {
        return Vec::new();
    };
    groups
        .iter()
        .take(end + 1)
        .skip(1)
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

/// 官服 getLowGoodList 的 playerDataDelta 在换期时清空购买记录和累计消费。
/// 首组 ID 中 _Group_ 之前的部分是期次，过期载荷不能触发轮转。
pub fn refresh_ls_shop(state: &mut PlayerState, tables: &ShopTables, now: i64) -> RuleResult<bool> {
    let (now, changed) = advance_shelf(state, now)?;
    let effective = tables.low_at(now);
    if availability::low_catalog(&effective, now).is_err() {
        return Ok(changed);
    }
    let group_id = effective["groups"][0].str_or_empty();
    let shop_id = group_id.split_once("_Group_").map(|(id, _)| id)
        .filter(|id| !id.is_empty()).or_internal("资质凭证首组缺少期次")?;
    let cur_shop = state
        .get_str(&["shop", "LS", "curShopId"])
        .unwrap_or_default();
    let cur_group = state
        .get_str(&["shop", "LS", "curGroupId"])
        .unwrap_or_default();
    // curGroupId 是本期已解锁组；同一期升级分组不能清空消费与购买记录。
    if cur_shop == shop_id {
        if effective["groups"]
            .array_items()
            .any(|id| id.as_str() == Some(cur_group.as_str()))
        {
            return Ok(changed);
        }
        let spent = state.get_i64_or_zero(&["shop", "LS", "lggCostTotal"]);
        let restored =
            availability::eligible_group(state, &effective, now, spent).unwrap_or(group_id);
        state.set_value(&["shop", "LS", "curGroupId"], json!(restored))?;
        return Ok(true);
    }
    state.set_value(&["shop", "LS", "curShopId"], json!(shop_id))?;
    state.set_value(&["shop", "LS", "curGroupId"], json!(group_id))?;
    state.set_value(&["shop", "LS", "info"], json!([]))?;
    state.set_value(&["shop", "LS", "lggCostTotal"], json!(0))?;
    Ok(true)
}

/// REP：`availCount` 抬到已购数量，避免客户端 `RemainCount = availCount - 已购` 为负。
fn raise_avail_to_bought(value: &mut Value, state: &mut PlayerState, store: &str) {
    let history = PurchaseHistory::load(state, store);
    let bought = history.counts();
    let goods = some_or!(
        value.get_mut("goodList").and_then(Value::as_array_mut),
        return
    );
    for good in goods {
        let map = some_or!(good.as_object_mut(), continue);
        let id = some_or!(map.field_str("goodId"), continue);
        let Some(&count) = bought.get(id) else {
            continue;
        };
        if map.field_i64("availCount").is_some_and(|cap| cap > 0 && count > cap) {
            map.insert("availCount".to_string(), json!(count));
        }
    }
}

fn copy_good_list(table: &Value, mut project: impl FnMut(&[Value]) -> Vec<Value>) -> Value {
    let Some(fields) = table.as_object() else {
        return table.clone();
    };
    Value::Object(
        fields
            .iter()
            .filter(|(key, _)| !matches!(key.as_str(), "recall" | "reviewVoucherPeriods"))
            .map(|(key, value)| {
                let out = match (key.as_str(), value) {
                    ("goodList", Value::Array(rows)) => Value::Array(project(rows)),
                    _ => value.clone(),
                };
                (key.clone(), out)
            })
            .collect(),
    )
}

/// 普通时装按本期货架编号；凭证时装使用原槽位。
fn skin_goods(
    rows: &[Value],
    package: Option<&Package>,
    voucher_only: bool,
    now: i64,
) -> Vec<Value> {
    rows.iter()
        .filter(|good| good_window_open(good, now))
        .filter(|good| !voucher_only || good.field_bool("isRedeem") == Some(true))
        .filter(|good| {
            good.field_str("skinId")
                .is_some_and(|id| skin_exists(package, id))
        })
        .cloned()
        .enumerate()
        .map(|(index, mut good)| {
            if !voucher_only {
                good["slotId"] = json!(index + 1);
            }
            if let Some(fields) = good.as_object_mut() {
                fields.remove("firstSaleAvatar");
            }
            good
        })
        .collect()
}

// QCObject 没有已拥有标记，已持有的时装须在货架投影时排除。
fn voucher_skin_offer_visible(
    good: &Value,
    package: Option<&Package>,
    state: &mut PlayerState,
) -> bool {
    let item = &good["item"];
    item["type"] != "CHAR_SKIN"
        || item["id"]
            .as_str()
            .is_some_and(|id| voucher_skin_can_acquire(package, state, id))
}

pub(crate) fn voucher_skin_can_acquire(
    package: Option<&Package>,
    state: &mut PlayerState,
    id: &str,
) -> bool {
    !id.is_empty() && skin_exists(package, id) && !state.owns_skin(id)
}

pub(crate) fn skin_exists(package: Option<&Package>, skin_id: &str) -> bool {
    match package {
        Some(package) => package
            .record(SKIN_TABLE, SKIN_CONTAINER, skin_id)
            .is_some(),
        None => true,
    }
}

/// 家具商店：`Group.imageList` 补空数组（CS 类有该字段，静态数据无）。
fn add_furni_image_lists(value: &mut Value) {
    let groups = some_or!(
        value.get_mut("groups").and_then(Value::as_array_mut),
        return
    );
    for group in groups {
        if let Some(map) = group.as_object_mut() {
            map.entry("imageList".to_string())
                .or_insert_with(|| json!([]));
        }
    }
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

fn retain_local_gp(body: &mut Value, prices: &[(String, i64)]) {
    let allowed = |pack: &Value, tickets: bool| {
        crate::shop_buy::is_free_gp(pack)
            || (tickets
                && pack["currencyUnit"].as_str() != Some("DIAMOND")
                && prices
                    .iter()
                    .any(|(id, price)| crate::shop_buy::accepts_ticket(pack, id, *price)))
    };
    for key in ["weeklyGroup", "monthlyGroup"] {
        if let Some(packs) = body
            .get_mut(key)
            .and_then(|g| g.get_mut("packages"))
            .and_then(Value::as_object_mut)
        {
            packs.retain(|_, pack| allowed(pack, true));
        }
    }
    for (key, tickets) in [
        ("levelGP", true),
        ("oneTimeGP", true),
        ("chooseGroup", true),
        ("condtionTriggerGroup", false),
    ] {
        if let Some(packs) = body.get_mut(key).and_then(Value::as_array_mut) {
            packs.retain(|pack| {
                allowed(pack, tickets)
                    || (key == "levelGP"
                        && crate::shop_buy::diamond_level_gp_price(pack, "level").is_some())
            });
        }
    }
    set_field(body, "conditionChooseGroup", json!([]));
    set_field(body, "monthlySub", json!([]));
}

pub(crate) fn next_material_expiry(now: i64) -> i64 {
    recurring::month(now).3.saturating_add(9 * 86_400)
}
