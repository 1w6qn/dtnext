// 仅 shop_act39side 的配置已逐字段核对官服目录抓包。allPriceDict.maxPrice 含义未确认，保留原值。
// 八月集市按 PRTS 两期货单顺序补编号，甜梦会堂首开按 PRTS「众生行记」r448226 和复刻编号恢复。

mod authored;
mod act13side;
pub(crate) mod act38side;
use crate::act45side;
use crate::act46side::currency as act46side;
mod mainss;
mod preview;

pub use act38side::refresh_firework_exchange;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::{act13d5, act25side as lone_trail, stage_cleared};
use dtnext_rules_core::activity::story_collection::{self, ShopAccess};
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
use dtnext_rules_core::tables::{
    DISPLAY_META_CLASS, DISPLAY_META_TABLE, ACTIVITY_TABLE, ACTIVITY_CLASS,
};
use dtnext_rules_core::reward::{matching_replication_items, replication_entries};
use crate::act27side::event as volcano_event;
use crate::act42side::economy as act42side_economy;
use crate::activities::shared::sidestory::SideStory;
use crate::{ConfigBlobs, PlayerEdit};

const FILE_TEMPLATE_SHOP: &str = "templateShop.json";
pub const ROOT: &str = "tshop";
const ACT11D0_SHOP_ID: &str = "shop_act11d0";
const ACT5SRE_SHOP_ID: &str = "shop_act5sre";
const ACT12_ORIGINAL_SHOP_ID: &str = "shop_act12side";
const ACT12_RERUN_SHOP_ID: &str = "shop_act12sre";
const ACT44_RERUN_SHOP_ID: &str = "shop_act44sre";
const ACT44_ORIGINAL_SHOP_ID: &str = "shop_act44side";
const ACT29_RERUN_SHOP_ID: &str = "shop_act29sre";
const ACT29_ORIGINAL_SHOP_ID: &str = "shop_act29side";
const ACT19_RERUN_SHOP_ID: &str = "shop_act19sre";
const ACT19_ORIGINAL_SHOP_ID: &str = "shop_act19side";
const NEXT_SYNC_TIME: i64 = -1;

/// 模板商店静态表。营业窗口以内容包活动时间为准，外置表 startTime/endTime 仅兜底。
#[derive(Debug, Clone, Default)]
pub struct TemplateShopTables {
    shops: Map<String, Value>,
    disabled: HashSet<String>,
    historical: HashSet<String>,
}

impl TemplateShopTables {
    pub fn from_source(src: &ConfigBlobs, package: Option<&Package>) -> RuleResult<Self> {
        let mut tables = Self::default();
        if let Some(bytes) = src.get(FILE_TEMPLATE_SHOP) {
            let raw: Value = dtnext_json::from_slice(bytes).map_err(|err| {
                RuleError::internal(format!("解析模板商店表失败 {FILE_TEMPLATE_SHOP}: {err}"))
            })?;
            dtnext_data::resources::validate_config("shop/templateShop.json", &raw)
                .map_err(|err| RuleError::internal(format!("无效模板商店表: {err:#}")))?;
            for (id, entry) in raw.object_entries() {
                if entry.is_null() {
                    tables.disabled.insert(id.clone());
                } else {
                    tables.shops.insert(id.clone(), normalize_shop(id, entry));
                }
            }
        }
        // 缺文件或缺条目都不是禁用；历史货架须由同包活动、日期和货币共同确认。
        if let Some(pkg) = package {
            tables.add_historical(pkg)?;
        }
        Ok(tables)
    }

    fn add_historical(&mut self, package: &Package) -> RuleResult {
        #[derive(serde::Deserialize)]
        struct History {
            packages: HashMap<String, String>,
            shops: Map<String, Value>,
        }
        let dir = package.rule_data("template-shop-history")
            .unwrap_or(include_bytes!("../../../../data/rule-data/template-shop-history.json"));
        let mut history: History = dtnext_json::from_slice(dir)
            .map_err(|err| RuleError::internal(format!("无效模板商店历史配置: {err}")))?;
        if !history.packages.contains_key(&package.content_hash) {
            return Ok(());
        }
        let Some(windows) = shop_windows(Some(package)) else { return Ok(()) };
        let older: Map<String, Value> = dtnext_json::from_slice(
            include_bytes!("../../../../data/act9d0/shops.json")
        ).expect("内置别传商店货单");
        for (id, row) in older {
            history.shops.entry(id).or_insert(row);
        }
        for (id, row) in history.shops {
            if self.disabled.contains(&id) || self.shops.contains_key(&id) { continue; }
            let (Some(start), Some(end), Some(currency), Some(editions)) = (
                row.field_i64("startTime"), row.field_i64("endTime"),
                row["price"]["id"].as_str(), windows.windows.get(&id),
            ) else { continue };
            if row["shopId"].as_str() != Some(id.as_str()) || currency.is_empty() || row["price"]["type"] != "ACTIVITY_ITEM" {
                continue;
            }
            let mut matched = editions.iter().filter(|window| {
                window.start <= start && start <= end && window.end == end
                    && dtnext_data::record::strings(package.record_string_list(
                        ACTIVITY_TABLE, "ActivityItems", &window.activity_id,
                    )).any(|token| token == currency)
            });
            if matched.next().is_some() && matched.next().is_none() {
                self.shops.insert(id.clone(), normalize_shop(&id, &row));
                self.historical.insert(id);
            }
        }
        Ok(())
    }

    fn catalog_at(&self, id: &str, now: i64) -> Option<&Value> {
        let row = self.shops.get(id)?;
        (!self.historical.contains(id) || shop_time_open(row, now)).then_some(row)
    }

