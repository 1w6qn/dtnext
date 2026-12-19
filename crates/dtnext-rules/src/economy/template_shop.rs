//! 模板商店的目录、限购与活动余额同步。
//! 客户端依据：PC 2.7.91 dump.cs:751085–751133 的 TemplateGet/BuyGood DTO，
//! 以及 reference/tmp/templateShop/getGoodList/1020.json、buyGood/1021.json 历史官服载荷。
//! - 目录从配置源 templateShop.json 读取；只有 shop_act39side 已与上述目录捕获逐字段核对，
//!   其他店仍受旧目录的版本与价格证据限制，不把第三方数据当作官方定价。
//! - 八月集市的价格与库存依照 PRTS 首开及复刻货单。缺完整目录时按货单顺序编号，
//!   与历史存档可见的商品键和 `char_folnic_progress` 对齐。
//! - 苦鳞酒馆的活动目录缺失时，按历史存档与 PRTS 的库存和价格表恢复。
//! - 首开甜梦会堂按 PRTS「众生行记」r448226 的价格和库存恢复，商品键沿用复刻编号形式。
//! allPriceDict.maxPrice 含义未证实，保留原值。PROGRESS 按独立的 progressInfo 逐档购买。
//! - 营业窗口与活动映射使用 BasicInfo.TemplateShopId/Type/Id；同步现存 coin/actCoin，
//!   两处余额不一致时拒绝。特典中古市场按抽选券库存结算，购买时同步活动与商店余额。
//!   狂欢夜集市以商店余额为准，购买后更新活动余额。
//!   无活动映射的店使用目录窗口。
//! - 离解复合缺外置货单时按公开活动货单补齐；三期主线活动商店按来源期限发小样。

mod authored;
mod act13side;
mod act19side;
mod act25side;
mod act29side;
pub(crate) mod act38side;
mod act55side;
mod act44side;
mod act45side;
pub(crate) mod act46side;
mod mainss;
mod preview;

pub use act38side::refresh_firework_exchange;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use dtnext_data::{Package, Record};
use dtnext_rules_core::activity::{act13d5, act25side as lone_trail};
use dtnext_rules_core::activity::story_collection::{self, ShopAccess};
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
use dtnext_rules_core::tables::{
    DISPLAY_META_CLASS, DISPLAY_META_TABLE, ACTIVITY_TABLE, ACTIVITY_CLASS,
};
use dtnext_rules_core::reward::{matching_replication_items, replication_entries, RewardBundle};
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::act27side::event as volcano_event;
use crate::act42side::economy as act42side_economy;
use crate::activities::shared::sidestory::SideStory;
use crate::medal_events::MedalEvents;
use crate::{ConfigBlobs, PlayerEdit, RuleError};

mod casimir;

mod deepsea;
mod volcano;

const FILE_TEMPLATE_SHOP: &str = "templateShop.json";
/// 存档分区。
pub const ROOT: &str = "tshop";
/// 历史 WAL 的枢纽店币镜像；新请求通过内容包活动映射。
const ACT11D0_SHOP_ID: &str = "shop_act11d0";
const ACT5SRE_SHOP_ID: &str = "shop_act5sre";
const ACT12_ORIGINAL_SHOP_ID: &str = "shop_act12side";
const ACT12_RERUN_SHOP_ID: &str = "shop_act12sre";
/// 没有未来扩充时的同步时间（历史官服响应为 -1）。
const NEXT_SYNC_TIME: i64 = -1;

/// 模板商店静态表。营业窗口以内容包活动时间为准，外置表 startTime/endTime 仅兜底。
#[derive(Debug, Clone)]
pub struct TemplateShopTables {
    shops: Map<String, Value>,
}

impl TemplateShopTables {
    /// 未提供模板商店配置时使用内置商店。
    pub fn from_source(src: &ConfigBlobs) -> Result<Self, RuleError> {
        let Some(bytes) = src.get(FILE_TEMPLATE_SHOP) else {
            return Ok(Self::default());
        };
        let raw: Value = dtnext_json::from_slice(bytes).map_err(|err| {
            RuleError::internal(format!("解析模板商店表失败 {FILE_TEMPLATE_SHOP}: {err}"))
        })?;
        Ok(Self::from_value(&raw))
    }

    /// 从已解析的 JSON 构造（数组/字典双形态归一）。
    pub fn from_value(raw: &Value) -> Self {
        let mut shops = act13side::builtin_shops();
        act44side::add_fallbacks(&mut shops);
        shops.insert(mainss::EP15_SHOP.to_owned(), mainss::ep15_catalog());
        if let Some(entries) = raw.as_object() {
            for (shop_id, entry) in entries {
                if entry.is_null() && shops.contains_key(shop_id) {
                    continue;
                }
                shops.insert(shop_id.clone(), normalize_shop(shop_id, entry));
            }
        }
        for shop_id in [act13d5::ORIGINAL_SHOP, act13d5::RERUN_SHOP] {
            shops
                .entry(shop_id.to_string())
                .or_insert_with(|| casimir::catalog(shop_id));
        }
        deepsea::add_fallbacks(&mut shops);
        act19side::add_fallbacks(&mut shops);
        act25side::add_fallbacks(&mut shops);
        shops
            .entry(volcano_event::ORIGINAL_SHOP)
            .or_insert_with(volcano::catalog);
        shops
            .entry(act29side::ORIGINAL_SHOP.to_owned())
            .or_insert_with(act29side::original_catalog);
        shops
            .entry(act45side::SHOP_ID)
            .or_insert_with(act45side::catalog);
        shops
            .entry(act46side::RERUN_SHOP.to_owned())
            .or_insert_with(|| normalize_shop(act46side::RERUN_SHOP, &act46side::rerun_catalog()));
        shops
            .entry(crate::act55side::SHOP)
            .or_insert_with(act55side::catalog);
        let historical: Map<String, Value> =
            dtnext_json::from_str(include_str!("../../../../data/act9d0/shops.json"))
                .expect("内置别传商店货单");
        for (shop_id, entry) in historical {
            let normalized = normalize_shop(&shop_id, &entry);
            shops.entry(shop_id).or_insert(normalized);
        }
        Self { shops }
    }

