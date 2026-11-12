//! /templateShop/* —— 模板商店（奇象巡展 / 方舟枢纽商店）的列表与购买。
//!
//! 语义对齐参考实现 D:/develop/DoctorateTs/app/game/modules/templateShop：
//! - 静态表在内容包外置目录 data/shop/templateShop.json（34 家商店，随仓库提交；
//!   形状取自参考仓库、数值不可信），与 /shop/* 共用配置 shop_path；
//! - 表内 shopGroup/shopGood/progressGoods 存在字典与数组两种序列化形态
//!   （shop_act42sre 为数组形态），加载期统一归一为字典形态后响应与查找同形；
//! - getGoodList 返回归一后的商店配置 + allPriceDict（[{startTime,maxPrice}]，
//!   maxPrice = 购全店一次的货币总额），nextSyncTime 固定 -1；**读端点不补币、不写档**
//!   （参考实现「只补差把 tshop 币抬到总额」是私服便利，会造成免费货币漏洞，已去掉）；
//! - buyGood 先校验营业窗口与分组解锁，再校验限购/PROGRESS 档位/余额后扣币、
//!   记 tshop.{shopId}.info 购买次数、PROGRESS 写 progressInfo[progressGoodId].{order,count}，
//!   再经 grant_rewards 按 ItemBundle 入账；业务失败（商店未营业/阶段未解锁/未知商品、
//!   非法 count、超限购、档位不足、余额不足）回 {result:1,itemList:[]} 且零副作用；
//! - 营业窗口：内容包 `activity_table.BasicInfo.TemplateShopId` → 活动
//!   [StartTime, RewardEndTime] 优先（115/327 条活动登记了模板商店 id）；内容包没有的
//!   商店（sandbox_1/2）回退外置表 startTime/endTime（end=-1 = 无期限），窗口外拒绝购买；
//! - 分组解锁：外置表 `preGroup` + `lockDesc`（「购买完前一阶段解锁新奖励」）要求前一组
//!   商品买完才可买下一组（实测仅 sandbox_1/2 的 13 个组使用）；组 startTime 未到同样拒绝；
//! - 重放不查静态表：购买记录价格/档位/物品由 WAL 记录，重放直接落档。

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::blob_source::{BlobSource, DirSource};
use crate::grant::{grant_rewards, RewardBundle};
use crate::RuleError;

/// 模板商店静态表文件名（与 data/shop/*.json 同目录）。
const FILE_TEMPLATE_SHOP: &str = "templateShop.json";
/// 存档分区。
pub const ROOT: &str = "tshop";
/// 枢纽店（货币与 activity.ARK_HUB.act1arkhub.coin 镜像）。
const ARKHUB_SHOP_ID: &str = "shop_act1arkhub";
/// act53side 店（货币与 activity.TYPE_ACT53SIDE.act53side.actCoin 镜像）。
const ACT53_SHOP_ID: &str = "shop_act53side";
/// 商品列表同步时间（参考实现固定 -1）。
const NEXT_SYNC_TIME: i64 = -1;
/// 活动表：模板商店的营业窗口以内容包活动时间为准（外置表 startTime/endTime 仅兜底）。
const ACTIVITY_TABLE: &str = "activity_table";
const ACTIVITY_CLASS: &str = "clz_Torappu_ActivityTable";

/// 模板商店静态表（加载期归一为字典形态）。
#[derive(Debug, Clone, Default)]
pub struct TemplateShopTables {
    shops: Map<String, Value>,
}

impl TemplateShopTables {
    /// 从 data/shop 目录加载并归一；文件缺失/解析失败返回 internal 错误。
    pub fn from_dir(dir: &Path) -> Result<Self, RuleError> {
        Self::from_source(&DirSource::new(dir))
    }

    /// 从任意字节源加载并归一；缺 blob/解析失败返回 internal 错误（与 `from_dir` 一致）。
    pub fn from_source(src: &dyn BlobSource) -> Result<Self, RuleError> {
        let Some(bytes) = src.blob(FILE_TEMPLATE_SHOP) else {
            return Err(RuleError::internal(format!(
                "读取模板商店表失败: {FILE_TEMPLATE_SHOP}"
            )));
        };
        let raw: Value = serde_json::from_slice(&bytes).map_err(|err| {
            RuleError::internal(format!("解析模板商店表失败 {FILE_TEMPLATE_SHOP}: {err}"))
        })?;
        Ok(Self::from_value(&raw))
    }