    pub fn local_act9d0_shop<'a>(
        &self, package: Option<&'a Package>, shop_id: &str, now: i64,
    ) -> Option<&'a str> {
        self.act9d0_window(package?, shop_id, now).map(|(edition, _, _)| edition)
    }

    fn act9d0_window<'a>(
        &self, package: &'a Package, shop_id: &str, now: i64,
    ) -> Option<(&'a str, i64, i64)> {
        let shop = self.catalog_at(shop_id, now)?;
        if shop["dtnextAct9d0Wallet"].as_bool() != Some(true) { return None; }
        let index = shop_windows(Some(package))?;
        let window = index.unique_open(shop_id, now)?;
        if window.activity_type != crate::act9d0::TYPE { return None; }
        let edition = crate::act9d0::edition_for_shop(package, shop_id, now)?;
        if edition != window.activity_id { return None; }
        let token = crate::act9d0::token(package, edition)?;
        let items = package.record_string_list(ACTIVITY_TABLE, "ActivityItems", edition)?;
        (items.len() == 1 && items.str(0) == Some(token) && shop["price"]["id"].as_str() == Some(token)
            && dtnext_rules_core::item::item_type_name(package, token).as_deref() == Some("ACTIVITY_ITEM"))
            .then_some((edition, window.start, window.end))
    }

    pub fn project_act9d0_shop_window(
        &self, package: Option<&Package>, shop_id: &str, now: i64, outcome: &mut GoodListOutcome,
    ) {
        if let Some((_, start, end)) = package.and_then(|pkg| self.act9d0_window(pkg, shop_id, now)) {
            outcome.data["startTime"] = json!(start);
            outcome.data["endTime"] = json!(end);
        }
    }

    // 未安装目录的活动仅可展示，不能凭展示数据购买。
    pub fn unavailable_activity_list(
        &self, package: Option<&Package>, shop_id: &str, now: i64,
    ) -> Option<GoodListOutcome> {
        if self.catalog_at(shop_id, now).is_some() || self.disabled.contains(shop_id) {
            return None;
        }
        let package = package?;
        let index = shop_windows(Some(package))?;
        let window = index.unique_open(shop_id, now)?;
        let items = package.record_string_list(
            ACTIVITY_TABLE, "ActivityItems", &window.activity_id,
        )?;
        if items.len() != 1 { return None; }
        let currency = items.str(0)?;
        if currency.is_empty() {
            return None;
        }
        let group = "dtnext_catalog_unavailable";
        let notice = "商品目录暂不可用，无法兑换";
        Some(GoodListOutcome {
            data: json!({
                "shopId": shop_id, "shopName": notice, "type": "SHOP_RARITY_GROUP",
                "price": { "id": currency, "count": 1, "type": "ACTIVITY_ITEM" },
                "startTime": window.start, "endTime": window.end, "allPriceDict": [],
                "shopGroup": {
                    (group): { "shopGroupId": group, "sortId": 1, "startTime": window.start,
                        "endTime": window.end, "lockDesc": notice, "shopGood": {}, "progressGoods": {} }
                }
            }),
            next_sync_time: NEXT_SYNC_TIME,
        })
    }

    pub fn shop_count(&self) -> usize {
        self.shops.len()
    }

    pub(crate) fn sandbox_points_room(&self, state: &mut PlayerState, shop_id: &str, now: i64) -> Option<i64> {
        let shop = self.catalog_at(shop_id, now)?;
        let ceiling = shop["allPriceDict"].as_array()?.iter()
            .filter_map(|row| Some((row["startTime"].as_i64()?, row["maxPrice"].as_i64()?)))
            .filter(|(start, _)| *start <= now)
            .max_by_key(|(start, _)| *start)
            .map_or(0, |(_, price)| price);
        let entry = state.get(&[ROOT, shop_id]).unwrap_or_else(|| json!({}));
        let entry = entry.as_object()?;
        let mut spent = 0i64;
        for group in shop["shopGroup"].as_object()?.values() {
            for (id, good) in group["shopGood"].object_entries() {
                let price = good["price"].i64_or_zero().max(0);
                spent = spent.saturating_add(price.saturating_mul(bought_count(entry, id).max(0)));
            }
            for (id, tiers) in group["progressGoods"].object_entries() {
                let (order, consumed) = progress_state(entry, id);
                for tier in tiers.array_items() {
                    if tier["order"].as_i64().is_some_and(|value| value < order || (value == order && consumed == 1)) {
                        spent = spent.saturating_add(tier["price"].i64_or_zero().max(0));
                    }
                }
            }
        }
        Some(ceiling.saturating_sub(spent)
            .saturating_sub(entry.field_i64("coin").unwrap_or(0).max(0)).max(0))
    }

    /// 商品列表只读；价格计划直接保留来源值，不能从商品售价重算。
    pub fn get_good_list(&self, shop_id: &str, now: i64) -> RuleResult<GoodListOutcome> {
        if self.disabled.contains(shop_id) {
            return Err(RuleError::bad_request("模板商店已在本期配置中禁用"));
        }
        let mut data = self.catalog_at(shop_id, now).cloned().or_bad_request("本期无此模板商店货架")?;
        // 原生用此值显示下一次扩充倒计时；没有未来分组时与已抓取响应一样为 -1。
        let next_sync_time = data.field_object("shopGroup")
            .into_iter()
            .flat_map(|groups| groups.values())
            .filter_map(|group| group.field_i64("startTime"))
            .filter(|start| *start > now)
            .min()
            .unwrap_or(NEXT_SYNC_TIME);
        if let Some(view) = data.as_object_mut() { view.remove("dtnextAct9d0Wallet"); view.remove("dtnextAct9d0ProgressCharacter"); view.remove("dtnextAct9d0DirectFurniture"); }
        Ok(GoodListOutcome {
            data,
            next_sync_time,
        })
    }

    pub(crate) fn preview_goods(&self, shop_id: &str, now: i64) -> Option<Value> {
        self.get_good_list(shop_id, now).ok().map(|outcome| outcome.data)
    }
}

#[derive(Debug, Clone)]
pub struct GoodListOutcome {
    pub data: Value,
    pub next_sync_time: i64,
}

fn keyed(value: &Value, key: &str) -> Map<String, Value> {
    if let Value::Object(map) = value {
        return map.clone();
    }
    value.array_items().enumerate().map(|(index, row)| {
        let id = row.field_str(key).map(str::to_owned).unwrap_or_else(|| index.to_string());
        let value = if key == "progressGoodId" {
            row.get("items").cloned().unwrap_or_else(|| json!([]))
        } else {
            row.clone()
        };
        (id, value)
    }).collect()
}

fn copy_fields(target: &mut Value, source: &Value, fields: &[&str]) {
    for &field in fields {
        if let Some(value) = source.get(field) {
            target[field] = value.clone();
        }
    }
}

