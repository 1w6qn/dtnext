mod editions;
pub(crate) use editions::act38side;
use editions::{act13side, mainss, preview};

// 仅 shop_act39side 的配置已逐字段核对官服目录抓包。allPriceDict.maxPrice 含义未确认，保留原值。
// 八月集市按 PRTS 两期货单顺序补编号，甜梦会堂首开按 PRTS「众生行记」r448226 和复刻编号恢复。

mod settlement;

use crate::act45side;
use crate::act46side::currency as act46side;

pub use act38side::refresh_firework_exchange;

use crate::act27side::event as volcano_event;
use crate::act42side::economy as act42side_economy;
use crate::activities::shared::sidestory::SideStory;
use crate::{ConfigBlobs, PlayerEdit};
use dtnext_rules_core::activity::story_collection::{self, ShopAccess};
use dtnext_rules_core::activity::{act13d5, act25side as lone_trail, stage_cleared};
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::reward::{matching_replication_items, replication_entries};
use dtnext_rules_core::tables::{
    ACTIVITY_TABLE, DISPLAY_META_TABLE,
};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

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

/// 已配置的商品目录。活动货架还必须位于当期内容包的营业窗口。
#[derive(Debug, Clone, Default)]
pub struct TemplateShopTables {
    shops: Map<String, Value>,
    disabled: HashSet<String>,
}