    /// Verify the local catalog against the live Act9d0 edition and its token.
    pub fn local_act9d0_shop<'a>(
        &self, package: Option<&'a Package>, shop_id: &str, now: i64,
    ) -> Option<&'a str> {
        let shop = self.shops.get(shop_id)?;
        if shop["dtnextAct9d0Wallet"].as_bool() != Some(true) { return None; }
        let package = package?;
        let index = shop_windows(Some(package))?;
        let mut open = index.windows.get(shop_id)?.iter()
            .filter(|window| window.start <= now && now <= window.end && window.end > 0);
        let window = open.next()?;
        if open.next().is_some() || window.activity_type != crate::act9d0::TYPE { return None; }
        let edition = crate::act9d0::edition_for_shop(package, shop_id, now)?;
        if edition != window.activity_id { return None; }
        let token = crate::act9d0::token(package, edition)?;
        let items = package.record_string_list(ACTIVITY_TABLE, "ActivityItems", edition)?;
        (items.len() == 1 && items.str(0) == Some(token) && shop["price"]["id"].as_str() == Some(token)
            && dtnext_rules_core::item::item_type_name(package, token).as_deref() == Some("ACTIVITY_ITEM"))
            .then_some(edition)
    }

    pub fn project_act9d0_shop_window(
        &self, package: Option<&Package>, shop_id: &str, now: i64, outcome: &mut GoodListOutcome,
    ) {
        if self.local_act9d0_shop(package, shop_id, now).is_none() { return; }
        let Some(index) = shop_windows(package) else { return; };
        let Some(window) = index.windows.get(shop_id).and_then(|windows| windows.iter()
            .find(|window| window.start <= now && now <= window.end && window.end > 0)) else { return; };
        outcome.data["startTime"] = json!(window.start);
        outcome.data["endTime"] = json!(window.end);
    }

    /// Render a known live activity whose catalog has not been installed. This
    /// response-only view never enters the catalog used by the purchase path.
    pub fn unavailable_activity_list(
        &self, package: Option<&Package>, shop_id: &str, now: i64,
    ) -> Option<GoodListOutcome> {
        if self.shops.contains_key(shop_id) {
            return None;
        }
        let package = package?;
        let index = shop_windows(Some(package))?;
        let mut active = index.windows.get(shop_id)?.iter()
            .filter(|window| window.start <= now && now <= window.end && window.end > 0);
        let window = active.next()?;
        if active.next().is_some() {
            return None;
        }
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

    /// 已加载商店数。
    pub fn shop_count(&self) -> usize {
        self.shops.len()
    }

    pub(crate) fn sandbox_points_room(&self, state: &mut PlayerState, shop_id: &str, now: i64) -> Option<i64> {
        let shop = self.shops.get(shop_id)?;
        let ceiling = shop["allPriceDict"].as_array()?.iter()
            .filter_map(|row| Some((row["startTime"].as_i64()?, row["maxPrice"].as_i64()?)))
            .filter(|(start, _)| *start <= now)
            .max_by_key(|(start, _)| *start)
            .map_or(0, |(_, price)| price);
        let entry = state.get(&[ROOT, shop_id]).unwrap_or_else(|| json!({}));
        let entry = entry.as_object()?;
        let mut spent = 0i64;
        for group in shop["shopGroup"].as_object()?.values() {
            for (id, good) in group["shopGood"].as_object().into_iter().flatten() {
                let price = good["price"].as_i64().unwrap_or(0).max(0);
                spent = spent.saturating_add(price.saturating_mul(bought_count(entry, id).max(0)));
            }
            for (id, tiers) in group["progressGoods"].as_object().into_iter().flatten() {
                let (order, consumed) = progress_state(entry, id);
                for tier in tiers.as_array().into_iter().flatten() {
                    if tier["order"].as_i64().is_some_and(|value| value < order || (value == order && consumed == 1)) {
                        spent = spent.saturating_add(tier["price"].as_i64().unwrap_or(0).max(0));
                    }
                }
            }
        }
        Some(ceiling.saturating_sub(spent)
            .saturating_sub(entry.get("coin").and_then(Value::as_i64).unwrap_or(0).max(0)).max(0))
    }

    /// 商品列表只读；价格计划直接保留来源值，不能从商品售价重算。
    pub fn get_good_list(&self, shop_id: &str, now: i64) -> Result<GoodListOutcome, RuleError> {
        let mut data = self
            .shops
            .get(shop_id)
            .cloned()
            .ok_or_else(|| RuleError::bad_request("未知模板商店"))?;
        // 原生用此值显示下一次扩充倒计时；没有未来分组时与已抓取响应一样为 -1。
        let next_sync_time = data
            .get("shopGroup")
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(|groups| groups.values())
            .filter_map(|group| group.get("startTime").and_then(Value::as_i64))
            .filter(|start| *start > now)
            .min()
            .unwrap_or(NEXT_SYNC_TIME);
        if let Some(view) = data.as_object_mut() { view.remove("dtnextAct9d0Wallet"); view.remove("dtnextAct9d0ProgressCharacter"); view.remove("dtnextAct9d0DirectFurniture"); }
        Ok(GoodListOutcome {
            data,
            next_sync_time,
        })
    }
}

