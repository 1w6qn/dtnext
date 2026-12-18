//! PRTS 归档商品目录驱动的危机合约商店。
//!
//! 本服商品 id 标识归档条目，原生购买记录通过对应的商品 id 合并。
//! 目录只提供历史数值，物品存在性与类型仍以本次规则收到的内容包为准。

mod v2;
pub use v2::{buy_v2, refresh_v2_progress};

use std::collections::{BTreeMap, BTreeSet};

use dtnext_data::Package;
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER, SKINS_CONTAINER, SKIN_TABLE};
use dtnext_rules_core::reward::{ITEM_TYPE_ENUM, RewardBundle};
use dtnext_rules_core::tables::{BUILDING_ROOT_CLASS, BUILDING_TABLE, ITEMS_CONTAINER, ITEM_TABLE};
use dtnext_state::PlayerState;
use serde::de::{MapAccess, Visitor};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{CrisisEmptyOutcome, CrisisTables};
use crate::grant::grant_rewards;
use crate::RuleError;

const CATALOG: &str = include_str!("../../../../../data/crisis-shop/prts-catalog.json");
const CLIENT_MAX: i64 = i32::MAX as i64;

#[derive(Debug, Clone, Default)]
pub struct Catalog {
    v1: BTreeMap<String, Season>,
    v2: BTreeMap<String, Season>,
    v2_permanent: v2::PermanentCatalog,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u32,
    sources: Vec<Value>,
    #[serde(deserialize_with = "unique_seasons")]
    v1: BTreeMap<String, Season>,
    #[serde(deserialize_with = "unique_seasons")]
    v2: BTreeMap<String, Season>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Season {
    permanent: Vec<Good>,
    season: Vec<Good>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Good {
    good_id: String,
    display_name: String,
    item: Item,
    price: i64,
    avail_count: i64,
    start_ts: i64,
    end_ts: i64,
    #[serde(default)]
    item_supply_time: i64,
    #[serde(default)]
    progress_good_id: String,
    #[serde(default)]
    season_id: Option<String>,
    #[serde(default)]
    is_single: Option<i64>,
    #[serde(default)]
    slot_id: Option<i64>,
    #[serde(default)]
    slot_id1: Option<i64>,
    #[serde(default)]
    slot_id2: Option<i64>,
    #[serde(default)]
    title: Option<Value>,
    #[serde(default)]
    good_type: Option<String>,
    #[serde(default)]
    rarity: Option<String>,
}

struct ShopCandidate<'a> {
    good: &'a Good,
    permanent: bool,
    native_id: Option<&'a str>,
    mapped_supply_time: i64,
}

enum ShopAction {
    List,
    Buy,
}

impl ShopCandidate<'_> {
    fn available(
        &self,
        package: &Package,
        now: i64,
        reference_now: Option<i64>,
        action: ShopAction,
    ) -> bool {
        if !self.good.open(now) || !self.good.item.supported(package) {
            return false;
        }
        let Some(reference_now) = reference_now else {
            return true;
        };
        // V2 展示按目录原始上架时间，常设购买采用映射时间，特设购买只受商品与赛季窗口限制。
        match action {
            ShopAction::List => self.good.item_supply_time <= reference_now,
            ShopAction::Buy => !self.permanent || self.mapped_supply_time <= reference_now,
        }
    }
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Item {
    id: String,
    count: i64,
    #[serde(rename = "type")]
    ty: String,
}

fn invalid_catalog() -> RuleError {
    RuleError::internal("危机合约商店目录缺失、无效或不受支持")
}

fn valid_text(value: &str) -> bool {
    !value.is_empty() && value.trim() == value && !value.chars().any(char::is_control)
}

fn client_nonnegative(value: i64) -> bool {
    (0..=CLIENT_MAX).contains(&value)
}

/// JSON 对象重复赛季键也必须拒绝，不能按后一个条目静默覆盖。
fn unique_seasons<'de, D>(deserializer: D) -> Result<BTreeMap<String, Season>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct Seasons;
    impl<'de> Visitor<'de> for Seasons {
        type Value = BTreeMap<String, Season>;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("a season object without duplicate keys")
        }

        fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
        where
            A: MapAccess<'de>,
        {
            let mut seasons = BTreeMap::new();
            while let Some((key, value)) = map.next_entry::<String, Season>()? {
                if seasons.insert(key, value).is_some() {
                    return Err(serde::de::Error::custom("duplicate crisis shop season"));
                }
            }
            Ok(seasons)
        }
    }
    deserializer.deserialize_map(Seasons)
}

impl Catalog {
    /// 只解析编译时嵌入的有来源目录；无 IO，无缺省价格或 panic。
    pub fn load() -> Result<Self, RuleError> {
        let document: Document = dtnext_json::from_str(CATALOG).map_err(|_| invalid_catalog())?;
        if document.version != 1
            || document.sources.is_empty()
            || document
                .sources
                .iter()
                .any(|source| !source.is_object() && !source.as_str().is_some_and(valid_text))
        {
            return Err(invalid_catalog());
        }
        for (v2, seasons) in [(false, &document.v1), (true, &document.v2)] {
            let mut definitions: BTreeMap<&str, (&Good, bool)> = BTreeMap::new();
            for (season_id, season) in seasons {
                if !valid_text(season_id)
                    || season.permanent.len() > i32::MAX as usize
                    || season.season.len() > i32::MAX as usize
                {
                    return Err(invalid_catalog());
                }
                let mut ids = BTreeSet::new();
                for (good, permanent) in season
                    .permanent
                    .iter()
                    .map(|good| (good, true))
                    .chain(season.season.iter().map(|good| (good, false)))
                {
                    if !ids.insert(&good.good_id) {
                        return Err(invalid_catalog());
                    }
                    good.validate(v2, permanent)?;
                    if let Some((previous, previous_permanent)) =
                        definitions.get(good.good_id.as_str())
                    {
                        if *previous_permanent != permanent || !good.same_definition(previous) {
                            return Err(invalid_catalog());
                        }
                    } else {
                        definitions.insert(good.good_id.as_str(), (good, permanent));
                    }
                }
            }
        }
        let v2_permanent = v2::PermanentCatalog::load(&document)?;
        Ok(Self {
            v1: document.v1,
            v2: document.v2,
            v2_permanent,
        })
    }

    fn season<'a>(&'a self, tables: &CrisisTables, v2: bool) -> Option<(&'a Season, String)> {
        let (seasons, season_id) = if v2 {
            (&self.v2, tables.v2_season_id())
        } else {
            let season_id = tables.v1_season_id();
            let season_id = if season_id.is_empty() {
                tables.v1_rules.permanent_shop_season_id.clone()?
            } else {
                season_id
            };
            (&self.v1, season_id)
        };
        Some((seasons.get(&season_id)?, season_id))
    }

    fn candidates<'a>(
        &'a self,
        season: Option<&'a Season>,
        v2: bool,
        permanent: bool,
    ) -> impl Iterator<Item = ShopCandidate<'a>> {
        let goods = season.map_or(&[][..], |season| {
            if permanent {
                &season.permanent
            } else {
                &season.season
            }
        });
        goods
            .iter()
            .chain(self.v2_permanent.extra_goods(v2, permanent))
            .map(move |good| ShopCandidate {
                good,
                permanent,
                native_id: self.v2_permanent.native_id(v2, &good.good_id),
                mapped_supply_time: self.v2_permanent.supply_time(good),
            })
    }

    /// 官方旧商品 id 没有可信映射时，不能把其正购买计数视为本服限购零次。
    /// 必须比较本代际所有赛季的精确 id；旧赛季本服记录不应误锁新赛季。
    fn has_unmapped_purchases(
        &self,
        v2: bool,
        season: &str,
        permanent: bool,
        counts: &BTreeMap<String, i64>,
    ) -> bool {
        let seasons = if v2 { &self.v2 } else { &self.v1 };
        let mut known: BTreeSet<&str> = seasons
            .values()
            .flat_map(|season| season.permanent.iter().chain(&season.season))
            .map(|good| good.good_id.as_str())
            .collect();
        self.v2_permanent.add_known_ids(v2, &mut known);
        counts.iter().any(|(id, count)| {
            *count > 0
                && !known.contains(id.as_str())
                && (!v2 || v2::history_affects(id, season, permanent))
        })
    }
}