impl TemplateShopTables {
    pub fn from_source(src: &ConfigBlobs, package: Option<&Package>) -> RuleResult<Self> {
        let mut tables = Self::default();
        if package.is_none() {
            return Ok(tables);
        }
        if let Some(bytes) = src.get(FILE_TEMPLATE_SHOP).map(Vec::as_slice) {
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
        Ok(tables)
    }

    pub fn original(package: &Package) -> RuleResult<Self> {
        let mut prices = ConfigBlobs::new();
        prices.insert(
            FILE_TEMPLATE_SHOP.into(),
            include_bytes!("../../../../data/shop/templateShop.json").to_vec(),
        );
        let mut tables = Self::from_source(&prices, Some(package))?;
        if let Some(index) = shop_windows(Some(package)) {
            for (shop_id, shop) in &mut tables.shops {
                if shop.get("startTime").is_some() || shop["price"]["type"] != "ACTIVITY_ITEM" {
                    continue;
                }
                let Some([window]) = index.windows.get(shop_id).map(Vec::as_slice) else {
                    continue;
                };
                if !dtnext_data::record::strings(package.list(
                    ACTIVITY_TABLE,
                    "ActivityItems",
                    &window.activity_id,
                ))
                .any(|id| shop["price"]["id"] == id)
                {
                    continue;
                }
                let prefix = format!("local_{}_", window.activity_id);
                if !shop["shopGroup"].as_object().is_some_and(|groups| {
                    !groups.is_empty() && groups.keys().all(|id| id.starts_with(&prefix))
                }) {
                    continue;
                }
                shop["startTime"] = json!(window.start);
                shop["endTime"] = json!(window.end);
                for group in shop["shopGroup"].as_object_mut().unwrap().values_mut() {
                    group["startTime"] = json!(window.start);
                    group["endTime"] = json!(window.end);
                }
            }
        }
        Ok(tables)
    }

    pub fn local_act9d0_shop<'a>(
        &self,
        package: Option<&'a Package>,
        shop_id: &str,
        now: i64,
    ) -> Option<&'a str> {
        self.act9d0_window(package?, shop_id, now)
            .map(|(edition, _, _)| edition)
    }

    fn act9d0_window<'a>(
        &self,
        package: &'a Package,
        shop_id: &str,
        now: i64,
    ) -> Option<(&'a str, i64, i64)> {
        let shop = self.shops.get(shop_id)?;
        if shop["dtnextAct9d0Wallet"].as_bool() != Some(true) {
            return None;
        }
        let index = shop_windows(Some(package))?;
        let window = index.unique_open(shop_id, now)?;
        if window.activity_type != crate::act9d0::TYPE {
            return None;
        }
        let edition = crate::act9d0::edition_for_shop(package, shop_id, now)?;
        if edition != window.activity_id {
            return None;
        }
        let token = crate::act9d0::token(package, edition)?;
        let items = package.list(ACTIVITY_TABLE, "ActivityItems", edition)?;
        (items.len() == 1
            && items.str(0) == Some(token)
            && shop["price"]["id"].as_str() == Some(token)
            && dtnext_rules_core::item::item_type_name(package, token).as_deref()
                == Some("ACTIVITY_ITEM"))
        .then_some((edition, window.start, window.end))
    }

    pub fn project_act9d0_shop_window(
        &self,
        package: Option<&Package>,
        shop_id: &str,
        now: i64,
        outcome: &mut GoodListOutcome,
    ) {
        if let Some((_, start, end)) = package.and_then(|pkg| self.act9d0_window(pkg, shop_id, now))
        {
            outcome.data["startTime"] = json!(start);
            outcome.data["endTime"] = json!(end);
        }
    }

    // 未安装目录的活动仅可展示，不能凭展示数据购买。
    pub fn unavailable_activity_list(
        &self,
        package: Option<&Package>,
        shop_id: &str,
        now: i64,
    ) -> Option<GoodListOutcome> {
        if self.shops.get(shop_id).is_some() || self.disabled.contains(shop_id) {
            return None;
        }
        let package = package?;
        let index = shop_windows(Some(package))?;
        let window = index.unique_open(shop_id, now)?;
        let items =
            package.list(ACTIVITY_TABLE, "ActivityItems", &window.activity_id)?;
        if items.len() != 1 {
            return None;
        }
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

    pub(crate) fn sandbox_points_room(
        &self,
        state: &mut PlayerState,
        shop_id: &str,
        now: i64,
    ) -> Option<i64> {
        let shop = self.shops.get(shop_id)?;
        let ceiling = shop["allPriceDict"]
            .as_array()?
            .iter()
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
                let progress = Progress::read(entry, id);
                for tier in tiers.array_items() {
                    if tier["order"]
                        .as_i64()
                        .is_some_and(|order| progress.includes(order))
                    {
                        spent = spent.saturating_add(tier["price"].i64_or_zero().max(0));
                    }
                }
            }
        }
        Some(
            ceiling
                .saturating_sub(spent)
                .saturating_sub(entry.field_i64("coin").unwrap_or(0).max(0))
                .max(0),
        )
    }

    /// 商品列表只读；价格计划直接保留来源值，不能从商品售价重算。
    pub fn get_good_list(
        &self,
        package: Option<&Package>,
        shop_id: &str,
        now: i64,
    ) -> RuleResult<GoodListOutcome> {
        if self.disabled.contains(shop_id) {
            return Err(RuleError::bad_request("模板商店已在本期配置中禁用"));
        }
        let shop = self
            .shops
            .get(shop_id)
            .or_bad_request("本期无此模板商店货架")?;
        RuleError::reject_if(
            !shop_open(shop_id, shop, package, now),
            "模板商店不在本期营业时间内",
        )?;
        Ok(Self::project_good_list(shop.clone(), now))
    }

    fn project_good_list(mut data: Value, now: i64) -> GoodListOutcome {
        // 原生用此值显示下一次扩充倒计时；没有未来分组时与已抓取响应一样为 -1。
        let next_sync_time = data
            .field_object("shopGroup")
            .into_iter()
            .flat_map(|groups| groups.values())
            .filter_map(|group| group.field_i64("startTime"))
            .filter(|start| *start > now)
            .min()
            .unwrap_or(NEXT_SYNC_TIME);
        if let Some(view) = data.as_object_mut() {
            view.remove("dtnextAct9d0Wallet");
            view.remove("dtnextAct9d0ProgressCharacter");
            view.remove("dtnextAct9d0DirectFurniture");
        }
        GoodListOutcome {
            data,
            next_sync_time,
        }
    }

    pub(crate) fn preview_goods(&self, shop_id: &str, now: i64) -> Option<Value> {
        let shop = self
            .shops
            .get(shop_id)
            .filter(|row| shop_time_open(row, now))?;
        Some(Self::project_good_list(shop.clone(), now).data)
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
    value
        .array_items()
        .enumerate()
        .map(|(index, row)| {
            let id = row
                .field_str(key)
                .map(str::to_owned)
                .unwrap_or_else(|| index.to_string());
            let value = if key == "progressGoodId" {
                row.get("items").cloned().unwrap_or_else(|| json!([]))
            } else {
                row.clone()
            };
            (id, value)
        })
        .collect()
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
    copy_fields(
        &mut shop,
        raw,
        &[
            "shopName",
            "type",
            "iconColorCodes",
            "buttonColorCodes",
            "dtnextAct9d0Wallet",
            "dtnextAct9d0ProgressCharacter",
            "dtnextAct9d0DirectFurniture",
        ],
    );
    shop["price"] = raw
        .get("price")
        .cloned()
        .unwrap_or_else(|| json!({"id": "", "count": 0, "type": ""}));
    copy_fields(&mut shop, raw, &["startTime", "endTime", "groupExtraData"]);
    shop["allPriceDict"] = raw
        .get("allPriceDict")
        .cloned()
        .unwrap_or_else(|| json!([]));
    let mut groups = Map::new();
    for (index, (fallback, group)) in keyed(&raw["shopGroup"], "shopGroupId")
        .into_iter()
        .enumerate()
    {
        let id = group
            .field_str("shopGroupId")
            .map(str::to_owned)
            .unwrap_or_else(|| {
                if fallback.is_empty() {
                    index.to_string()
                } else {
                    fallback
                }
            });
        let mut row = json!({"shopGroupId": id});
        copy_fields(
            &mut row,
            &group,
            &[
                "sortId",
                "preGroup",
                "bkgIconId",
                "lockDesc",
                "startTime",
                "endTime",
            ],
        );
        row["shopGood"] = Value::Object(keyed(&group["shopGood"], "goodId"));
        row["progressGoods"] = Value::Object(keyed(&group["progressGoods"], "progressGoodId"));
        groups.insert(id, row);
    }
    shop["shopGroup"] = Value::Object(groups);
    shop["accumulativePrizeGoods"] =
        Value::Object(keyed(&raw["accumulativePrizeGoods"], "prizeId"));
    shop
}