impl crate::ShopPreview for TemplateShopTables {
    fn preview_goods(&self, shop_id: &str, now: i64) -> Option<Value> {
        self.get_good_list(shop_id, now).ok().map(|outcome| outcome.data)
    }
}

impl Default for TemplateShopTables {
    fn default() -> Self {
        Self::from_value(&Value::Null)
    }
}

/// 商品列表结果。
#[derive(Debug, Clone)]
pub struct GoodListOutcome {
    pub data: Value,
    pub next_sync_time: i64,
}

/// 字典/数组双形态归一：数组按 key_field 取键（缺失时用下标）。
fn keyed(value: Option<&Value>, key_field: &str) -> Map<String, Value> {
    let mut out = Map::new();
    match value {
        Some(Value::Object(map)) => {
            for (key, item) in map {
                out.insert(key.clone(), item.clone());
            }
        }
        Some(Value::Array(items)) => {
            for (index, item) in items.iter().enumerate() {
                let key = item
                    .get(key_field)
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| index.to_string());
                out.insert(key, item.clone());
            }
        }
        _ => {}
    }
    out
}

/// 档位表归一：数组形态元素包一层 {progressGoodId, items}，取 items。
fn progress_tiers(value: Option<&Value>) -> Map<String, Value> {
    match value {
        Some(Value::Array(items)) => {
            let mut out = Map::new();
            for (index, item) in items.iter().enumerate() {
                let key = item
                    .get("progressGoodId")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| index.to_string());
                let tiers = item
                    .get("items")
                    .cloned()
                    .unwrap_or_else(|| Value::Array(Vec::new()));
                out.insert(key, tiers);
            }
            out
        }
        Some(Value::Object(map)) => map.clone(),
        _ => Map::new(),
    }
}

/// 单家商店归一，保留商品与累计消费奖励目录。
fn normalize_shop(shop_id: &str, raw: &Value) -> Value {
    let mut shop = Map::new();
    let normalized_id = raw.get("shopId").and_then(Value::as_str).unwrap_or(shop_id);
    shop.insert("shopId".to_string(), json!(normalized_id));
    for field in ["shopName", "type", "iconColorCodes", "buttonColorCodes", "dtnextAct9d0Wallet", "dtnextAct9d0ProgressCharacter", "dtnextAct9d0DirectFurniture"] {
        if let Some(value) = raw.get(field) {
            shop.insert(field.to_string(), value.clone());
        }
    }
    let price = raw
        .get("price")
        .cloned()
        .unwrap_or_else(|| json!({ "id": "", "count": 0, "type": "" }));
    shop.insert("price".to_string(), price);
    for field in ["startTime", "endTime", "groupExtraData"] {
        if let Some(value) = raw.get(field) {
            shop.insert(field.to_string(), value.clone());
        }
    }
    shop.insert(
        "allPriceDict".to_string(),
        raw.get("allPriceDict")
            .cloned()
            .unwrap_or_else(|| json!([])),
    );
    let mut groups = Map::new();
    for (index, (fallback_id, group)) in keyed(raw.get("shopGroup"), "shopGroupId")
        .into_iter()
        .enumerate()
    {
        let mut normalized = Map::new();
        let group_key = group
            .get("shopGroupId")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| {
                if fallback_id.is_empty() {
                    index.to_string()
                } else {
                    fallback_id
                }
            });
        normalized.insert("shopGroupId".to_string(), json!(group_key.clone()));
        for field in [
            "sortId",
            "preGroup",
            "bkgIconId",
            "lockDesc",
            "startTime",
            "endTime",
        ] {
            if let Some(value) = group.get(field) {
                normalized.insert(field.to_string(), value.clone());
            }
        }
        normalized.insert(
            "shopGood".to_string(),
            Value::Object(keyed(group.get("shopGood"), "goodId")),
        );
        normalized.insert(
            "progressGoods".to_string(),
            Value::Object(progress_tiers(group.get("progressGoods"))),
        );
        groups.insert(group_key, Value::Object(normalized));
    }
    shop.insert("shopGroup".to_string(), Value::Object(groups));
    shop.insert(
        "accumulativePrizeGoods".to_string(),
        Value::Object(keyed(raw.get("accumulativePrizeGoods"), "prizeId")),
    );
    Value::Object(shop)
}