impl Good {
    /// 未映射历史只阻止依赖完整购买记录的有限商品；列表与购买共用此判断。
    fn history_allowed(&self, unmapped_purchases: bool) -> bool {
        !unmapped_purchases || self.avail_count == -1
    }

    /// 常设商品跨赛季继续使用同一购买计数；仅允许展示排序等字段变化。
    fn same_definition(&self, previous: &Self) -> bool {
        self.display_name == previous.display_name
            && self.item == previous.item
            && self.price == previous.price
            && self.avail_count == previous.avail_count
            && self.start_ts == previous.start_ts
            && self.end_ts == previous.end_ts
            && self.item_supply_time == previous.item_supply_time
            && self.progress_good_id == previous.progress_good_id
            && self.is_single.unwrap_or(1) == previous.is_single.unwrap_or(1)
            && self.good_type.as_deref().unwrap_or("NORMAL")
                == previous.good_type.as_deref().unwrap_or("NORMAL")
    }

    fn validate(&self, v2: bool, permanent: bool) -> Result<(), RuleError> {
        if !valid_text(&self.good_id)
            || !valid_text(&self.display_name)
            || !valid_text(&self.item.id)
            || !valid_text(&self.item.ty)
            || self.item.count <= 0
            || self.item.count > CLIENT_MAX
            || !client_nonnegative(self.price)
            || (self.avail_count != -1 && !client_nonnegative(self.avail_count))
            || self.start_ts < 0
            || self.end_ts < 0
            || !((self.start_ts == 0 && self.end_ts == 0) || (self.end_ts > self.start_ts))
            || self.item_supply_time < -1
            || !self.progress_good_id.is_empty()
            || self.good_type.as_deref().is_some_and(|ty| ty != "NORMAL")
            || self.is_single.is_some_and(|value| value != 0 && value != 1)
            || [self.slot_id, self.slot_id1, self.slot_id2]
                .into_iter()
                .flatten()
                .any(|value| !client_nonnegative(value))
            || self.season_id.as_deref().is_some_and(|id| !valid_text(id))
            || self
                .rarity
                .as_deref()
                .is_some_and(|rarity| !valid_text(rarity))
        {
            return Err(invalid_catalog());
        }
        if let Some(title) = &self.title {
            let valid = if v2 {
                title
                    .as_str()
                    .is_some_and(|value| value.is_empty() || valid_text(value))
            } else {
                title.as_i64().is_some_and(|value| (0..=2).contains(&value))
            };
            if !valid {
                return Err(invalid_catalog());
            }
        }
        // 皮肤只能解锁一次；不能以堆叠数量或无限限购制造多次付费。
        if (self.item.ty == "CHAR_SKIN"
            || (permanent && self.item.ty == "FURN" && self.is_single.unwrap_or(1) == 1))
            && (self.item.count != 1 || self.avail_count != 1)
        {
            return Err(invalid_catalog());
        }
        Ok(())
    }

    fn open(&self, now: i64) -> bool {
        // 0/0 是目录显式标记的历史归档，不能擅自延长到未来日期。
        (self.start_ts == 0 && self.end_ts == 0) || (self.start_ts <= now && now < self.end_ts)
    }