fn normalize_shop(shop_id: &str, raw: &Value) -> Value {
    let mut shop = json!({"shopId": raw.field_str("shopId").unwrap_or(shop_id)});
    copy_fields(&mut shop, raw, &[
        "shopName", "type", "iconColorCodes", "buttonColorCodes", "dtnextAct9d0Wallet",
        "dtnextAct9d0ProgressCharacter", "dtnextAct9d0DirectFurniture",
    ]);
    shop["price"] = raw.get("price").cloned().unwrap_or_else(|| json!({"id": "", "count": 0, "type": ""}));
    copy_fields(&mut shop, raw, &["startTime", "endTime", "groupExtraData"]);
    shop["allPriceDict"] = raw.get("allPriceDict").cloned().unwrap_or_else(|| json!([]));
    let mut groups = Map::new();
    for (index, (fallback, group)) in keyed(&raw["shopGroup"], "shopGroupId").into_iter().enumerate() {
        let id = group.field_str("shopGroupId").map(str::to_owned)
            .unwrap_or_else(|| if fallback.is_empty() { index.to_string() } else { fallback });
        let mut row = json!({"shopGroupId": id});
        copy_fields(&mut row, &group, &["sortId", "preGroup", "bkgIconId", "lockDesc", "startTime", "endTime"]);
        row["shopGood"] = Value::Object(keyed(&group["shopGood"], "goodId"));
        row["progressGoods"] = Value::Object(keyed(&group["progressGoods"], "progressGoodId"));
        groups.insert(id, row);
    }
    shop["shopGroup"] = Value::Object(groups);
    shop["accumulativePrizeGoods"] = Value::Object(keyed(&raw["accumulativePrizeGoods"], "prizeId"));
    shop
}

fn purchase_entry(root: &mut Value, shop_id: &str) -> RuleResult<Map<String, Value>> {
    let shops = root.as_object_mut().or_internal("模板商店存档必须是对象")?;
    let mut entry = match shops.get_mut(shop_id).map(Value::take) {
        None => Map::new(),
        Some(Value::Object(entry)) => entry,
        _ => return Err(RuleError::internal("模板商店存档字段形状无效")),
    };
    if !entry.entry("coin").or_insert_with(|| json!(0)).is_i64()
        || !entry.entry("info").or_insert_with(|| json!([])).is_array()
        || !entry.entry("progressInfo").or_insert_with(|| json!({})).is_object()
    {
        return Err(RuleError::internal("模板商店存档字段形状无效"));
    }
    Ok(entry)
}

#[derive(Debug, Clone)]
pub struct TemplateShopPurchase {
    pub shop_id: String,
    pub good_id: String,
    pub count: i64,
}

#[derive(Debug, Clone)]
pub struct BuyOutcome {
    /// 原生 RewardItemModel，干员奖励包含同一次发放产生的 charGet。
    pub items: Vec<Value>,
}

fn purchase_rejected() -> RuleError {
    RuleError::bad_request("模板商店商品不可购买、已售罄或余额不足")
}

pub fn purchase_template_shop_good(
    player: PlayerEdit<'_>,
    package: Option<&Package>,
    tables: &TemplateShopTables,
    now: i64,
    purchase: &TemplateShopPurchase,
) -> RuleResult<BuyOutcome> {
    tables.buy_good(player.state, package, now, purchase, None)
}