/// 取/建 tshop.{shopId} 条目并补齐 coin/info/progressInfo 形状。
fn shop_entry<'a>(root: &'a mut Value, shop_id: &str) -> &'a mut Map<String, Value> {
    if !root.is_object() {
        *root = Value::Object(Map::new());
    }
    let object = root.as_object_mut().expect("tshop root object");
    let entry = object
        .entry(shop_id.to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if !entry.is_object() {
        *entry = Value::Object(Map::new());
    }
    let entry = entry.as_object_mut().expect("tshop shop entry object");
    if !entry.get("coin").map(Value::is_i64).unwrap_or(false) {
        entry.insert("coin".to_string(), json!(0));
    }
    if !entry.get("info").map(Value::is_array).unwrap_or(false) {
        entry.insert("info".to_string(), Value::Array(Vec::new()));
    }
    if !entry
        .get("progressInfo")
        .map(Value::is_object)
        .unwrap_or(false)
    {
        entry.insert("progressInfo".to_string(), Value::Object(Map::new()));
    }
    entry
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
) -> Result<BuyOutcome, RuleError> {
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
    ) -> Result<BuyOutcome, RuleError> {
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
        if matches!(shop_id, act19side::ORIGINAL_SHOP | act19side::RERUN_SHOP)
            && !crate::act19side::entered(state)
        {
            return Err(purchase_rejected());
        }
        let Some(shop) = self.shops.get(shop_id) else {
            return Err(purchase_rejected());
        };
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
            let Some(package) = package else {
                return Err(purchase_rejected());
            };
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
                || state
                    .get_i64(&["dungeon", "stages", crate::act46side::MAIN_ENTRY, "state"])
                    .unwrap_or_default()
                    < 2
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
            let Some(package) = package.filter(|package| crate::act32side::rewarding(package, now)) else {
                return Err(purchase_rejected());
            };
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
                | act29side::ORIGINAL_SHOP
                | act29side::RERUN_SHOP
                | act42side_economy::ORIGINAL_SHOP
                | act42side_economy::RERUN_SHOP
                | act44side::ORIGINAL_SHOP
                | act44side::RERUN_SHOP
                | act45side::SHOP_ID
        ) && state
            .get_i64(&["dungeon", "stages", "main_01-10", "state"])
            .unwrap_or_default()
            < 2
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
        let mut root = match state.get(&[ROOT]) {
            None => json!({}),
            Some(root) if root.is_object() => root,
            _ => return Err(RuleError::internal("模板商店存档必须是对象")),
        };
        if let Some(entry) = root.get(shop_id) {
            if !entry.is_object()
                || entry.get("coin").is_some_and(|v| v.as_i64().is_none())
                || entry.get("info").is_some_and(|v| !v.is_array())
                || entry.get("progressInfo").is_some_and(|v| !v.is_object())
            {
                return Err(RuleError::internal("模板商店存档字段形状无效"));
            }
        }
        let entry = shop_entry(&mut root, shop_id);
        if !group_unlocked(entry, shop, group_id, now) {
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
                .get("coin")
                .and_then(Value::as_i64)
                .filter(|coin| *coin >= 0)
                .ok_or_else(|| RuleError::internal("模板商店余额无效"))?;
            for path in &mirrors {
                let path: Vec<&str> = path.iter().map(String::as_str).collect();
                if state.get_i64(&path) != Some(coin) {
                    return Err(RuleError::internal("模板商店与活动余额不一致"));
                }
            }
            coin
        };
        let mut rewards = Vec::new();
        if let Some(view) = preview.as_deref_mut() {
            view.balance = Some(coin);
            view.status = "条件未满足";
        }
        let (price, progress, bought) = match good.get("goodType").and_then(Value::as_str) {
            Some("PROGRESS") => {
                // 原生阶梯详情每次只购买一档；info 不记录阶梯次数。
                if count != 1 {
                    return Err(purchase_rejected());
                }
                let progress_id = good
                    .get("progressGoodId")
                    .and_then(Value::as_str)
                    .filter(|id| !id.is_empty())
                    .ok_or_else(|| RuleError::internal("模板商店阶梯 id 缺失"))?;
                let tiers = group
                    .get("progressGoods")
                    .and_then(|map| map.get(progress_id))
                    .and_then(Value::as_array)
                    .filter(|tiers| !tiers.is_empty())
                    .ok_or_else(|| RuleError::internal("模板商店阶梯定义缺失"))?;
                if entry
                    .get("progressInfo")
                    .and_then(|map| map.get(progress_id))
                    .is_some_and(|record| {
                        record.get("order").and_then(Value::as_i64).is_none()
                            || record.get("count").and_then(Value::as_i64).is_none()
                    })
                {
                    return Err(RuleError::internal("模板商店阶梯存档无效"));
                }
                let (mut order, consumed) = progress_state(entry, progress_id);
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
                    let order = tier
                        .get("order")
                        .and_then(Value::as_i64)
                        .filter(|order| (1..=i64::from(i32::MAX)).contains(order))
                        .ok_or_else(|| RuleError::internal("模板商店阶梯顺序无效"))?;
                    if !orders.insert(order) {
                        return Err(RuleError::internal("模板商店阶梯顺序重复"));
                    }
                }
                let Some(tier) = tiers
                    .iter()
                    .find(|tier| tier.get("order").and_then(Value::as_i64) == Some(order))
                else {
                    return Err(purchase_rejected());
                };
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
                rewards
                    .push(item_bundle(tier.get("item").ok_or_else(|| {
                        RuleError::internal("模板商店阶梯奖励缺失")
                    })?)?);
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
                let bought = bought_count(entry, good_id);
                if let Some(view) = preview.as_deref_mut() {
                    view.redeemed = Some(bought);
                    view.limit = good["availCount"].as_i64().filter(|v| *v > 0);
                    if view.limit.is_some_and(|n| bought >= n) { view.status = "已兑完"; }
                }
                let Some(total) = bought
                    .checked_add(count)
                    .filter(|total| bought >= 0 && *total <= i64::from(i32::MAX))
                else {
                    return Err(purchase_rejected());
                };
                let avail = good
                    .get("availCount")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| RuleError::internal("模板商店限购配置缺失"))?;
                if avail > 0 && total > avail {
                    return Err(purchase_rejected());
                }
                let Some(price) = configured_price(good)?.checked_mul(count) else {
                    return Err(purchase_rejected());
                };
                let mut reward = item_bundle(
                    good.get("item")
                        .ok_or_else(|| RuleError::internal("模板商店奖励缺失"))?,
                )?;
                if mainss_rewards
                    .as_ref()
                    .is_some_and(|shop| shop.owned(state, &reward))
                {
                    if let Some(view) = preview.as_deref_mut() { view.status = "已经拥有"; }
                    return Err(purchase_rejected());
                }
                if shop_id == act42side_economy::ORIGINAL_SHOP
                    && reward.item_type == "CHAR_SKIN"
                    && state
                        .get_i64(&["skin", "characterSkins", &reward.id])
                        .is_some_and(|owned| owned > 0)
                {
                    if let Some(view) = preview.as_deref_mut() { view.status = "已经拥有"; }
                    return Err(purchase_rejected());
                }
                let unique_skin = (matches!(shop_id, act44side::ORIGINAL_SHOP | crate::arkodc::SHOP_ID | crate::act55side::SHOP)
                    || (firework_edition == Some(crate::act38side::ORIGINAL)
                        && reward.id == act38side::PERFUMER_SKIN))
                    && reward.item_type == "CHAR_SKIN";
                if unique_skin && (count != 1
                        || state
                            .get_i64(&["skin", "characterSkins", &reward.id])
                            .unwrap_or_default()
                            > 0)
                {
                    if let Some(view) = preview.as_deref_mut() { view.status = "已经拥有"; }
                    return Err(purchase_rejected());
                }
                if let Some(view) = preview.as_deref_mut() {
                    let bound = i64::from(i32::MAX);
                    let cap = if avail > 0 { avail.min(bound) } else { bound };
                    view.maximum = if unique_skin { 1 } else { (cap - bought).min(bound / reward.count) };
                }
                let Some(amount) = reward
                    .count
                    .checked_mul(count)
                    .filter(|n| *n <= i64::from(i32::MAX))
                else {
                    return Err(purchase_rejected());
                };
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
            if reward.item_type == "FURN"
                && (firework_edition == Some(crate::act38side::RERUN)
                    || matches!(
                    shop_id,
                    ACT5SRE_SHOP_ID
                        | "shop_act20sre"
                        | RERUN_SHOP
                        | act19side::RERUN_SHOP
                        | lone_trail::RERUN_SHOP
                        | act42side_economy::RERUN_SHOP
                        | volcano_event::RERUN_SHOP
                        | act29side::RERUN_SHOP
                        | act44side::RERUN_SHOP
                        | act46side::RERUN_SHOP
                ))
            {
                let package =
                    package.ok_or_else(|| RuleError::internal("复刻商店家具需要内容包"))?;
                rewards = match shop_id {
                    _ if firework_edition == Some(crate::act38side::RERUN) => {
                        dtnext_rules_core::reward::replicate_furniture(
                            state,
                            package,
                            crate::act38side::RERUN,
                            reward,
                        )?
                    }
                    ACT5SRE_SHOP_ID => crate::act11d0::replicate_furniture(state, package, reward)?,
                    "shop_act20sre" => {
                        crate::act20side::replicate_furniture(state, package, reward)?
                    }
                    act19side::RERUN_SHOP => dtnext_rules_core::reward::replicate_furniture(
                        state,
                        package,
                        crate::act19side::RERUN,
                        reward,
                    )?,
                    lone_trail::RERUN_SHOP => {
                        crate::act25side::replicate_furniture(state, package, reward)?
                    }
                    volcano_event::RERUN_SHOP => {
                        volcano_event::convert_furniture(state, package, reward)?
                    }
                    act29side::RERUN_SHOP => {
                        dtnext_rules_core::reward::replicate_furniture(state, package, crate::act29side::RERUN, reward)?
                    }
                    act42side_economy::RERUN_SHOP => dtnext_rules_core::reward::replicate_furniture(
                        state,
                        package,
                        act42side_economy::RERUN,
                        reward,
                    )?,
                    act44side::RERUN_SHOP => crate::act44side::replicate_reward(
                        state, package, crate::act44side::RERUN, reward,
                    )?,
                    act46side::RERUN_SHOP => dtnext_rules_core::reward::replicate_furniture(
                        state, package, crate::act46side::RERUN, reward,
                    )?,
                    _ => crate::act21side::economy::replicate_furniture(state, package, reward)?,
                };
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
        if shop_id == deepsea::REISSUE && rewards.iter().any(|reward| reward.item_type == "FURN") {
            let package =
                package.ok_or_else(|| RuleError::internal("苦鳞酒馆的复刻家具需要内容包"))?;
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
        // A quote never grants items, updates stock, records medals or writes a receipt.
        if let Some(view) = preview {
            view.status = "可兑换";
            return Ok(BuyOutcome { items: Vec::new() });
        }
        let mainss_items = match (&mainss_rewards, package, rewards.as_slice()) {
            (Some(shop), Some(package), [reward]) => shop.grant(state, package, now, reward)?,
            _ => None,
        };
        let items = match mainss_items {
            Some(items) => items
                .into_iter()
                .map(|item| json!({"id":item.id,"type":item.ty,"count":item.count}))
                .collect(),
            None => grant_template_rewards(state, package, now, &rewards)?,
        };
        let entry = shop_entry(&mut root, shop_id);
        if let Some((id, order, consumed)) = progress {
            store_progress(entry, id, order, consumed);
        }
        if let Some(total) = bought {
            record_bought(entry, good_id, total);
        }
        entry.insert("coin".to_string(), json!(remaining));
        state.set_value(
            &[ROOT, shop_id],
            root.get(shop_id).cloned().expect("prepared shop entry"),
        )?;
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
        let medals = state.record_shop_spend_medals(package, now, shop_id, price)?;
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
    ) -> Result<Option<(i64, RewardBundle)>, RuleError> {
        let Some(history) = root.get(ACT12_ORIGINAL_SHOP_ID).and_then(Value::as_object) else {
            return Ok(None);
        };
        let groups = self
            .shops
            .get(ACT12_ORIGINAL_SHOP_ID)
            .and_then(|shop| shop.get("shopGroup"))
            .and_then(Value::as_object)
            .ok_or_else(|| RuleError::internal("多索雷斯假日原版商店目录缺失"))?;
        let original = groups
            .values()
            .filter_map(|group| group.get("shopGood").and_then(Value::as_object))
            .flat_map(|goods| goods.iter())
            .find_map(|(good_id, good)| {
                let item = good.get("item")?;
                (item.get("id").and_then(Value::as_str) == Some(furniture.id.as_str())
                    && item.get("type").and_then(Value::as_str) == Some("FURN"))
                .then_some((good_id, item))
            });
        let Some((good_id, original_item)) = original else {
            return Ok(None);
        };
        let historical = bought_count(history, good_id)
            .min(i64::from(i32::MAX))
            .max(0)
            * item_bundle(original_item)?.count;
        let rerun_units = bought * furniture.count;
        if historical <= rerun_units {
            return Ok(None);
        }

        let package =
            package.ok_or_else(|| RuleError::internal("多索雷斯复刻家具兑换需要内容包"))?;
        let entries = replication_entries(package, "act12sre")
            .ok_or_else(|| RuleError::internal("多索雷斯复刻兑换配置缺失"))?;
        let Some((row, item)) = matching_replication_items(entries, &furniture.id).next() else {
            return Ok(None);
        };
        // 兑换表的家具数量是可转换上限，每件单独使用表中对应的情报凭证数量。
        let max_units = item
            .i64("Count")
            .filter(|count| *count > 0)
            .ok_or_else(|| RuleError::internal("多索雷斯复刻家具兑换数量无效"))?;
        let converted = (historical.min(max_units) - rerun_units).clamp(0, amount);
        if converted == 0 {
            return Ok(None);
        }
        let token = row
            .table("ReplicateTokenItem")
            .ok_or_else(|| RuleError::internal("多索雷斯复刻情报凭证配置缺失"))?;
        let mut tokens = replication_voucher(package, token)
            .ok_or_else(|| RuleError::internal("多索雷斯复刻情报凭证配置无效"))?;
        tokens.count = tokens
            .count
            .checked_mul(converted)
            .filter(|count| (1..=i64::from(i32::MAX)).contains(count))
            .ok_or_else(|| RuleError::internal("多索雷斯复刻情报凭证配置无效"))?;
        Ok(Some((converted, tokens)))
    }

}