    fn to_json(&self, package: &Package, season_id: &str, v2: bool, index: usize) -> Value {
        let rarity = self.rarity.clone().unwrap_or_else(|| {
            package
                .record(ITEM_TABLE, ITEMS_CONTAINER, &self.item.id)
                .and_then(|item| item.i64("Rarity"))
                .and_then(|value| package.enum_name("enum__Torappu_ItemRarity", value))
                .unwrap_or("TIER_1")
                .to_string()
        });
        let title = self
            .title
            .clone()
            .unwrap_or_else(|| if v2 { json!("None") } else { json!(2) });
        json!({
            "goodId": self.good_id,
            "displayName": self.display_name,
            "item": self.item.to_json(),
            "price": self.price,
            "availCount": self.avail_count,
            "progressGoodId": "",
            "itemSupplyTime": self.item_supply_time,
            "seasonId": self.season_id.as_deref().unwrap_or(season_id),
            "isSingle": self.is_single.unwrap_or(1),
            "slotId": self.slot_id.unwrap_or(index as i64),
            "slotId1": self.slot_id1.unwrap_or(index as i64),
            "slotId2": self.slot_id2.unwrap_or(0),
            "title": title,
            "goodType": "NORMAL",
            "rarity": rarity,
            "startTs": self.start_ts,
            "endTs": self.end_ts,
        })
    }
}

impl Item {
    fn supported(&self, package: &Package) -> bool {
        match self.ty.as_str() {
            "CHAR" => package
                .record(CHARACTER_TABLE, CHARS_CONTAINER, &self.id)
                .is_some(),
            "CHAR_SKIN" => package
                .record(SKIN_TABLE, SKINS_CONTAINER, &self.id)
                .is_some(),
            "FURN" => package
                .root_record(BUILDING_TABLE, BUILDING_ROOT_CLASS)
                .and_then(|root| root.table("CustomData"))
                .and_then(|custom| custom.list("Furnitures"))
                .is_some_and(|list| {
                    (0..list.len()).any(|index| {
                        list.table(index).is_some_and(|entry| {
                            entry.str("Key") == Some(self.id.as_str())
                                && entry.table("Value").is_some()
                        })
                    })
                }),
            ty if matches!(ty, "MATERIAL" | "CARD_EXP")
                || dtnext_rules_core::item::status_field(ty).is_some() =>
            {
                package
                    .record(ITEM_TABLE, ITEMS_CONTAINER, &self.id)
                    .and_then(|item| item.i64("ItemType"))
                    .and_then(|value| package.enum_name(ITEM_TYPE_ENUM, value))
                    == Some(ty)
            }
            _ => false,
        }
    }

    fn to_json(&self) -> Value {
        json!({"id": self.id, "count": self.count, "type": self.ty})
    }
}

fn partition(v2: bool) -> &'static str {
    if v2 {
        "crisisV2"
    } else {
        "crisis"
    }
}

/// 读取原生 shop；缺字段可使用空值，已有错误字段不静默修复。
fn read_shop(state: &mut PlayerState, v2: bool) -> Result<Value, RuleError> {
    let root = state.get(&[partition(v2)]);
    if root.as_ref().is_some_and(|value| !value.is_object()) {
        return Err(RuleError::internal("危机合约存档分区无效"));
    }
    let shop = root.as_ref().and_then(|root| root.get("shop"));
    let shop = match shop {
        None => json!({"coin": 0, "info": [], "progressInfo": {}}),
        Some(value) if value.is_object() => value.clone(),
        _ => return Err(RuleError::internal("危机合约商店状态无效")),
    };
    balance(shop.get("coin"))?;
    purchase_counts(&shop)?;
    Ok(shop)
}

fn balance(value: Option<&Value>) -> Result<i64, RuleError> {
    match value {
        None => Ok(0),
        Some(value) => value
            .as_i64()
            .filter(|count| *count >= 0)
            .ok_or_else(|| RuleError::internal("危机合约商店币余额无效")),
    }
}