impl TemplateShopTables {
    fn buy_good(
        &self,
        state: &mut PlayerState,
        package: Option<&Package>,
        now: i64,
        purchase: &TemplateShopPurchase,
        mut preview: Option<&mut preview::Quote>,
    ) -> RuleResult<BuyOutcome> {
        let shop_id = purchase.shop_id.as_str();
        let good_id = purchase.good_id.as_str();
        let count = purchase.count;
        if !(1..=i64::from(i32::MAX)).contains(&count) {
            return Err(purchase_rejected());
        }
        if matches!(shop_id, volcano_event::ORIGINAL_SHOP | volcano_event::RERUN_SHOP)
            && !volcano_event::entered(state)
        {
            return Err(purchase_rejected());
        }
        if matches!(shop_id, ACT19_ORIGINAL_SHOP_ID | ACT19_RERUN_SHOP_ID)
            && !crate::act19side::entered(state)
        {
            return Err(purchase_rejected());
        }
        let shop = self.catalog_at(shop_id, now).ok_or_else(purchase_rejected)?;
        let local_act9d0 = shop["dtnextAct9d0Wallet"].as_bool() == Some(true);
        let log_rejection = |phase| {
            if local_act9d0 { tracing::warn!(phase, "local act9d0 template shop purchase rejected"); }
        };
        if !shop_open(shop_id, shop, package, now) {
            log_rejection("shop_window");
            return Err(purchase_rejected());
        }
        let act9d0_edition = package.and_then(|package| {
            Some((package, crate::act9d0::edition_for_shop(package, shop_id, now)?))
        });
        if act9d0_edition.is_some_and(|(package, id)| !crate::act9d0::entered(state, package, id)) {
            log_rejection("unlock_stage");
            return Err(purchase_rejected());
        }
        let mainss_rewards = mainss::ShopRewards::for_shop(shop_id);
        if mainss_rewards.is_some() {
            let package = package.ok_or_else(purchase_rejected)?;
            if !crate::mainss::sync_shop(state, package, now, shop_id)? {
                return Err(purchase_rejected());
            }
        }
        if let Some((edition, _, _)) = act46side::CURRENCIES
            .into_iter()
            .find(|(_, shop, _)| *shop == shop_id)
        {
            if package.and_then(|package| crate::act46side::edition_at(package, now, true))
                != Some(edition)
                || !stage_cleared(state, crate::act46side::MAIN_ENTRY)
            {
                return Err(purchase_rejected());
            }
            crate::act46side::currency::sync(state, edition)?;
        }
        let story_shop = match package {
            Some(package) => match story_collection::prepare_shop(state, package, shop_id, now)? {
                ShopAccess::Closed => return Err(purchase_rejected()),
                ShopAccess::Open(id) => Some(id),
                ShopAccess::Unrelated => None,
            },
            None => None,
        };
        if shop_id == crate::act32side::SHOP {
            let package = package.filter(|package| crate::act32side::rewarding(package, now)).ok_or_else(purchase_rejected)?;
            if !crate::act32side::unlocked(state) {
                return Err(purchase_rejected());
            }
            crate::act32side::sync_currency(state, package, now)?;
        }
        let firework_edition = act38side::edition(shop_id);
        if let Some(edition) = firework_edition {
            if !crate::act38side::entry_unlocked(state)
                || !package.is_some_and(|package| {
                    crate::act38side::edition_at(package, now, true) == Some(edition)
                })
            {
                return Err(purchase_rejected());
            }
        }
        use crate::act21side::economy::{ORIGINAL_SHOP, RERUN_SHOP};
        if matches!(
            shop_id,
            ACT11D0_SHOP_ID
                | ACT5SRE_SHOP_ID
                | ORIGINAL_SHOP
                | RERUN_SHOP
                | lone_trail::ORIGINAL_SHOP
                | lone_trail::RERUN_SHOP
                | ACT29_ORIGINAL_SHOP_ID
                | ACT29_RERUN_SHOP_ID
                | act42side_economy::ORIGINAL_SHOP
                | act42side_economy::RERUN_SHOP
                | ACT44_ORIGINAL_SHOP_ID
                | ACT44_RERUN_SHOP_ID
                | act45side::SHOP_ID
        ) && !stage_cleared(state, "main_01-10")
        {
            return Err(purchase_rejected());
        }
        if shop_id == crate::act36side::SHOP
            && (!package.is_some_and(|package| crate::act36side::rewarding(package, now))
                || !crate::act36side::entered(state))
        {
            return Err(purchase_rejected());
        }
        if shop_id == crate::act36side::SHOP {
            crate::act36side::sync_coin(state)?;
        }
        if let Some(entry) = SideStory::for_shop(shop_id) {
            if !entry.can_purchase(state, package, now) {
                return Err(purchase_rejected());
            }
            entry.wallet.credit(state, 0)?;
        }
        let Some((group_id, group, good)) = find_good(shop, good_id) else {
            log_rejection("catalog_key");
            return Err(purchase_rejected());
        };
        if shop_id == crate::activity_checkin::year5::SHOP_ID {
            crate::activity_checkin::year5::refresh(state, crate::activity_checkin::year5::ID)?;
        }
        let mut root = state.get(&[ROOT]).unwrap_or_else(|| json!({}));
        let mut entry = purchase_entry(&mut root, shop_id)?;
        if !group_unlocked(&entry, shop, group_id, now) {
            log_rejection("group_lock");
            if let Some(view) = preview.as_deref_mut() {
                view.status = if group["endTime"].as_i64().is_some_and(|t| t > 0 && now > t) {
                    "分组已结束"
                } else if group["startTime"].as_i64().is_some_and(|t| t > now) {
                    "分组未开放"
                } else { "先兑完前一组" };
            }
            return Err(purchase_rejected());
        }
        if local_act9d0 {
            let Some((package, edition)) = package.and_then(|package| {
                self.local_act9d0_shop(Some(package), shop_id, now).map(|edition| (package, edition))
            }) else {
                log_rejection("wallet_edition");
                return Err(purchase_rejected());
            };
            if !local_act9d0_good_supported(package, edition, shop, group, good) {
                log_rejection("unsupported_good");
                return Err(purchase_rejected());
            }
        }
        let currency = crate::act44side::currency_for_shop(shop_id);
        let mut mirrors = Vec::new();
        let coin = if let Some(edition) = firework_edition {
            crate::act38side::currency_balance(state, edition)
        } else if let Some((activity_id, item_id)) = currency {
            crate::act44side::currency_balance(state, activity_id, item_id, shop_id)
        } else {
            mirrors = coin_mirrors(state, package, shop_id, now);
            let coin = entry
                .field_i64("coin").filter(|coin| *coin >= 0).or_internal("模板商店余额无效")?;
            for path in &mirrors {
                let path: Vec<&str> = path.iter().map(String::as_str).collect();
                RuleError::internal_if(state.get_i64(&path) != Some(coin), "模板商店与活动余额不一致")?;
            }
            coin
        };
        let mut rewards = Vec::new();
        if let Some(view) = preview.as_deref_mut() {
            view.balance = Some(coin);
            view.status = "条件未满足";
        }
        let (price, progress, bought) = match good.field_str("goodType") {
            Some("PROGRESS") => {
                // 原生阶梯详情每次只购买一档；info 不记录阶梯次数。
                if count != 1 {
                    return Err(purchase_rejected());
                }
                let progress_id = good.field_str("progressGoodId")
                    .filter(|id| !id.is_empty()).or_internal("模板商店阶梯 id 缺失")?;
                let tiers = group
                    .get("progressGoods")
                    .and_then(|map| map.get(progress_id))
                    .and_then(Value::as_array)
                    .filter(|tiers| !tiers.is_empty()).or_internal("模板商店阶梯定义缺失")?;
                if entry
                    .get("progressInfo")
                    .and_then(|map| map.get(progress_id))
                    .is_some_and(|record| {
                        record.field_i64("order").is_none()
                            || record.field_i64("count").is_none()
                    })
                {
                    return Err(RuleError::internal("模板商店阶梯存档无效"));
                }
                let (mut order, consumed) = progress_state(&entry, progress_id);
                if consumed != 0 {
                    if consumed == 1 {
                        if let Some(view) = preview.as_deref_mut() {
                            view.status = "已兑完";
                            view.redeemed = Some(tiers.len() as i64);
                            view.limit = view.redeemed;
                        }
                    }
                    return Err(purchase_rejected());
                }
                if firework_edition == Some(crate::act38side::ORIGINAL)
                    && progress_id == act38side::ERATO_PROGRESS
                {
                    order = order.max(act38side::erato_order(state));
                }
                // 按显式 order 查找，不依赖数组顺序或普通商品购买记录。
                let mut orders = std::collections::BTreeSet::new();
                for tier in tiers {
                    let order = tier.field_i64("order")
                        .filter(|order| (1..=i64::from(i32::MAX)).contains(order))
                        .or_internal("模板商店阶梯顺序无效")?;
                    RuleError::internal_if(!orders.insert(order), "模板商店阶梯顺序重复")?;
                }
                let tier = tiers
                    .iter()
                    .find(|tier| tier.field_i64("order") == Some(order)).ok_or_else(purchase_rejected)?;
                let next_order = orders
                    .range((std::ops::Bound::Excluded(order), std::ops::Bound::Unbounded))
                    .next()
                    .copied();
                let price = configured_price(tier)?;
                if let Some(view) = preview.as_deref_mut() {
                    view.redeemed = Some(orders.range(..order).count() as i64);
                    view.limit = Some(orders.len() as i64);
                    view.item = tier["item"]["id"].as_str().map(str::to_owned);
                    view.units = tier["item"]["count"].as_i64();
                }
                rewards.push(item_bundle(tier.get("item").or_internal("模板商店阶梯奖励缺失")?)?);
                (
                    price,
                    Some((
                        progress_id,
                        next_order.unwrap_or(order),
                        i64::from(next_order.is_none()),
                    )),
                    None,
                )
            }
            Some("NORMAL") => {
                let bought = bought_count(&entry, good_id);
                if let Some(view) = preview.as_deref_mut() {
                    view.redeemed = Some(bought);
                    view.limit = good["availCount"].as_i64().filter(|v| *v > 0);
                    if view.limit.is_some_and(|n| bought >= n) { view.status = "已兑完"; }
                }
                let total = bought
                    .checked_add(count)
                    .filter(|total| bought >= 0 && *total <= i64::from(i32::MAX)).ok_or_else(purchase_rejected)?;
                let avail = good.field_i64("availCount").or_internal("模板商店限购配置缺失")?;
                if avail > 0 && total > avail {
                    return Err(purchase_rejected());
                }
                let price = configured_price(good)?.checked_mul(count).ok_or_else(purchase_rejected)?;
                let mut reward = item_bundle(
                    good.get("item").or_internal("模板商店奖励缺失")?,
                )?;
                let skin = reward.item_type == "CHAR_SKIN";
                let unique_skin = skin && (matches!(shop_id,
                    ACT44_ORIGINAL_SHOP_ID | crate::arkodc::SHOP_ID | crate::act55side::SHOP)
                    || (firework_edition == Some(crate::act38side::ORIGINAL)
                        && reward.id == act38side::PERFUMER_SKIN));
                if mainss_rewards.as_ref().is_some_and(|shop| shop.owned(state, &reward))
                    || (unique_skin && count != 1)
                    || ((unique_skin || (skin && shop_id == act42side_economy::ORIGINAL_SHOP))
                        && crate::shop_buy::owns_skin(state, &reward.id))
                {
                    if let Some(view) = preview.as_deref_mut() { view.status = "已经拥有"; }
                    return Err(purchase_rejected());
                }
                if let Some(view) = preview.as_deref_mut() {
                    let bound = i64::from(i32::MAX);
                    let cap = if avail > 0 { avail.min(bound) } else { bound };
                    view.maximum = if unique_skin { 1 } else { (cap - bought).min(bound / reward.count) };
                }
                let amount = reward
                    .count
                    .checked_mul(count)
                    .filter(|n| *n <= i64::from(i32::MAX)).ok_or_else(purchase_rejected)?;
                let conversion = if shop_id == ACT12_RERUN_SHOP_ID && reward.item_type == "FURN" {
                    self.act12sre_furniture_conversion(&root, package, &reward, bought, amount)?
                } else {
                    None
                };
                reward.count = amount;
                if let Some((converted, tokens)) = conversion {
                    reward.count -= converted;
                    rewards.push(tokens);
                }
                if reward.count > 0 {
                    rewards.push(reward);
                }
                (price, None, Some(total))
            }
            _ => return Err(RuleError::internal("模板商店商品类型无效")),
        };
        if let Some(view) = preview.as_deref_mut() {
            view.price = Some(price);
            if price > 0 { view.maximum = view.maximum.min(coin / price); }
        }
        let Some(remaining) = coin.checked_sub(price).filter(|coin| *coin >= 0) else {
            log_rejection("wallet_balance");
            if let Some(view) = preview.as_deref_mut() { view.status = "余额不足"; }
            return Err(purchase_rejected());
        };
        if let [reward] = rewards.as_slice() {
            if reward.item_type == "FURN" {
                let content = || package.or_internal("复刻商店家具需要内容包");
                let converted = match shop_id {
                    ACT5SRE_SHOP_ID => Some(crate::act11d0::replicate_furniture(state, content()?, reward)?),
                    "shop_act20sre" => Some(crate::act20side::replicate_furniture(state, content()?, reward)?),
                    RERUN_SHOP => Some(crate::act21side::economy::replicate_furniture(state, content()?, reward)?),
                    lone_trail::RERUN_SHOP => Some(crate::act25side::replicate_furniture(state, content()?, reward)?),
                    volcano_event::RERUN_SHOP => Some(volcano_event::convert_furniture(state, content()?, reward)?),
                    ACT44_RERUN_SHOP_ID => Some(crate::act44side::replicate_reward(
                        state, content()?, crate::act44side::RERUN, reward,
                    )?),
                    _ => {
                        let edition = match shop_id {
                            ACT19_RERUN_SHOP_ID => Some(crate::act19side::RERUN),
                            ACT29_RERUN_SHOP_ID => Some(crate::act29side::RERUN),
                            act42side_economy::RERUN_SHOP => Some(act42side_economy::RERUN),
                            act46side::RERUN_SHOP => Some(crate::act46side::RERUN),
                            _ => firework_edition.filter(|id| *id == crate::act38side::RERUN),
                        };
                        edition.map(|id| dtnext_rules_core::reward::replicate_furniture(
                            state, content()?, id, reward,
                        )).transpose()?
                    }
                };
                if let Some(converted) = converted {
                    rewards = converted;
                }
            }
        }
        if shop_id == act13d5::RERUN_SHOP {
            if let Some(package) = package {
                rewards = rewards
                    .into_iter()
                    .flat_map(|reward| crate::act13d5::rerun_rewards(package, state, reward))
                    .collect();
            }
        }
        if let Some((package, edition)) = act9d0_edition {
            let mut converted = Vec::with_capacity(rewards.len());
            for reward in rewards {
                if reward.item_type == "FURN"
                    && dtnext_rules_core::reward::has_furniture_conversion(package, edition, &reward.id)
                {
                    converted.extend(dtnext_rules_core::reward::replicate_furniture(state, package, edition, &reward)?);
                } else {
                    converted.push(reward);
                }
            }
            rewards = converted;
        }
        act13side::convert_rewards(
            state,
            package,
            shop_id,
            self.shops.get(act13side::ORIGINAL),
            &mut rewards,
        )?;
        if shop_id == crate::act17side::REISSUE_SHOP && rewards.iter().any(|reward| reward.item_type == "FURN") {
            let package =
                package.or_internal("苦鳞酒馆的复刻家具需要内容包")?;
            rewards = rewards
                .iter()
                .flat_map(|reward| {
                    crate::act17side::convert_repeat_reward(
                        state,
                        package,
                        crate::act17side::REISSUE,
                        reward,
                    )
                })
                .collect();
        }
        if let Some(view) = preview {
            view.status = "可兑换";
            return Ok(BuyOutcome { items: Vec::new() });
        }
        let mainss_items = match (&mainss_rewards, package, rewards.as_slice()) {
            (Some(shop), Some(package), [reward]) => shop.grant(state, package, now, reward)?,
            _ => None,
        };
        let items = match mainss_items {
            Some(items) => items.iter().map(template_item).collect(),
            None => grant_template_rewards(state, package, now, &rewards)?,
        };
        if let Some((id, order, consumed)) = progress {
            store_progress(&mut entry, id, order, consumed);
        }
        if let Some(total) = bought {
            record_bought(&mut entry, good_id, total);
        }
        entry.insert("coin".to_string(), json!(remaining));
        state.set_value(&[ROOT, shop_id], Value::Object(entry))?;
        if let Some((activity_id, item_id)) = currency {
            state.inventory_set(item_id, remaining)?;
            state.set_i64(&["activity", "TYPE_ACT44SIDE", activity_id, "coin"], remaining)?;
        }
        if let Some(edition) = firework_edition {
            crate::act38side::sync_currency(state, edition)?;
        }
        if firework_edition == Some(crate::act38side::ORIGINAL)
            && progress.is_some_and(|(id, _, _)| id == act38side::ERATO_PROGRESS)
        {
            refresh_firework_exchange(state)?;
        }
        for path in mirrors {
            let path: Vec<&str> = path.iter().map(String::as_str).collect();
            state.set_i64(&path, remaining)?;
        }
        let medals = crate::medal_progress::record_shop_spend_medals(state, package, now, shop_id, price)?;
        crate::system_push::enqueue_medals(state, medals)?;
        if let (Some(package), Some(activity_id)) = (package, story_shop) {
            crate::system_push::settle_activity_medals(state, package, now, activity_id)?;
        }
        crate::journey_receipts::record(state, crate::journey_receipts::Receipt {
            at: now, kind: "shop".into(), subject: format!("{shop_id}/{good_id}"),
            action: format!("兑换 {count} 份 · 消耗 {price}"),
            amounts: vec![("活动代币".into(),coin,remaining)],
            gifts: items.iter().filter_map(|row| Some((
                row["id"].as_str()?.to_owned(), row["count"].as_i64()?,
            ))).collect(),
            ..Default::default()
        })?;
        Ok(BuyOutcome { items })
    }