fn replication_voucher(package: &Package, token: Record<'_>) -> Option<RewardBundle> {
    let reward = RewardBundle::from_record(package, token);
    (reward.id == "REP_COIN" && reward.item_type == "REP_COIN" && reward.count > 0)
        .then_some(reward)
}

/// 在全部 shopGroup 中定位商品与其所在分组（返回 分组 id、分组、商品）。
fn find_good<'a>(shop: &'a Value, good_id: &str) -> Option<(&'a str, &'a Value, &'a Value)> {
    let groups = shop.get("shopGroup")?.as_object()?;
    for (group_id, group) in groups {
        let good = group
            .get("shopGood")
            .and_then(Value::as_object)
            .and_then(|goods| goods.get(good_id));
        if let Some(good) = good {
            return Some((group_id.as_str(), group, good));
        }
    }
    None
}

/// 活动按 BasicInfo.RewardEndTime 截止兑换。复刻可能共用 TemplateShopId，任一期开放即可营业。
struct ShopWindows {
    windows: HashMap<String, Vec<ShopWindow>>,
}

struct ShopWindow {
    start: i64,
    end: i64,
    activity_id: String,
    activity_type: String,
}

static SHOP_WINDOWS: Mutex<Option<(usize, Arc<ShopWindows>)>> = Mutex::new(None);