/// 不迁移未知 id，也不合并既有重复条目以掩盖损坏的购买记录。
fn purchase_counts(shop: &Value) -> Result<BTreeMap<String, i64>, RuleError> {
    let mut counts = BTreeMap::new();
    let Some(info) = shop.get("info") else {
        return Ok(counts);
    };
    let info = info
        .as_array()
        .ok_or_else(|| RuleError::internal("危机合约购买记录无效"))?;
    for entry in info {
        let id = entry
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| valid_text(id))
            .ok_or_else(|| RuleError::internal("危机合约购买记录 id 无效"))?;
        let count = entry
            .get("count")
            .and_then(Value::as_i64)
            .filter(|count| *count >= 0)
            .ok_or_else(|| RuleError::internal("危机合约购买记录数量无效"))?;
        if counts.insert(id.to_string(), count).is_some() {
            return Err(RuleError::internal("危机合约购买记录 id 重复"));
        }
    }
    Ok(counts)
}

/// 原生 getGoodList：空目录、缺内容包或该内容包不支持的商品不进入列表。
/// 存在未映射历史正购买计数时隐藏有限商品，不伪造其剩余限购数量。
pub fn list(
    state: &mut PlayerState,
    package: Option<&Package>,
    tables: &CrisisTables,
    now: i64,
    v2: bool,
) -> Result<Value, RuleError> {
    if !v2 {
        super::v1::check_entry(state)?;
    }
    let mut result = json!({"permanent": [], "season": [], "progressGoodList": {}});
    let Some(package) = package else {
        return Ok(result);
    };
    let catalog = &tables.shop;
    let permanent_catalog = &catalog.v2_permanent;
    let (season, season_id) = catalog.season(tables, v2).unzip();
    let season_id = season_id.as_deref().unwrap_or_default();
    let shop = read_shop(state, v2)?;
    let ledger = PurchaseLedger::load(state, v2, &shop)?;
    let reference_now = v2.then(|| tables.v2_schedule.reference_now(now));
    for (key, permanent) in [("permanent", true), ("season", false)] {
        if !permanent && !season_shop_open(tables, now, v2) {
            continue;
        }
        let unmapped = catalog.has_unmapped_purchases(v2, season_id, permanent, &ledger.own);
        let list: Vec<_> = catalog
            .candidates(season, v2, permanent)
            .enumerate()
            .filter(|(_, candidate)| {
                candidate.good.history_allowed(unmapped)
                    && candidate.available(package, now, reference_now, ShopAction::List)
            })
            .map(|(index, candidate)| {
                let good = candidate.good;
                let mut item = good.to_json(package, season_id, v2, index);
                let wire_id = if v2 {
                    candidate.native_id.unwrap_or(&good.good_id)
                } else {
                    &good.good_id
                };
                item["goodId"] = json!(wire_id);
                if good.avail_count >= 0 {
                    let counted = ledger.own.get(wire_id).copied().unwrap_or(0);
                    let purchased = ledger.effective(permanent_catalog, good, v2);
                    let external = purchased.saturating_sub(counted);
                    item["availCount"] = json!(good.avail_count.saturating_sub(external).max(0));
                }
                if v2 && permanent {
                    item["itemSupplyTime"] =
                        json!(tables.v2_schedule.shift_time(candidate.mapped_supply_time));
                }
                if v2 && !permanent {
                    item["startTs"] = json!(tables.v2_schedule.shop_start());
                    item["endTs"] = json!(tables.v2_schedule.shop_end());
                    item["rarity"] = json!(permanent_catalog.rarity(good));
                }
                item
            })
            .collect();
        result[key] = json!(list);
    }
    if v2 {
        permanent_catalog.append_progress(&mut result, package, season_id, tables, now);
    }
    Ok(result)
}