    fn act12sre_furniture_conversion(
        &self,
        root: &Value,
        package: Option<&Package>,
        furniture: &RewardBundle,
        bought: i64,
        amount: i64,
    ) -> RuleResult<Option<(i64, RewardBundle)>> {
        let history = some_or!(root.get(ACT12_ORIGINAL_SHOP_ID).and_then(Value::as_object), return Ok(None));
        let groups = self
            .shops
            .get(ACT12_ORIGINAL_SHOP_ID)
            .and_then(|shop| shop.get("shopGroup"))
            .and_then(Value::as_object).or_internal("多索雷斯假日原版商店目录缺失")?;
        let original = groups
            .values()
            .filter_map(|group| group.field_object("shopGood"))
            .flat_map(|goods| goods.iter())
            .find_map(|(good_id, good)| {
                let item = good.get("item")?;
                (item.field_str("id") == Some(furniture.id.as_str())
                    && item.field_str("type") == Some("FURN"))
                .then_some((good_id, item))
            });
        let (good_id, original_item) = some_or!(original, return Ok(None));
        let historical = bought_count(history, good_id)
            .min(i64::from(i32::MAX))
            .max(0)
            * item_bundle(original_item)?.count;
        let rerun_units = bought * furniture.count;
        if historical <= rerun_units {
            return Ok(None);
        }

        let package =
            package.or_internal("多索雷斯复刻家具兑换需要内容包")?;
        let entries = replication_entries(package, "act12sre").or_internal("多索雷斯复刻兑换配置缺失")?;
        let (row, item) = some_or!(matching_replication_items(entries, &furniture.id).next(), return Ok(None));
        // 兑换表的家具数量是可转换上限，每件单独使用表中对应的情报凭证数量。
        let max_units = item
            .i64("Count").filter(|count| *count > 0).or_internal("多索雷斯复刻家具兑换数量无效")?;
        let converted = (historical.min(max_units) - rerun_units).clamp(0, amount);
        if converted == 0 {
            return Ok(None);
        }
        let token = row.table("ReplicateTokenItem").or_internal("多索雷斯复刻情报凭证配置缺失")?;
        let mut tokens = replication_voucher(package, token).or_internal("多索雷斯复刻情报凭证配置无效")?;
        tokens.count = tokens
            .count
            .checked_mul(converted)
            .filter(|count| (1..=i64::from(i32::MAX)).contains(count))
            .or_internal("多索雷斯复刻情报凭证配置无效")?;
        Ok(Some((converted, tokens)))
    }
}