fn shop_windows(package: Option<&Package>) -> Option<Arc<ShopWindows>> {
    let package = package?;
    let key = package as *const Package as usize;
    if let Some((cached, index)) = SHOP_WINDOWS.lock().unwrap().as_ref() {
        if *cached == key {
            return Some(Arc::clone(index));
        }
    }
    let root = package.root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)?;
    let list = root.list("BasicInfo")?;
    let mut windows: HashMap<String, Vec<ShopWindow>> = HashMap::new();
    for index in 0..list.len() {
        let Some(entry) = list.table(index) else {
            continue;
        };
        let Some(value) = entry.table("Value") else {
            continue;
        };
        let Some(shop_id) = value.str("TemplateShopId").filter(|id| !id.is_empty()) else {
            continue;
        };
        let start = value.i64("StartTime").unwrap_or(0);
        if start <= 0 {
            continue;
        }
        let end = match value.i64("RewardEndTime").unwrap_or(0) {
            0 => value.i64("EndTime").unwrap_or(0),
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
                    .and_then(|ty| package.enum_name("enum__Torappu_ActivityType", ty))
                    .unwrap_or("")
                    .to_string(),
            });
    }
    let index = Arc::new(ShopWindows { windows });
    *SHOP_WINDOWS.lock().unwrap() = Some((key, Arc::clone(&index)));
    Some(index)
}