fn season_shop_open(tables: &CrisisTables, now: i64, v2: bool) -> bool {
    if v2 {
        tables.v2_schedule.shop_open(now)
    } else {
        !tables.v1_season_id().is_empty() && tables.v1_rules.rewards_open(now)
    }
}

struct PurchaseLedger {
    own: BTreeMap<String, i64>,
    other: BTreeMap<String, i64>,
}

impl PurchaseLedger {
    fn load(state: &mut PlayerState, v2: bool, shop: &Value) -> Result<Self, RuleError> {
        Ok(Self {
            own: purchase_counts(shop)?,
            other: purchase_counts(&read_shop(state, !v2)?)?,
        })
    }

    fn effective(&self, catalog: &v2::PermanentCatalog, good: &Good, v2: bool) -> i64 {
        let local = self.own.get(&good.good_id).copied().unwrap_or(0);
        let imported = catalog
            .native_id(v2, &good.good_id)
            .and_then(|key| self.own.get(key).copied())
            .unwrap_or(0);
        if let Some((other, native)) = catalog.shared_key(v2, good) {
            let other_local = self.other.get(&other).copied().unwrap_or(0);
            let other_imported = self.other.get(native).copied().unwrap_or(0);
            // 两个商店的库存互通，同一购买可能出现在两个原生台账。
            local
                .saturating_add(other_local)
                .saturating_add(imported.max(other_imported))
        } else {
            local.saturating_add(imported)
        }
    }
}

fn check_capacity(
    state: &mut PlayerState,
    reward: &RewardBundle,
    unique_furniture: bool,
) -> Result<(), RuleError> {
    let path = if let Some(field) = dtnext_rules_core::item::status_field(&reward.item_type) {
        vec!["status", field]
    } else if reward.item_type == "FURN" {
        vec!["building", "furniture", reward.id.as_str(), "count"]
    } else if reward.item_type == "CHAR_SKIN" {
        let owned = state.get(&["skin", "characterSkins", &reward.id]);
        return match owned {
            None => Ok(()),
            Some(value) if value.as_i64() == Some(0) => Ok(()),
            Some(value) if value.as_i64() == Some(1) => {
                Err(RuleError::bad_request("已拥有该危机合约商店时装"))
            }
            _ => Err(RuleError::internal("危机合约商店时装拥有状态无效")),
        };
    } else {
        vec!["inventory", reward.id.as_str()]
    };
    let current = match state.get(&path) {
        None => 0,
        Some(value) => value
            .as_i64()
            .filter(|value| *value >= 0)
            .ok_or_else(|| RuleError::internal("危机合约商品库存无效"))?,
    };
    if unique_furniture && current > 0 {
        return Err(RuleError::bad_request("已拥有该危机合约商店唯一家具"));
    }
    current
        .checked_add(reward.count)
        .ok_or_else(|| RuleError::internal("危机合约商品库存溢出"))?;
    Ok(())
}