fn replication_voucher(package: &Package, token: Record<'_>) -> Option<RewardBundle> {
    let reward = RewardBundle::from_record(package, token);
    (reward.id == "REP_COIN" && reward.item_type == "REP_COIN" && reward.count > 0)
        .then_some(reward)
}

fn find_good<'a>(shop: &'a Value, good_id: &str) -> Option<(&'a str, &'a Value, &'a Value)> {
    shop["shopGroup"].object_entries().find_map(|(id, group)| {
        Some((id.as_str(), group, group["shopGood"].get(good_id)?))
    })
}

/// 活动按 BasicInfo.RewardEndTime 截止兑换。复刻可能共用 TemplateShopId，任一期开放即可营业。
struct ShopWindows {
    windows: HashMap<String, Vec<ShopWindow>>,
}

impl ShopWindows {
    fn unique_open(&self, shop_id: &str, now: i64) -> Option<&ShopWindow> {
        let mut open = self.windows.get(shop_id)?.iter()
            .filter(|window| window.start <= now && now <= window.end && window.end > 0);
        let first = open.next()?;
        open.next().is_none().then_some(first)
    }
}

struct ShopWindow {
    start: i64,
    end: i64,
    activity_id: String,
    activity_type: String,
}

fn shop_windows(package: Option<&Package>) -> Option<Arc<ShopWindows>> {
    let package = package?;
    let root = package.root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)?;
    let list = root.list("BasicInfo")?;
    Some(package.cached_projection(|| {
        let mut windows: HashMap<String, Vec<ShopWindow>> = HashMap::new();
        for entry in list.records() {
            let value = some_or!(entry.table("Value"), continue);
            let shop_id = some_or!(value.nonempty_str("TemplateShopId"), continue);
            let start = value.i64_or_zero("StartTime");
            if start <= 0 {
                continue;
            }
            let end = match value.i64_or_zero("RewardEndTime") {
                0 => value.i64_or_zero("EndTime"),
                end => end,
            };
            windows
                .entry(shop_id.to_string())
                .or_default()
                .push(ShopWindow {
                    start,
                    end,
                    activity_id: value
                        .str("Id")
                        .or_else(|| entry.str("Key"))
                        .unwrap_or("")
                        .to_string(),
                    activity_type: value
                        .i64("Type")
                        .and_then(|ty| package.enum_name(dtnext_data::enums::ACTIVITY_TYPE, ty))
                        .unwrap_or("")
                        .to_string(),
                });
        }
        ShopWindows { windows }
    }))
}