/// 商店当前是否在营业窗口内（内容包优先，外置表兜底；end<=0 表示无期限）。
fn shop_open(shop_id: &str, shop: &Value, package: Option<&Package>, now: i64) -> bool {
    if let Some(package) = package {
        let edition = match shop_id {
            act19side::ORIGINAL_SHOP => Some(crate::act19side::ORIGINAL),
            act19side::RERUN_SHOP => Some(crate::act19side::RERUN),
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
    let start = shop.get("startTime").and_then(Value::as_i64).unwrap_or(0);
    let end = shop.get("endTime").and_then(Value::as_i64).unwrap_or(-1);
    if start > 0 && now < start {
        return false;
    }
    if end > 0 && now > end {
        return false;
    }
    true
}

/// BasicInfo 的精确活动映射；只同步已存在的活动币字段。
fn coin_mirrors(
    state: &mut PlayerState,
    package: Option<&Package>,
    shop_id: &str,
    now: i64,
) -> Vec<Vec<String>> {
    let mut paths = Vec::new();
    if let Some(path) = crate::act25side::coin_mirror(shop_id).filter(|path| state.contains(path)) {
        paths.push(path.map(str::to_owned).to_vec());
    }
    if let Some(path) = SideStory::for_shop(shop_id)
        .map(|entry| entry.wallet.activity_coin)
        .filter(|path| state.contains(path))
    {
        paths.push(path.map(str::to_owned).to_vec());
    }
    let Some(index) = shop_windows(package) else {
        return paths;
    };
    let Some(windows) = index.windows.get(shop_id) else {
        return paths;
    };
    for window in windows {
        if window.activity_id.is_empty()
            || window.activity_type.is_empty()
            || now < window.start
            || (window.end > 0 && now > window.end)
        {
            continue;
        }
        let act_base = ["activity", &window.activity_type, &window.activity_id, "actBase", "actCoin"];
        if window.activity_type == "TYPE_ACT20SIDE" && state.contains(&act_base) {
            paths.push(act_base.iter().map(|field| field.to_string()).collect());
        }
        let fields: &[&str] = if window.activity_type == "TYPE_ACT13SIDE" {
            &["token"]
        } else {
            &["coin", "actCoin"]
        };
        for &field in fields {
            if state.contains(&[
                "activity",
                &window.activity_type,
                &window.activity_id,
                field,
            ]) {
                paths.push(vec![
                    "activity".to_string(),
                    window.activity_type.clone(),
                    window.activity_id.clone(),
                    field.to_string(),
                ]);
            }
        }
    }
    paths.sort();
    paths.dedup();
    paths
}

/// 组开放后仍须买完 preGroup，对应 lockDesc 的「购买完前一阶段解锁新奖励」。
fn group_unlocked(entry: &Map<String, Value>, shop: &Value, group_id: &str, now: i64) -> bool {
    let Some(groups) = shop.get("shopGroup").and_then(Value::as_object) else {
        return false;
    };
    let Some(group) = groups.get(group_id) else {
        return false;
    };
    if let Some(start) = group.get("startTime").and_then(Value::as_i64) {
        if start > 0 && now < start {
            return false;
        }
    }
    if group
        .get("endTime")
        .and_then(Value::as_i64)
        .is_some_and(|end| end > 0 && now > end)
    {
        return false;
    }
    let Some(pre) = group
        .get("preGroup")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
    else {
        return true;
    };
    let Some(pre_group) = groups.get(pre) else {
        return false;
    };
    group_purchased_out(entry, pre_group)
}

/// NORMAL 需买满正限额，PROGRESS 需停在最大 order 且 count=1。
fn group_purchased_out(entry: &Map<String, Value>, group: &Value) -> bool {
    let Some(goods) = group.get("shopGood").and_then(Value::as_object) else {
        return false;
    };
    let tiers = group.get("progressGoods").and_then(Value::as_object);
    for (good_id, good) in goods {
        let progress_id = good
            .get("progressGoodId")
            .and_then(Value::as_str)
            .unwrap_or("");
        let is_progress = good.get("goodType").and_then(Value::as_str) == Some("PROGRESS")
            && !progress_id.is_empty();
        if is_progress {
            let last_order = tiers
                .and_then(|map| map.get(progress_id))
                .and_then(Value::as_array)
                .and_then(|tiers| {
                    tiers
                        .iter()
                        .filter_map(|tier| tier.get("order").and_then(Value::as_i64))
                        .max()
                })
                .unwrap_or(0);
            if last_order <= 0 {
                return false;
            }
            let (order, extra) = progress_state(entry, progress_id);
            if order != last_order || extra != 1 {
                return false;
            }
        } else {
            let avail = good.get("availCount").and_then(Value::as_i64).unwrap_or(0);
            if avail > 0 && bought_count(entry, good_id) < avail {
                return false;
            }
        }
    }
    true
}

/// 已购次数（tshop.{shopId}.info）。
fn bought_count(entry: &Map<String, Value>, good_id: &str) -> i64 {
    entry
        .get("info")
        .and_then(Value::as_array)
        .and_then(|list| {
            list.iter()
                .find(|record| record.get("id").and_then(Value::as_str) == Some(good_id))
                .and_then(|record| record.get("count").and_then(Value::as_i64))
        })
        .unwrap_or(0)
}

/// 记录购买次数（同 id 累加，缺失则追加）。
fn record_bought(entry: &mut Map<String, Value>, good_id: &str, total: i64) {
    let Some(list) = entry.get_mut("info").and_then(Value::as_array_mut) else {
        return;
    };
    for record in list.iter_mut() {
        if record.get("id").and_then(Value::as_str) != Some(good_id) {
            continue;
        }
        if let Value::Object(map) = record {
            map.insert("count".to_string(), json!(total));
        }
        return;
    }
    list.push(json!({ "id": good_id, "count": total }));
}

/// 读 PROGRESS 档位推进状态（缺省 {order:1,count:0}）。
fn progress_state(entry: &Map<String, Value>, progress_id: &str) -> (i64, i64) {
    let record = entry
        .get("progressInfo")
        .and_then(Value::as_object)
        .and_then(|map| map.get(progress_id));
    let order = record
        .and_then(|record| record.get("order"))
        .and_then(Value::as_i64)
        .unwrap_or(1);
    let extra = record
        .and_then(|record| record.get("count"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    (order, extra)
}

/// 写 PROGRESS 档位推进状态。
fn store_progress(entry: &mut Map<String, Value>, progress_id: &str, order: i64, extra: i64) {
    let Some(progress) = entry.get_mut("progressInfo").and_then(Value::as_object_mut) else {
        return;
    };
    progress.insert(
        progress_id.to_string(),
        json!({ "order": order, "count": extra }),
    );
}

/// 商品数值缺失或为负属于配置错误，不能降为免费商品。
fn configured_price(value: &Value) -> Result<i64, RuleError> {
    value
        .get("price")
        .and_then(Value::as_i64)
        .filter(|price| *price >= 0)
        .ok_or_else(|| RuleError::internal("模板商店价格缺失或无效"))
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
            let Some(potential) = character.str("PotentialItemId").filter(|id| !id.is_empty()) else { return false; };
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

fn item_bundle(item: &Value) -> Result<RewardBundle, RuleError> {
    let id = item
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| RuleError::internal("模板商店物品 id 缺失"))?;
    let ty = item
        .get("type")
        .and_then(Value::as_str)
        .filter(|ty| !ty.is_empty())
        .ok_or_else(|| RuleError::internal("模板商店物品类型缺失"))?;
    let count = item
        .get("count")
        .and_then(Value::as_i64)
        .filter(|count| (1..=i64::from(i32::MAX)).contains(count))
        .ok_or_else(|| RuleError::internal("模板商店物品数量缺失或无效"))?;
    Ok(RewardBundle::new(id, count, ty))
}

impl crate::shop_goods::ShopRewards for PlayerState {
    fn grant_template_reward(
        &mut self,
        package: &Package,
        now: i64,
        reward: &RewardBundle,
    ) -> Result<Vec<Value>, RuleError> {
        grant_template_rewards(self, Some(package), now, std::slice::from_ref(reward))
    }
}

fn grant_template_rewards(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    rewards: &[RewardBundle],
) -> Result<Vec<Value>, RuleError> {
    let mut items = Vec::new();
    for reward in rewards {
        if reward.item_type == "CHAR" {
            let package =
                package.ok_or_else(|| RuleError::internal("模板商店干员奖励需要内容包"))?;
            if reward.count > 8
                || package
                    .record(CHARACTER_TABLE, CHARS_CONTAINER, &reward.id)
                    .is_none()
            {
                return Err(RuleError::internal("模板商店干员奖励无效"));
            }
            for _ in 0..reward.count {
                let received =
                    crate::char_grant::grant_char(state, package, now, &reward.id, "NORMAL")?;
                let item_get: Vec<Value> = received
                    .items
                    .iter()
                    .map(|item| json!({"id":item.id,"type":item.ty,"count":item.count}))
                    .collect();
                let potent = received
                    .potent
                    .map(|potent| json!({"delta":potent.delta,"now":potent.now}));
                items.push(json!({
                    "id":reward.id,"type":reward.item_type,"count":1,
                    "charGet":{
                        "charInstId":received.char_inst_id,"charId":received.char_id,
                        "isNew":received.is_new,"itemGet":item_get,"potent":potent,
                    },
                }));
            }
        } else if reward.item_type == "NAME_CARD_SKIN" {
            let skins = package
                .and_then(|package| {
                    package.root_record(
                        DISPLAY_META_TABLE,
                        DISPLAY_META_CLASS,
                    )
                })
                .and_then(|root| root.table("NameCardV2Data"))
                .and_then(|data| data.list("SkinData"));
            if reward.count != 1
                || !skins.is_some_and(|skins| {
                    (0..skins.len()).any(|index| {
                        skins.table(index).is_some_and(|entry| {
                            entry.str("Key") == Some(reward.id.as_str())
                                && entry.table("Value").is_some()
                        })
                    })
                })
            {
                return Err(RuleError::internal("模板商店名片皮肤定义无效"));
            }
            // 原生拥有判定使用 unlock；progress 是可空的解锁任务进度，保留已有记录。
            state.set_value(
                &["nameCardStyle", "skin", "state", &reward.id, "unlock"],
                json!(true),
            )?;
            if !state.contains(&["nameCardStyle", "skin", "state", &reward.id, "progress"]) {
                state.set_value(
                    &["nameCardStyle", "skin", "state", &reward.id, "progress"],
                    Value::Null,
                )?;
            }
            items.push(json!({"id":reward.id,"type":reward.item_type,"count":1}));
        } else {
            let granted = super::shop_items::grant_rewards(
                state,
                package,
                now,
                std::slice::from_ref(reward),
            )?;
            items.extend(
                granted
                    .into_iter()
                    .map(|item| json!({"id":item.id,"type":item.ty,"count":item.count})),
            );
        }
    }
    Ok(items)
}