    /// 从已解析的 JSON 构造（数组/字典双形态归一）。
    pub fn from_value(raw: &Value) -> Self {
        let mut shops = Map::new();
        if let Some(entries) = raw.as_object() {
            for (shop_id, entry) in entries {
                shops.insert(shop_id.clone(), normalize_shop(shop_id, entry));
            }
        }
        Self { shops }
    }

    /// 已加载商店数。
    pub fn shop_count(&self) -> usize {
        self.shops.len()
    }

    /// 商品列表：归一配置 + allPriceDict + nextSyncTime。
    ///
    /// 官方语义：读端点只返回静态配置与购全店价格字典，**不发放也不补足商店币**
    /// （参考实现里的「补足到购全店总额」是私服便利，会造成免费货币漏洞，已去掉）。
    /// 商店币来源是活动（tshop.coin / activity 分区），没有来源时保持客户端余额。
    pub fn get_good_list(
        &self,
        state: &mut PlayerState,
        shop_id: &str,
    ) -> Result<GoodListOutcome, RuleError> {
        let shop = self
            .shops
            .get(shop_id)
            .cloned()
            .unwrap_or_else(|| Value::Object(Map::new()));
        let total = shop_purchase_power(&shop);
        let coin = {
            let root = tshop_root(state);
            let shop_coin = root
                .get(shop_id)
                .and_then(|entry| entry.get("coin"))
                .and_then(Value::as_i64)
                .unwrap_or(0);
            effective_coin(state, shop_id, shop_coin)
        };
        let all_price_dict = if shop.get("startTime").is_some() {
            json!([{
                "startTime": shop.get("startTime").cloned().unwrap_or(Value::Null),
                "maxPrice": total,
            }])
        } else {
            json!([])
        };
        let mut data = shop;
        if let Value::Object(map) = &mut data {
            map.insert("allPriceDict".to_string(), all_price_dict);
        }
        Ok(GoodListOutcome {
            data,
            next_sync_time: NEXT_SYNC_TIME,
            changed: false,
            coin,
        })
    }
}