fn shop_open(shop_id: &str, shop: &Value, package: Option<&Package>, now: i64) -> bool {
    if let Some(package) = package {
        let edition = match shop_id {
            ACT19_ORIGINAL_SHOP_ID => Some(crate::act19side::ORIGINAL),
            ACT19_RERUN_SHOP_ID => Some(crate::act19side::RERUN),
            _ => None,
        };
        if let Some(edition) = edition {
            return crate::act19side::edition_at(package, now, true) == Some(edition);
        }
    }
    if let Some(index) = shop_windows(package) {
        if let Some(list) = index.windows.get(shop_id) {
            return list
                .iter()
                .any(|window| now >= window.start && (window.end <= 0 || now <= window.end));
        }
    }
    shop_time_open(shop, now)
}

fn shop_time_open(shop: &Value, now: i64) -> bool {
    let start = shop["startTime"].i64_or_zero();
    let end = shop["endTime"].i64_or_zero();
    (start <= 0 || now >= start) && (end <= 0 || now <= end)
}

fn coin_mirrors(
    state: &mut PlayerState,
    package: Option<&Package>,
    shop_id: &str,
    now: i64,
) -> Vec<Vec<String>> {
    let mut paths = Vec::new();
    let mut include = |path: &[&str]| {
        if state.contains(path) {
            paths.push(path.iter().map(|field| (*field).to_owned()).collect::<Vec<_>>());
        }
    };
    if let Some(path) = crate::act25side::coin_mirror(shop_id) {
        include(&path);
    }
    if let Some(entry) = SideStory::for_shop(shop_id) {
        include(&entry.wallet.activity_coin);
    }
    let index = some_or!(shop_windows(package), return paths);
    let windows = some_or!(index.windows.get(shop_id), return paths);
    for window in windows {
        if window.activity_id.is_empty()
            || window.activity_type.is_empty()
            || now < window.start
            || (window.end > 0 && now > window.end)
        {
            continue;
        }
        let ty = window.activity_type.as_str();
        let id = window.activity_id.as_str();
        if ty == "TYPE_ACT20SIDE" {
            include(&["activity", ty, id, "actBase", "actCoin"]);
        }
        if ty == "TYPE_ACT13SIDE" {
            include(&["activity", ty, id, "token"]);
        } else {
            include(&["activity", ty, id, "coin"]);
            include(&["activity", ty, id, "actCoin"]);
        }
    }
    paths.sort();
    paths.dedup();
    paths
}

/// 组开放后仍须买完 preGroup，对应 lockDesc 的「购买完前一阶段解锁新奖励」。
fn group_unlocked(entry: &Map<String, Value>, shop: &Value, group_id: &str, now: i64) -> bool {
    let groups = some_or!(shop.field_object("shopGroup"), return false);
    let group = some_or!(groups.get(group_id), return false);
    if !shop_time_open(group, now) {
        return false;
    }
    group.field_str("preGroup").filter(|id| !id.is_empty())
        .is_none_or(|id| groups.get(id).is_some_and(|group| group_purchased_out(entry, group)))
}

/// NORMAL 需买满正限额，PROGRESS 需停在最大 order 且 count=1。
fn group_purchased_out(entry: &Map<String, Value>, group: &Value) -> bool {
    let goods = some_or!(group.field_object("shopGood"), return false);
    goods.iter().all(|(good_id, good)| {
        let id = good["progressGoodId"].str_or_empty();
        if good["goodType"] == "PROGRESS" && !id.is_empty() {
            let last = group["progressGoods"][id].array_items()
                .filter_map(|tier| tier.field_i64("order")).max().unwrap_or(0);
            last > 0 && progress_state(entry, id) == (last, 1)
        } else {
            let avail = good["availCount"].i64_or_zero();
            avail <= 0 || bought_count(entry, good_id) >= avail
        }
    })
}

fn bought_count(entry: &Map<String, Value>, good_id: &str) -> i64 {
    entry.field_array("info").into_iter().flatten()
        .find(|record| record.field_str("id") == Some(good_id))
        .and_then(|record| record.field_i64("count")).unwrap_or(0)
}

fn record_bought(entry: &mut Map<String, Value>, good_id: &str, total: i64) {
    let list = entry.get_mut("info").and_then(Value::as_array_mut).expect("validated purchase history");
    if let Some(row) = list.iter_mut().find(|row| row.field_str("id") == Some(good_id)) {
        row["count"] = json!(total);
    } else {
        list.push(json!({ "id": good_id, "count": total }));
    }
}

fn progress_state(entry: &Map<String, Value>, progress_id: &str) -> (i64, i64) {
    let record = some_or!(entry.get("progressInfo").and_then(|map| map.get(progress_id)), return (1, 0));
    (record.field_i64("order").unwrap_or(1), record["count"].i64_or_zero())
}

fn store_progress(entry: &mut Map<String, Value>, progress_id: &str, order: i64, extra: i64) {
    let progress = entry.get_mut("progressInfo").expect("validated progress history");
    progress[progress_id] = json!({ "order": order, "count": extra });
}

/// 商品数值缺失或为负属于配置错误，不能降为免费商品。
fn configured_price(value: &Value) -> RuleResult<i64> {
    value.field_i64("price").filter(|price| *price >= 0).or_internal("模板商店价格缺失或无效")
}