fn purchase_entry(state: &mut PlayerState, shop_id: &str) -> RuleResult<Map<String, Value>> {
    let mut entry = match state.get(&[ROOT, shop_id]) {
        None => Map::new(),
        Some(Value::Object(entry)) => entry,
        _ => return Err(RuleError::internal("模板商店存档字段形状无效")),
    };
    if !entry.entry("coin").or_insert_with(|| json!(0)).is_i64()
        || !entry.entry("info").or_insert_with(|| json!([])).is_array()
        || !entry
            .entry("progressInfo")
            .or_insert_with(|| json!({}))
            .is_object()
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

fn replication_voucher(package: &Package, token: Record<'_>) -> Option<RewardBundle> {
    let reward = RewardBundle::from_record(package, token);
    (reward.id == "REP_COIN" && reward.item_type == "REP_COIN" && reward.count > 0)
        .then_some(reward)
}

/// 活动按 BasicInfo.RewardEndTime 截止兑换。复刻可能共用 TemplateShopId，任一期开放即可营业。
struct ShopWindows {
    windows: HashMap<String, Vec<ShopWindow>>,
}

impl ShopWindows {
    fn unique_open(&self, shop_id: &str, now: i64) -> Option<&ShopWindow> {
        let mut open = self
            .windows
            .get(shop_id)?
            .iter()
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
    let root = package.root(ACTIVITY_TABLE)?;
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
    let windows = shop_windows(package);
    open_for_edition(shop, now, windows.as_ref().and_then(|index| index.unique_open(shop_id, now)))
}

fn open_for_edition(shop: &Value, now: i64, edition: Option<&ShopWindow>) -> bool {
    if shop["price"]["type"] == "ACTIVITY_ITEM" {
        return edition.is_some();
    }
    // 常驻独立玩法的发布目录本身声明了营业时间，不属于活动货架。
    shop["startTime"].as_i64().is_some_and(|start| start > 0)
        && shop["endTime"]
            .as_i64()
            .is_some_and(|end| end == -1 || end > 0)
        && shop_time_open(shop, now)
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
            paths.push(
                path.iter()
                    .map(|field| (*field).to_owned())
                    .collect::<Vec<_>>(),
            );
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
fn group_unlocked(entry: &Map<String, Value>, shop: &Value, group: &Value, now: i64) -> bool {
    if !shop_time_open(group, now) {
        return false;
    }
    group
        .field_str("preGroup")
        .filter(|id| !id.is_empty())
        .is_none_or(|id| {
            shop["shopGroup"]
                .get(id)
                .is_some_and(|group| group_purchased_out(entry, group))
        })
}

/// NORMAL 需买满正限额，PROGRESS 需停在最大 order 且 count=1。
fn group_purchased_out(entry: &Map<String, Value>, group: &Value) -> bool {
    let goods = some_or!(group.field_object("shopGood"), return false);
    goods.iter().all(|(good_id, good)| {
        let id = good["progressGoodId"].str_or_empty();
        if good["goodType"] == "PROGRESS" && !id.is_empty() {
            let last = group["progressGoods"][id]
                .array_items()
                .filter_map(|tier| tier.field_i64("order"))
                .max()
                .unwrap_or(0);
            last > 0 && Progress::read(entry, id).completed_at(last)
        } else {
            let avail = good["availCount"].i64_or_zero();
            avail <= 0 || bought_count(entry, good_id) >= avail
        }
    })
}

fn bought_count(entry: &Map<String, Value>, good_id: &str) -> i64 {
    entry
        .field_array("info")
        .into_iter()
        .flatten()
        .find(|record| record.field_str("id") == Some(good_id))
        .and_then(|record| record.field_i64("count"))
        .unwrap_or(0)
}

fn record_bought(entry: &mut Map<String, Value>, good_id: &str, total: i64) {
    let list = entry
        .get_mut("info")
        .and_then(Value::as_array_mut)
        .expect("validated purchase history");
    if let Some(row) = list
        .iter_mut()
        .find(|row| row.field_str("id") == Some(good_id))
    {
        row["count"] = json!(total);
    } else {
        list.push(json!({ "id": good_id, "count": total }));
    }
}

#[derive(Clone, Copy)]
struct Progress {
    order: i64,
    count: i64,
}

impl Progress {
    fn read(entry: &Map<String, Value>, id: &str) -> Self {
        let record = entry.get("progressInfo").and_then(|info| info.get(id));
        Self {
            order: record.and_then(|row| row.field_i64("order")).unwrap_or(1),
            count: record.and_then(|row| row.field_i64("count")).unwrap_or(0),
        }
    }

    fn for_purchase(entry: &Map<String, Value>, id: &str) -> RuleResult<Self> {
        let Some(record) = entry.get("progressInfo").and_then(|info| info.get(id)) else {
            return Ok(Self { order: 1, count: 0 });
        };
        Ok(Self {
            order: record.field_i64("order").or_internal("模板商店阶梯存档无效")?,
            count: record.field_i64("count").or_internal("模板商店阶梯存档无效")?,
        })
    }

    fn completed_at(self, order: i64) -> bool {
        self.order == order && self.count == 1
    }

    fn includes(self, order: i64) -> bool {
        order < self.order || self.completed_at(order)
    }

    fn advance(self, next: Option<i64>) -> Self {
        match next {
            Some(order) => Self { order, count: 0 },
            None => Self { order: self.order, count: 1 },
        }
    }

    fn store(self, entry: &mut Map<String, Value>, id: &str) {
        let progress = entry.get_mut("progressInfo").expect("validated progress history");
        progress[id] = json!({ "order": self.order, "count": self.count });
    }
}

/// 商品数值缺失或为负属于配置错误，不能降为免费商品。
fn configured_price(value: &Value) -> RuleResult<i64> {
    value
        .field_i64("price")
        .filter(|price| *price >= 0)
        .or_internal("模板商店价格缺失或无效")
}

/// The local catalog may only extend normal stock with evidence-backed FBO
/// furniture conversions and a declared character's native potential ladder.
fn local_act9d0_good_supported(
    package: &Package,
    edition: &str,
    shop: &Value,
    group: &Value,
    good: &Value,
) -> bool {
    match good["goodType"].as_str() {
        Some("NORMAL") => {
            let reward = &good["item"];
            let Some(id) = reward["id"]
                .as_str()
                .filter(|id| Some(*id) != shop["price"]["id"].as_str())
            else {
                return false;
            };
            match reward["type"].as_str() {
                Some("MATERIAL" | "GOLD" | "CARD_EXP" | "TKT_GACHA") => true,
                Some("FURN") => {
                    if shop["dtnextAct9d0DirectFurniture"].as_bool() == Some(true) {
                        // First-run catalogs grant the real furniture. Never use this opt-in
                        // for an edition with its own duplicate-conversion definition.
                        use dtnext_rules_core::tables::BUILDING_TABLE;
                        return package
                            .record("replicate_table", "Replications", edition)
                            .is_none()
                            && reward["count"].as_i64() == Some(1)
                            && good["availCount"].as_i64() == Some(1)
                            && package
                                .root(BUILDING_TABLE)
                                .and_then(|root| root.table("CustomData"))
                                .and_then(|custom| custom.list("Furnitures"))
                                .and_then(|rows| rows.find_by_str("Key", id))
                                .and_then(|row| row.table("Value"))
                                .is_some_and(|furn| furn.str("Id") == Some(id));
                    }
                    let Some(replication) = replication_entries(package, edition) else {
                        return false;
                    };
                    let mut rows = matching_replication_items(replication, id);
                    let Some((row, item)) = rows.next() else {
                        return false;
                    };
                    let Some(replacement) = row.table("ReplicateTokenItem") else {
                        return false;
                    };
                    let item_type = |record: Record<'_>| {
                        record.i64("Type").and_then(|ty| {
                            package.enum_name(dtnext_rules_core::item::ITEM_TYPE_ENUM, ty)
                        })
                    };
                    rows.next().is_none()
                        && reward["count"].as_i64() == Some(1)
                        && item.i64("Count").is_some_and(|limit| {
                            limit > 0 && Some(limit) == good["availCount"].as_i64()
                        })
                        && item_type(item) == Some("FURN")
                        && replacement.str("Id") == Some("REP_COIN")
                        && item_type(replacement) == Some("REP_COIN")
                        && replacement.i64("Count").is_some_and(|value| value > 0)
                }
                _ => false,
            }
        }
        Some("PROGRESS") => {
            let Some(character) = shop["dtnextAct9d0ProgressCharacter"]
                .as_str()
                .and_then(|id| package.record(CHARACTER_TABLE, CHARS_CONTAINER, id))
            else {
                return false;
            };
            let Some(potential) = character.nonempty_str("PotentialItemId") else {
                return false;
            };
            let Some(max) = character.i64("MaxPotentialLevel").filter(|n| *n > 0) else {
                return false;
            };
            let Some(tiers) = good["progressGoodId"]
                .as_str()
                .and_then(|id| group["progressGoods"][id].as_array())
            else {
                return false;
            };
            dtnext_rules_core::item::item_type_name(package, potential).as_deref()
                == Some("MATERIAL")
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
    let id = item
        .field_str("id")
        .filter(|id| !id.is_empty())
        .or_internal("模板商店物品 id 缺失")?;
    let ty = item
        .field_str("type")
        .filter(|ty| !ty.is_empty())
        .or_internal("模板商店物品类型缺失")?;
    let count = item
        .field_i64("count")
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
            let package = package.or_internal("模板商店干员奖励需要内容包")?;
            RuleError::internal_if(
                reward.count > 8
                    || package
                        .record(CHARACTER_TABLE, CHARS_CONTAINER, &reward.id)
                        .is_none(),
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
            let valid = package
                .and_then(|pkg| pkg.root(DISPLAY_META_TABLE))
                .and_then(|root| root.table("NameCardV2Data"))
                .is_some_and(|data| {
                    data.records("SkinData").any(|row| {
                        row.str("Key") == Some(reward.id.as_str()) && row.table("Value").is_some()
                    })
                });
            RuleError::internal_if(reward.count != 1 || !valid, "模板商店名片皮肤定义无效")?;
            // 原生拥有判定使用 unlock；progress 是可空的解锁任务进度，保留已有记录。
            let path = ["nameCardStyle", "skin", "state", &reward.id, "progress"];
            state.set_value(
                &["nameCardStyle", "skin", "state", &reward.id, "unlock"],
                json!(true),
            )?;
            if !state.contains(&path) {
                state.set_value(&path, Value::Null)?;
            }
            items.push(json!({"id":reward.id,"type":reward.item_type,"count":1}));
        } else {
            let granted = super::shop_items::grant_rewards(
                state,
                package,
                now,
                std::slice::from_ref(reward),
            )?;
            items.extend(granted.iter().map(template_item));
        }
    }
    Ok(items)
}