/// 原子购买：校验目录、分区、数量、限购、余额及库存，完整发货后才发布状态。
pub fn buy(
    state: &mut PlayerState,
    package: Option<&Package>,
    tables: &CrisisTables,
    now: i64,
    v2: bool,
    good_id: &str,
    count: i64,
    perm: Option<i64>,
) -> Result<CrisisEmptyOutcome, RuleError> {
    if !v2 {
        super::v1::check_entry(state)?;
    }
    if !valid_text(good_id) || count <= 0 || count > CLIENT_MAX {
        return Err(RuleError::bad_request("危机合约商品 id 或购买数量无效"));
    }
    let package = package.ok_or_else(|| RuleError::bad_request("危机合约商店缺少内容包"))?;
    let catalog = &tables.shop;
    let permanent_catalog = &catalog.v2_permanent;
    let (season, season_id) = catalog.season(tables, v2).unzip();
    let season_id = season_id.as_deref().unwrap_or_default();
    let candidate = [true, false]
        .into_iter()
        .flat_map(|permanent| catalog.candidates(season, v2, permanent))
        .find(|candidate| candidate.good.good_id == good_id || candidate.native_id == Some(good_id))
        .ok_or_else(|| RuleError::bad_request("危机合约商品不属于当前赛季"))?;
    let permanent = candidate.permanent;
    let good = candidate.good;
    if (!v2 && perm.is_some_and(|flag| flag != i64::from(permanent)))
        || (!permanent && !season_shop_open(tables, now, v2))
    {
        return Err(RuleError::bad_request(
            "危机合约商品分区不符或特设商店未开放",
        ));
    }
    if v2 && perm.is_some_and(|flag| flag != 0 && flag != 1) {
        return Err(RuleError::bad_request("危机合约商品商店分区无效"));
    }
    let reference_now = v2.then(|| tables.v2_schedule.reference_now(now));
    if !candidate.available(package, now, reference_now, ShopAction::Buy) {
        return Err(RuleError::bad_request(
            "危机合约商品未开放或当前内容包不支持",
        ));
    }
    let mut next = state.fork();
    let mut shop = read_shop(&mut next, v2)?;
    let ledger = PurchaseLedger::load(&mut next, v2, &shop)?;
    if !good.history_allowed(catalog.has_unmapped_purchases(v2, season_id, permanent, &ledger.own))
    {
        return Err(RuleError::bad_request(
            "危机合约存在未迁移的历史购买记录，暂不可购买有限商品",
        ));
    }
    let purchased = ledger.own.get(&good.good_id).copied().unwrap_or(0);
    let purchased = purchased
        .checked_add(count)
        .filter(|value| *value <= CLIENT_MAX)
        .ok_or_else(|| RuleError::bad_request("危机合约商品购买次数溢出"))?;
    if good.avail_count >= 0
        && ledger
            .effective(permanent_catalog, good, v2)
            .saturating_add(count)
            > good.avail_count
    {
        return Err(RuleError::bad_request("危机合约商品超过限购次数"));
    }
    let cost = good
        .price
        .checked_mul(count)
        .ok_or_else(|| RuleError::bad_request("危机合约商品总价溢出"))?;
    let coins = balance(shop.get("coin"))?
        .checked_sub(cost)
        .filter(|coins| *coins >= 0)
        .ok_or_else(|| RuleError::bad_request("危机合约商店币不足"))?;
    let amount = good
        .item
        .count
        .checked_mul(count)
        .filter(|amount| *amount <= CLIENT_MAX)
        .ok_or_else(|| RuleError::bad_request("危机合约商品发放数量溢出"))?;
    let reward = RewardBundle::new(&good.item.id, amount, &good.item.ty);
    check_capacity(
        &mut next,
        &reward,
        permanent && good.item.ty == "FURN" && good.is_single.unwrap_or(1) == 1,
    )?;
    let items = grant_rewards(&mut next, Some(package), now, std::slice::from_ref(&reward))?;
    if !matches!(items.as_slice(), [item] if item.id == reward.id
        && item.ty == reward.item_type && item.count == reward.count)
    {
        return Err(RuleError::internal("危机合约商店商品未完整发放"));
    }
    shop["coin"] = json!(coins);
    if shop.get("info").is_none() {
        shop["info"] = json!([]);
    }
    let info = shop["info"]
        .as_array_mut()
        .ok_or_else(|| RuleError::internal("危机合约购买记录无效"))?;
    if let Some(entry) = info
        .iter_mut()
        .find(|entry| entry.get("id").and_then(Value::as_str) == Some(good.good_id.as_str()))
    {
        entry["count"] = json!(purchased);
    } else {
        info.push(json!({"id": good.good_id, "count": purchased}));
    }
    next.set_value(&[partition(v2), "shop"], shop)?;
    *state = next;
    Ok(CrisisEmptyOutcome {
        items,
        changed: true,
    })
}