/// The local catalog may only extend normal stock with evidence-backed FBO
/// furniture conversions and a declared character's native potential ladder.
fn local_act9d0_good_supported(
    package: &Package, edition: &str, shop: &Value, group: &Value, good: &Value,
) -> bool {
    match good["goodType"].as_str() {
        Some("NORMAL") => {
            let reward = &good["item"];
            let Some(id) = reward["id"].as_str().filter(|id| Some(*id) != shop["price"]["id"].as_str()) else {
                return false;
            };
            match reward["type"].as_str() {
                Some("MATERIAL" | "GOLD" | "CARD_EXP" | "TKT_GACHA") => true,
                Some("FURN") => {
                    if shop["dtnextAct9d0DirectFurniture"].as_bool() == Some(true) {
                        // First-run catalogs grant the real furniture. Never use this opt-in
                        // for an edition with its own duplicate-conversion definition.
                        use dtnext_rules_core::tables::{BUILDING_ROOT_CLASS, BUILDING_TABLE};
                        return package.record("replicate_table", "Replications", edition).is_none()
                            && reward["count"].as_i64() == Some(1)
                            && good["availCount"].as_i64() == Some(1)
                            && package.root_record(BUILDING_TABLE, BUILDING_ROOT_CLASS)
                                .and_then(|root| root.table("CustomData"))
                                .and_then(|custom| custom.list("Furnitures"))
                                .and_then(|rows| rows.find_by_str("Key", id))
                                .and_then(|row| row.table("Value"))
                                .is_some_and(|furn| furn.str("Id") == Some(id));
                    }
                    let Some(replication) = replication_entries(package, edition) else { return false; };
                    let mut rows = matching_replication_items(replication, id);
                    let Some((row, item)) = rows.next() else { return false; };
                    let Some(replacement) = row.table("ReplicateTokenItem") else { return false; };
                    let item_type = |record: Record<'_>| record.i64("Type")
                        .and_then(|ty| package.enum_name(dtnext_rules_core::item::ITEM_TYPE_ENUM, ty));
                    rows.next().is_none()
                        && reward["count"].as_i64() == Some(1)
                        && item.i64("Count").is_some_and(|limit| limit > 0 && Some(limit) == good["availCount"].as_i64())
                        && item_type(item) == Some("FURN")
                        && replacement.str("Id") == Some("REP_COIN")
                        && item_type(replacement) == Some("REP_COIN")
                        && replacement.i64("Count").is_some_and(|value| value > 0)
                }
                _ => false,
            }
        }
        Some("PROGRESS") => {
            let Some(character) = shop["dtnextAct9d0ProgressCharacter"].as_str()
                .and_then(|id| package.record(CHARACTER_TABLE, CHARS_CONTAINER, id)) else { return false; };
            let Some(potential) = character.nonempty_str("PotentialItemId") else { return false; };
            let Some(max) = character.i64("MaxPotentialLevel").filter(|n| *n > 0) else { return false; };
            let Some(tiers) = good["progressGoodId"].as_str()
                .and_then(|id| group["progressGoods"][id].as_array()) else { return false; };
            dtnext_rules_core::item::item_type_name(package, potential).as_deref() == Some("MATERIAL")
                && i64::try_from(tiers.len()).ok() == Some(max)
                && tiers.iter().enumerate().all(|(index, tier)| {
                    tier["order"].as_i64() == Some(index as i64 + 1)
                        && tier["price"].as_i64().is_some_and(|price| price > 0)
                        && tier["item"]["id"].as_str() == Some(potential)
                        && tier["item"]["type"].as_str() == Some("MATERIAL")
                        && tier["item"]["count"].as_i64() == Some(1)
                })
        }
        _ => false,
    }
}

fn item_bundle(item: &Value) -> RuleResult<RewardBundle> {
    let id = item.field_str("id").filter(|id| !id.is_empty()).or_internal("模板商店物品 id 缺失")?;
    let ty = item.field_str("type").filter(|ty| !ty.is_empty()).or_internal("模板商店物品类型缺失")?;
    let count = item.field_i64("count")
        .filter(|count| (1..=i64::from(i32::MAX)).contains(count))
        .or_internal("模板商店物品数量缺失或无效")?;
    Ok(RewardBundle::new(id, count, ty))
}

fn template_item(item: &GrantedItem) -> Value {
    json!({"id":item.id,"type":item.ty,"count":item.count})
}

pub(crate) fn grant_template_rewards(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    rewards: &[RewardBundle],
) -> RuleResult<Vec<Value>> {
    let mut items = Vec::new();
    for reward in rewards {
        if reward.item_type == "CHAR" {
            let package =
                package.or_internal("模板商店干员奖励需要内容包")?;
            RuleError::internal_if(
                reward.count > 8 || package.record(CHARACTER_TABLE, CHARS_CONTAINER, &reward.id).is_none(),
                "模板商店干员奖励无效",
            )?;
            for _ in 0..reward.count {
                let received =
                    crate::char_grant::grant_char(state, package, now, &reward.id, "NORMAL")?;
                let item_get: Vec<_> = received.items.iter().map(template_item).collect();
                items.push(json!({
                    "id":reward.id,"type":reward.item_type,"count":1,
                    "charGet":{
                        "charInstId":received.char_inst_id,"charId":received.char_id,
                        "isNew":received.is_new,"itemGet":item_get,"potent":received.potent,
                    },
                }));
            }
        } else if reward.item_type == "NAME_CARD_SKIN" {
            let valid = package.and_then(|pkg| pkg.root_record(DISPLAY_META_TABLE, DISPLAY_META_CLASS))
                .and_then(|root| root.table("NameCardV2Data"))
                .is_some_and(|data| data.records("SkinData").any(|row|
                    row.str("Key") == Some(reward.id.as_str()) && row.table("Value").is_some()));
            RuleError::internal_if(reward.count != 1 || !valid, "模板商店名片皮肤定义无效")?;
            // 原生拥有判定使用 unlock；progress 是可空的解锁任务进度，保留已有记录。
            let path = ["nameCardStyle", "skin", "state", &reward.id, "progress"];
            state.set_value(&["nameCardStyle", "skin", "state", &reward.id, "unlock"], json!(true))?;
            if !state.contains(&path) {
                state.set_value(&path, Value::Null)?;
            }
            items.push(json!({"id":reward.id,"type":reward.item_type,"count":1}));
        } else {
            let granted = super::shop_items::grant_rewards(state, package, now, std::slice::from_ref(reward))?;
            items.extend(granted.iter().map(template_item));
        }
    }
    Ok(items)
}