/// 商品列表结果。
#[derive(Debug, Clone)]
pub struct GoodListOutcome {
    pub data: Value,
    pub next_sync_time: i64,
    pub changed: bool,
    /// 落档后的有效币值（WAL 重放用）。
    pub coin: i64,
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

/// 单家商店归一：shopGroup/shopGood/progressGoods 数组形态转字典。
fn normalize_shop(shop_id: &str, raw: &Value) -> Value {
    let mut shop = Map::new();
    let normalized_id = raw
        .get("shopId")
        .and_then(Value::as_str)
        .unwrap_or(shop_id);
    shop.insert("shopId".to_string(), json!(normalized_id));
    for field in ["shopName", "type", "iconColorCodes", "buttonColorCodes"] {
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
        for field in ["sortId", "preGroup", "bkgIconId", "lockDesc"] {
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
    Value::Object(shop)
}

/// 购全店一次的货币总额：NORMAL 按 price；PROGRESS 追加全部档位价。
fn shop_purchase_power(shop: &Value) -> i64 {
    let mut total = 0i64;
    let Some(groups) = shop.get("shopGroup").and_then(Value::as_object) else {
        return total;
    };
    for group in groups.values() {
        let Some(goods) = group.get("shopGood").and_then(Value::as_object) else {
            continue;
        };
        let tiers = group.get("progressGoods").and_then(Value::as_object);
        for good in goods.values() {
            total = total.saturating_add(good.get("price").and_then(Value::as_i64).unwrap_or(0));
            if good.get("goodType").and_then(Value::as_str) != Some("PROGRESS") {
                continue;
            }
            let (Some(progress_id), Some(tiers)) = (
                good.get("progressGoodId").and_then(Value::as_str),
                tiers,
            ) else {
                continue;
            };
            if let Some(list) = tiers.get(progress_id).and_then(Value::as_array) {
                for tier in list {
                    total = total.saturating_add(tier.get("price").and_then(Value::as_i64).unwrap_or(0));
                }
            }
        }
    }
    total
}

/// 活动币镜像路径：枢纽店 → ARK_HUB.act1arkhub.coin；act53side → TYPE_ACT53SIDE.act53side.actCoin。
fn activity_coin_path(shop_id: &str) -> Option<[&'static str; 4]> {
    match shop_id {
        ARKHUB_SHOP_ID => Some(["activity", "ARK_HUB", "act1arkhub", "coin"]),
        ACT53_SHOP_ID => Some(["activity", "TYPE_ACT53SIDE", "act53side", "actCoin"]),
        _ => None,
    }
}

/// 读有效商店币：tshop 币与活动币取较大者（参考实现同口径）。
fn effective_coin(state: &mut PlayerState, shop_id: &str, shop_coin: i64) -> i64 {
    let activity = activity_coin_path(shop_id)
        .filter(|path| state.get(&[path[0], path[1], path[2]]).is_some())
        .and_then(|path| state.get_i64(&path))
        .unwrap_or(i64::MIN);
    shop_coin.max(activity)
}

/// 写商店币：tshop 与（存在的）活动币镜像同值。
fn write_coin(state: &mut PlayerState, root: &mut Value, shop_id: &str, value: i64) {
    {
        let entry = shop_entry(root, shop_id);
        entry.insert("coin".to_string(), json!(value));
    }
    if let Some(path) = activity_coin_path(shop_id) {
        if state.get(&[path[0], path[1], path[2]]).is_some() {
            let _ = state.set_i64(&path, value);
        }
    }
}

/// 读取 tshop 分区（缺失时补空对象）。
fn tshop_root(state: &mut PlayerState) -> Value {
    match state.get(&[ROOT]) {
        Some(value) if value.is_object() => value,
        _ => Value::Object(Map::new()),
    }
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
    if !entry.get("progressInfo").map(Value::is_object).unwrap_or(false) {
        entry.insert("progressInfo".to_string(), Value::Object(Map::new()));
    }
    entry
}

/// 购买结果。
#[derive(Debug, Clone)]
pub struct BuyOutcome {
    /// 业务成功（false → 路由回 result:1，零副作用）。
    pub applied: bool,
    pub changed: bool,
    /// 响应 itemList 的 ItemBundle（成功时）。
    pub items: Vec<RewardBundle>,
    /// 实际扣币总额（WAL 重放用）。
    pub price: i64,
    /// PROGRESS 档位推进后的 (progressGoodId, order, count)。
    pub progress: Option<(String, i64, i64)>,
    /// 落档后的有效币值。
    pub coin: i64,
}

impl BuyOutcome {
    fn rejected() -> Self {
        Self {
            applied: false,
            changed: false,
            items: Vec::new(),
            price: 0,
            progress: None,
            coin: 0,
        }
    }
}

impl TemplateShopTables {
    /// 购买商品：校验限购/档位/余额后扣币、记购买、发物品；失败零副作用。
    pub fn buy_good(
        &self,
        state: &mut PlayerState,
        package: Option<&Package>,
        now: i64,
        shop_id: &str,
        good_id: &str,
        count: Option<i64>,
    ) -> Result<BuyOutcome, RuleError> {
        let Some(count) = count.filter(|count| *count > 0) else {
            return Ok(BuyOutcome::rejected());
        };
        let Some(shop) = self.shops.get(shop_id) else {
            return Ok(BuyOutcome::rejected());
        };
        // 营业窗口：内容包 activity_table.BasicInfo.TemplateShopId → 活动 [StartTime, RewardEndTime]
        // 优先；内容包没有该商店（sandbox_*）时回退外置表 startTime/endTime。
        if !shop_open(shop_id, shop, package, now) {
            return Ok(BuyOutcome::rejected());
        }
        let Some((group_id, group, good)) = find_good(shop, good_id) else {
            return Ok(BuyOutcome::rejected());
        };
        let mut root = tshop_root(state);
        let (coin, price, items, progress) = {
            let mut price = 0i64;
            let mut items: Vec<RewardBundle> = Vec::new();
            let mut progress = None;
            let entry = shop_entry(&mut root, shop_id);
            // 分组解锁（外置表 groupExtraData/lockDesc：「购买完前一阶段解锁新奖励」，
            // 内容包实测仅 sandbox_1/sandbox_2 的 13 个组带 preGroup）+ 组开放时间。
            if !group_unlocked(entry, shop, group_id, now) {
                return Ok(BuyOutcome::rejected());
            }
            let shop_coin = entry.get("coin").and_then(Value::as_i64).unwrap_or(0);
            let mut coin_after_fee = effective_coin(state, shop_id, shop_coin);
            let bought = bought_count(entry, good_id);
            let avail = good.get("availCount").and_then(Value::as_i64).unwrap_or(0);
            if avail > 0 && bought.saturating_add(count) > avail {
                return Ok(BuyOutcome::rejected());
            }
            let progress_good_id = good
                .get("progressGoodId")
                .and_then(Value::as_str)
                .map(str::to_string);
            let is_progress = good.get("goodType").and_then(Value::as_str) == Some("PROGRESS")
                && progress_good_id.is_some();
            if is_progress {
                let progress_id = progress_good_id.clone().unwrap_or_default();
                let tiers = group
                    .get("progressGoods")
                    .and_then(Value::as_object)
                    .and_then(|map| map.get(&progress_id))
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let mut tier_items = Vec::new();
                for index in 0..count {
                    let Some(tier) = tiers.get((bought + index) as usize) else {
                        return Ok(BuyOutcome::rejected());
                    };
                    price = price
                        .saturating_add(tier.get("price").and_then(Value::as_i64).unwrap_or(0));
                    if let Some(item) = tier.get("item") {
                        tier_items.push(item_bundle(item, good_id));
                    }
                }
                if coin_after_fee < price {
                    return Ok(BuyOutcome::rejected());
                }
                let (mut order, mut extra) = progress_state(entry, &progress_id);
                for _ in 0..count {
                    if order < tiers.len() as i64 {
                        order += 1;
                    } else {
                        extra += 1;
                    }
                }
                store_progress(entry, &progress_id, order, extra);
                progress = Some((progress_id, order, extra));
                items = tier_items;
            } else {
                let unit_price = good.get("price").and_then(Value::as_i64).unwrap_or(0);
                price = unit_price.saturating_mul(count);
                if coin_after_fee < price {
                    return Ok(BuyOutcome::rejected());
                }
                if let Some(item) = good.get("item") {
                    let mut bundle = item_bundle(item, good_id);
                    bundle.count = bundle.count.saturating_mul(count);
                    items.push(bundle);
                }
            }
            coin_after_fee -= price;
            let coin = coin_after_fee;
            entry.insert("coin".to_string(), json!(coin));
            record_bought(entry, good_id, bought.saturating_add(count));
            (coin, price, items, progress)
        };
        write_coin(state, &mut root, shop_id, coin);
        state.set_value(&[ROOT], root)?;
        if !items.is_empty() {
            grant_rewards(state, package, now, &items)?;
        }
        // 勋章 ActivityCoinCost：活动商店代币消耗累计（重放在 buy_good_replay 里同口径补记）。
        crate::medal_progress::record_activity_coin(state, shop_id, price);
        Ok(BuyOutcome {
            applied: true,
            changed: true,
            items,
            price,
            progress,
            coin,
        })
    }

    /// 列表补币重放：把 tshop 币（及存在的活动币）抬到记录值，不查静态表。
    pub fn get_good_list_replay(
        state: &mut PlayerState,
        shop_id: &str,
        coin: i64,
    ) -> Result<bool, RuleError> {
        let mut root = tshop_root(state);
        let changed = {
            let entry = shop_entry(&mut root, shop_id);
            let current = entry.get("coin").and_then(Value::as_i64).unwrap_or(0);
            if current >= coin {
                false
            } else {
                entry.insert("coin".to_string(), json!(coin));
                true
            }
        };
        if changed {
            write_coin(state, &mut root, shop_id, coin);
            state.set_value(&[ROOT], root)?;
        }
        Ok(changed)
    }

    /// 购买重放：按记录的价格/档位/物品落档（不查静态表、不重算价格）。
    #[allow(clippy::too_many_arguments)]
    pub fn buy_good_replay(
        state: &mut PlayerState,
        package: Option<&Package>,
        now: i64,
        shop_id: &str,
        good_id: &str,
        count: i64,
        price: i64,
        progress: Option<(&str, i64, i64)>,
        items: &[RewardBundle],
    ) -> Result<bool, RuleError> {
        let mut root = tshop_root(state);
        let coin = {
            let entry = shop_entry(&mut root, shop_id);
            let current = entry.get("coin").and_then(Value::as_i64).unwrap_or(0);
            let coin = current.saturating_sub(price);
            entry.insert("coin".to_string(), json!(coin));
            let bought = bought_count(entry, good_id).saturating_add(count);
            record_bought(entry, good_id, bought);
            if let Some((progress_id, order, extra)) = progress {
                store_progress(entry, progress_id, order, extra);
            }
            coin
        };
        // 活动币镜像（存在时）与 tshop 币同值落档。
        write_coin(state, &mut root, shop_id, coin);
        state.set_value(&[ROOT], root)?;
        if !items.is_empty() {
            grant_rewards(state, package, now, items)?;
        }
        // 勋章 ActivityCoinCost：重放路径同口径累计（与实时 buy_good 对齐，否则 WAL 对拍不一致）。
        crate::medal_progress::record_activity_coin(state, shop_id, price);
        Ok(true)
    }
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

/// 活动 TemplateShopId → 营业窗口（内容包 `activity_table.BasicInfo`，按内容包指针缓存）。
///
/// BasicInfo 是 `{Key, Value: clz_Torappu_ActivityTable_BasicData}` 字典；BasicData 给出
/// `Id/StartTime/EndTime/RewardEndTime/TemplateShopId`（本内容包 327 条里 115 条有
/// TemplateShopId）。模板商店（活动商店）跟随**奖励兑换截止** `RewardEndTime` 关闭
/// （晚于活动 EndTime）；同一商店可因复刻出现多期窗口，任一覆盖 now 即营业。
struct ShopWindows {
    windows: HashMap<String, Vec<(i64, i64)>>,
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
    let mut windows: HashMap<String, Vec<(i64, i64)>> = HashMap::new();
    for index in 0..list.len() {
        let Some(entry) = list.table(index) else { continue };
        let Some(value) = entry.table("Value") else { continue };
        let Some(shop_id) = value
            .str("TemplateShopId")
            .filter(|id| !id.is_empty())
        else {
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
            .push((start, end));
    }
    let index = Arc::new(ShopWindows { windows });
    *SHOP_WINDOWS.lock().unwrap() = Some((key, Arc::clone(&index)));
    Some(index)
}

/// 商店当前是否在营业窗口内（内容包优先，外置表兜底；end<=0 表示无期限）。
fn shop_open(shop_id: &str, shop: &Value, package: Option<&Package>, now: i64) -> bool {
    if let Some(index) = shop_windows(package) {
        if let Some(list) = index.windows.get(shop_id) {
            return list
                .iter()
                .any(|(start, end)| now >= *start && (*end <= 0 || now <= *end));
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

/// 分组解锁：组自身 `startTime` 未到 → 未解锁；`preGroup` 指向的前一组必须已「买完」。
///
/// 数据语义：`groupExtraData.lockDesc` = 「购买完前一阶段解锁新奖励」，`preGroup` 指向前一组
/// （内容包实测仅 sandbox_1（9 组）/sandbox_2（4 组）使用；活动商店 32 家全部没有 preGroup）。
fn group_unlocked(
    entry: &Map<String, Value>,
    shop: &Value,
    group_id: &str,
    now: i64,
) -> bool {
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

/// 前一阶段是否已买完：NORMAL 商品需买满 `availCount`（>0 时）；PROGRESS 商品需走完全部档位
/// （我们的档位记录：order 从 1 起、买满 L 档后 order=L 且 extra>=1）。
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
        let is_progress =
            good.get("goodType").and_then(Value::as_str) == Some("PROGRESS") && !progress_id.is_empty();
        if is_progress {
            let total = tiers
                .and_then(|map| map.get(progress_id))
                .and_then(Value::as_array)
                .map(Vec::len)
                .unwrap_or(0);
            if total == 0 {
                return false;
            }
            let (order, extra) = progress_state(entry, progress_id);
            if order < total as i64 || extra <= 0 {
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

/// ItemBundle 归一（id/type/count 缺省回落商品 id/MATERIAL/1）。
fn item_bundle(item: &Value, fallback_id: &str) -> RewardBundle {
    let id = item
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or(fallback_id)
        .to_string();
    let item_type = item
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("MATERIAL")
        .to_string();
    let count = item.get("count").and_then(Value::as_i64).unwrap_or(1);
    RewardBundle::new(id, count, item_type)
}
