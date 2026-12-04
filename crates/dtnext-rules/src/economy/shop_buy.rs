//! /shop/* 写端点（切片 70）：18 个 buy / decompose / useVoucherSkin。
//!
//! 语义对齐参考实现 `D:/develop/DoctorateTs/app/game/modules/shop/`（logic/low-high.ts、
//! logic/fes.ts、logic/misc.ts、logic/social.ts、character/troop.ts）与客户端 2.7.71 CS 契约，
//! 但不移植参考实现的经济缺陷：
//!
//! - 先校验后写：数量必须正整数，限购/余额/未知商品/已拥有一律业务拒绝；
//!   分片将拒绝转成原生可识别错误，不依赖 result 或空 delta，不提交玩家变更；
//! - `buyFurniGroup` 全成或全败；进度商品（HS/CLASSIC `progressGoodId`）一次只买 1 档；
//! - 真实付款与待展示收据由分片支付账本处理；规则层处理实际发货。
//!   静态目录显式零价且有限购的 GP 可以直接领。
//! - `buyGachaSkinGood` 只出售明确配置了范围、权重和限购的盲盒；
//! - 切片 161（task-93）：GP 礼包先过目录（内容包 `ShopGPDataDict`）+ 组/商品时间窗 + 等级校验
//!   （与列表端点共用 `ShopTables::gp_pack_sellable`）；月卡由已付款订单的独立发货规则处理。
//! - 兑换券按指定有效实例扣除；限时奖励缺来源期限时明确拒绝。
//!
//! 商品数据源是 `data/shop/*.json` 静态售卖表（与只读列表端点同一份）。限定商店（LMTGS）
//! 例外：商品按当期 LIMITED 池运行时生成（`limited_shop`），购买与列表共用同一份清单。

#[allow(dead_code)]

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::calendar::civil_from_days;
use crate::grant::{merge_item, RewardBundle};
use crate::item::{is_consumable_type, status_field};
use crate::shop::{bought_count, good_window_open, skin_exists, store_key, ShopListKind, ShopTables};
use crate::shop_items::{charge_consumable, grant_rewards};
use crate::template_shop::act38side as firework_exchange;
use crate::{GrantedItem, RuleError};

/// 购买结果：`accepted = false` 表示业务拒绝且未提交状态；调用方必须返回明确错误。
#[derive(Debug, Clone, Default)]
pub struct BuyOutcome {
    pub accepted: bool,
    pub items: Vec<GrantedItem>,
    /// `/shop/buyGachaSkinGood` 的皮肤 id（无盲盒数据时为 None）。
    pub skin_id: Option<String>,
}

impl BuyOutcome {
    fn accepted(items: Vec<GrantedItem>) -> Self {
        Self {
            accepted: true,
            items,
            skin_id: None,
        }
    }

    fn rejected() -> Self {
        Self::default()
    }
}

const ITEM_TABLE: &str = "item_table";
const ITEM_CONTAINER: &str = "Items";
const ITEM_TYPE_ENUM: &str = "enum__Torappu_ItemType";
const ITEM_TYPE_FIELD: &str = "ItemType";
const DIAMOND: &str = "4002";
const FURNI_COIN: &str = "3401";
const GACHA_TABLE: &str = "gacha_table";
const GACHA_CLASS: &str = "clz_Torappu_GachaData";
const CHAR_TABLE: &str = "character_table";
const CHAR_CONTAINER: &str = "Characters";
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

/// 当前持有量（status 字段 / consumable / inventory 三分支，与 item::deduct 同口径）。
fn balance(state: &mut PlayerState, ty: &str, item_id: &str) -> i64 {
    if let Some(field) = status_field(ty) {
        return state.get_i64(&["status", field]).unwrap_or(0);
    }
    if is_consumable_type(ty) {
        let path = ["consumable", item_id, "", "count"];
        return state.get_i64(&path).unwrap_or(0);
    }
    state.inventory_count(item_id)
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
    match currency {
        Currency::SocialPoint => {
            let held = state.get_i64(&["status", "socialPoint"]).unwrap_or(0);
            if held < amount {
                return Ok(false);
            }
            state.set_i64(&["status", "socialPoint"], held - amount)?;
            Ok(true)
        }
        Currency::Item { id, ty } => {
            let resolved = item_type_of(package, id).or_else(|| ty.clone());
            let ty = resolved.as_deref().unwrap_or("");
            if is_consumable_type(ty) {
                return charge_consumable(state, now, id, None, amount);
            }
            let held = balance(state, ty, id);
            if held < amount {
                return Ok(false);
            }
            if ty == "GOLD" {
                crate::item::debit_gold(state, package, now, amount)?;
                return Ok(true);
            }
            if let Some(field) = status_field(ty) {
                state.set_i64(&["status", field], held - amount)?;
                return Ok(true);
            }
            state.inventory_add(id, -amount)?;
            Ok(true)
        }
    }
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
    // 只写 `info` 叶子：若整节点写回，PlayerState 会把 `shop.<store>` 存成 Raw，
    // 之后按 `shop.<store>.progressInfo...` 这类更深路径读写都会命中非对象。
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
    // 限购计数只读 `info` 叶子（record_gp_purchase 也只写该叶子，避免整节点
    // 变成 Raw 后深层路径读不到——切片 70 实测曾因此绕过 GP 限购）。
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
fn gp_ticket_price(package: &Package, ticket_id: &str) -> Option<i64> {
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

/// 8 个普通商店 + 信用商店的购买（6005/6004/蓝票/4006/EPGS/REP/LMTGS/信用）。
///
/// `kind` 必须是 [`ShopListKind::Low`] / `High` / `Classic` / `Extra` / `Lmtgs` / `Epgs` /
/// `Rep` / `Social` 之一；其余种类返回 400（路由层不该走到这里）。
/// 本地时区（UTC+8）04:00 为每周/每月重置锚点：把时间平移到「重置后当天 0 点」再取日期。
const RESET_OFFSET_SECS: i64 = 4 * 3600;

/// 月序号（年 * 100 + 月），按本地时区 04:00 重置边界计算。
fn month_index(now: i64) -> i64 {
    let days = (now + RESET_OFFSET_SECS).div_euclid(86_400);
    let (year, month, _) = civil_from_days(days);
    year * 100 + month
}

/// 采购凭证区（ES）的月度轮换项：官方 `ES_xShdShopMonth*` 分区的模组数据块每月月初
/// 重置兑换次数为 4（PRTS 采购凭证区）。同区 Perm（常驻）/Temp（信物批次）是不定期轮换，
/// 没有固定周期 → 只清 `ES_xShdShopMonth` 前缀的购买记录（数据驱动，不硬编码 item id）。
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

/// 凭证区每月 1 日 04:00（本地时区）的惰性轮转。
///
/// 官方语义（PRTS 采购中心/凭证交易所 + 2026-11-11 官服存档实证）：
/// - 资质凭证区（`shop.LS`）：「每月 1 日 4:00 清空一次购买记录，并重置所有物品的库存」
///   → 清 `shop.LS.info`（官服档 LS.info 就是 `[]`）；
/// - 高级凭证区（`shop.HS`）：「寻访凭证/十连寻访凭证、中坚寻访凭证/十连中坚寻访凭证、
///   加急许可和模组数据块的刷新时间：每月 1 日 4:00」→ **只把当月商品的阶梯进度归零**
///   （progressInfo 里 key 月份后缀 = 当月的条目），旧月 key 保留；
/// - 通用凭证区（`shop.CLASSIC`）：「中坚寻访凭证/十连中坚寻访凭证每月 1 日 4:00 清除购买记录」
///   → 同口径按当月 progress key 归零。
/// - **禁止整块清 `HS.info` / `CLASSIC.info`**：官服档 HS.info 31 条 = 30 条 `count=0` 常驻
///   皮肤结构项（`HS_31xxx`，`goodEndTime=-1`）+ 1 条历史购买 `HS_2086 count=1`；CLASSIC.info
///   30 条 `KS_6xxx` 常驻皮肤。这些是客户端初始玩家数据带的结构项（LocalArknights
///   `data/defaultSyncData.json` 的 level-1 模板就带 HS/CLASSIC 各 29 条 count=0），不是购买
///   记录，按月的只是「寻访/加急/模组数据块」等阶梯商品。参考 `tmp/s152/shop-notes.md`。
/// - 采购凭证区（`shop.ES`）：只有 `ES_xShdShopMonth*`（模组数据块）按「每月月初刷新重置
///   兑换次数为 4 次」清月度购买记录；Perm/Temp/批次商品官方「不定期追加和刷新」且没有
///   批次数据 → 保留。
///
/// 情报凭证区（REP）/寻访参数模型（EPGS）的官方周期是「活动批次 / 无限库存」，内容包与外置表
/// 都没有批次清单 → 不做月度轮转（NOTES 记录保留）。
///
/// 重置月份记在 dnExt（服务端专用，不下发客户端），同一时刻重复调用幂等，WAL 重放按记录
/// 时间戳重算也一致。首次见到没有月键的存档（外部导入 / 新档）一律只记基线、不清档：
/// 存档里没有可信的「上次重置月份」（`shop.LS.curShopId` 不可反推，见函数内注释），
/// 与其冒险洗掉当月购买记录，不如让玩家少刷新一次限购（player-safe）。
/// 之后只要 dnExt 有月键，跨月仍按官方月初重置。时钟回拨（月键晚于当前月）一律不动档。
/// 高级/通用凭证区阶梯商品的当月编号：`12*(year-2019) - 5 + month`（参考实现
/// DoctoratePy `shop.py` 注释 `ShopNumber = 12n + (m-5) + 1`；2026-11 ⇒ 90，与官方抓包
/// `HS_3091.progressGoodId=AAA90`、`goodStartTime=2026-11-01 04:00+08` 一致）。
fn month_progress_suffix(now: i64) -> i64 {
    let month = month_index(now);
    let year = month / 100;
    let month_of_year = month % 100;
    12 * (year - 2019) - 5 + month_of_year
}

/// key 末尾的数字后缀（`AAA90` → 90；`OLD1` → 1；无数字 → None）。
fn key_month_suffix(key: &str) -> Option<i64> {
    let digits: String = key
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if digits.is_empty() {
        return None;
    }
    digits.chars().rev().collect::<String>().parse().ok()
}

/// 把 `shop.<section>.progressInfo` 里「当月商品」的阶梯进度归零（`count=0/order=1`），
/// 旧月 key 原样保留；返回是否发生改动。
fn reset_scoped_progress(
    state: &mut PlayerState,
    section: &str,
    suffix: i64,
) -> Result<bool, RuleError> {
    let path = ["shop", section, "progressInfo"];
    let Some(progress) = state.get(&path).filter(Value::is_object) else {
        return Ok(false);
    };
    let mut map = progress.as_object().expect("filtered to object").clone();
    let mut changed = false;
    for (key, entry) in map.iter_mut() {
        if key_month_suffix(key) != Some(suffix) {
            continue;
        }
        let Some(entry) = entry.as_object_mut() else {
            continue;
        };
        let count = entry.get("count").and_then(Value::as_i64).unwrap_or(0);
        let order = entry.get("order").and_then(Value::as_i64).unwrap_or(1);
        if count != 0 || order != 1 {
            entry.insert("count".to_string(), json!(0));
            entry.insert("order".to_string(), json!(1));
            changed = true;
        }
    }
    if changed {
        state.set_value(&path, Value::Object(map))?;
    }
    Ok(changed)
}

pub fn refresh_monthly_shop(state: &mut PlayerState, now: i64) -> Result<bool, RuleError> {
    let month = month_index(now);
    let stored = crate::ext::ext_get_i64(state, &["shop", "lsResetMonth"]);
    if stored == Some(month) {
        return Ok(false);
    }
    if let Some(stored) = stored {
        if stored > month {
            // 时钟回拨 / 更早时间戳的重放：不清档，等时间追平后再按跨月处理。
            return Ok(false);
        }
    } else {
        // 首次见到存档（外部导入 / 新档没有 dnExt 月键）：只记基线、不清档。
        // 不能按 `shop.LS.curShopId` 反推「存档月份」：官方存档（2026-11-11 抓取）的
        // curShopId=`lggShdShopnumber90`（编号公式 ⇒ 2026-10），真实档（lastRefreshTs
        // 1760000000 = 2025-10）是 69（公式 ⇒ 2025-01，比存档时间早 9 个月）——编号只在
        // 特定时机递增，不代表存档所在月。据此判「已跨月」会在导入当天把 HS.info 的 31 条
        // 当月购买记录洗成 []（2026-11-12 官服存档对拍，shop 分区 47 条差异）。
        crate::ext::ext_set_i64(state, &["shop", "lsResetMonth"], month)?;
        // 隐藏基线同样是持久化变更；调用方必须提交收据，跨月才能正确识别重置。
        return Ok(true);
    }
    // —— 真正的月度重置（普通跨月，或首次见到已跨月的存档）——
    // 各分区只在存档里已有对应节点时清（不凭空建空节点，减少首同步 delta）。
    if state.get(&["shop", "LS", "info"]).is_some() {
        state.set_value(&["shop", "LS", "info"], json!([]))?;
    }
    // HS/CLASSIC 只归零「当月」阶梯进度（key 数字后缀 = 当月商品编号）。
    // 旧月 key 与常驻皮肤信息项一律保留：官服存档证明 HS.info 31 条 / CLASSIC.info 30 条
    // 是跨月常驻结构项，整块清空会洗掉历史购买（见 tmp/s152/shop-notes.md）。
    let suffix = month_progress_suffix(now);
    reset_scoped_progress(state, "HS", suffix)?;
    reset_scoped_progress(state, "CLASSIC", suffix)?;
    reset_es_month_purchases(state)?;
    crate::ext::ext_set_i64(state, &["shop", "lsResetMonth"], month)?;
    Ok(true)
}

pub fn buy_store_good(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    tables: &ShopTables,
    gacha: Option<&crate::gacha::GachaTables>,
    kind: ShopListKind,
    good_id: &str,
    count: i64,
) -> Result<BuyOutcome, RuleError> {
    atomic_purchase(state, |state| {
        let count = positive_count(count)?;
        if matches!(
            kind,
            ShopListKind::Low | ShopListKind::High | ShopListKind::Classic | ShopListKind::Extra
        ) {
            // 凭证区：先做每月 1 日 04:00 重置，再校验限购/阶梯档位（否则上月买满后永久不可买）。
            // Extra 只在该入口顺带清 ES 的月度模组数据块记录（其余 ES 商品不定期轮换，不清）。
            refresh_monthly_shop(state, now)?;
        }
        if kind == ShopListKind::Low {
            // 资质凭证区期次轮转（官服 playerDataDelta 实证）：必须在限购校验前完成，
            // 否则旧期次的 shop.LS.info 会把新期次商品误判为已购。
            crate::shop::refresh_ls_shop(state, tables, now)?;
        }
        if kind == ShopListKind::Social {
            // 信用商店：先做每日重置（跨日清空购买记录），再按当天商品校验限购。
            crate::credit_shop::refresh_daily(state, now)?;
        }
        let generated;
        let table = if kind == ShopListKind::Social {
            generated = tables.social_list(package, state, now);
            &generated
        } else if kind == ShopListKind::Lmtgs {
            // 限定商店商品按当期 LIMITED 池动态生成，与列表端点共用同一份清单。
            generated = crate::limited_shop::limit_list(tables.table(kind), gacha, now);
            &generated
        } else if kind == ShopListKind::Rep {
            generated = tables.rep_list_at(now);
            &generated
        } else {
            tables.table(kind)
        };
        if kind == ShopListKind::Low {
            // 期次截止后不再售卖（官方 getLowGoodList 的 shopEndTime）。
            let end = field_i64(table, "shopEndTime").unwrap_or(-1);
            if end > 0 && now > end {
                return Ok(BuyOutcome::rejected());
            }
        }
        if kind == ShopListKind::High || kind == ShopListKind::Classic {
            let Some(good) = find_good_list_good(table, "goodList", good_id) else {
                return Ok(BuyOutcome::rejected());
            };
            // 切片 141（D3）：过期/未开始的静态窗口一律拒绝；列表侧已不下发这些条目，
            // 这里防直接按 goodId 购买绕过。`goodEndTime=-1`/缺失=无期限。
            if !good_window_open(&good, now) {
                return Ok(BuyOutcome::rejected());
            }
            if let Some(progress_good_id) = field_str(&good, "progressGoodId") {
                if !progress_good_id.is_empty() {
                    if count != 1 {
                        return Err(RuleError::bad_request("阶梯商品一次只能购买一档"));
                    }
                    let outcome =
                        buy_progress_tier(state, package, now, table, kind, progress_good_id)?;
                    if outcome.accepted {
                        if let Some(pkg) = package {
                            crate::mission::on_shop_purchase(state, pkg, now, store_key(kind), 0)?;
                        }
                    }
                    return Ok(outcome);
                }
            }
            let Some((item_id, item_ty, item_count)) = good_item(&good) else {
                return Ok(BuyOutcome::rejected());
            };
            if item_id == firework_exchange::PERFUMER_SKIN
                && item_ty == "CHAR_SKIN"
                && state
                    .get_i64(&["skin", "characterSkins", &item_id])
                    .unwrap_or_default()
                    > 0
            {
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
            let Some(items) = settle_flat_good(
                state,
                package,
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
            return Ok(BuyOutcome::accepted(items));
        }

        let Some(good) = find_good_list_good(table, "goodList", good_id) else {
            return Ok(BuyOutcome::rejected());
        };
        if !good_window_open(&good, now) {
            // 采购凭证区（Extra）：静态窗口已过期/未开始 → 拒绝（与 shop.rs::retain_open_goods
            // 同口径；`goodEndTime=-1`/缺失表示无期限，可买）。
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
        let mut avail = avail;
        if kind == ShopListKind::Social && item_ty == crate::credit_shop::CHAR_TYPE {
            // 干员合同总量由信物数（charPurchase）控制：已达 6 个再买一律拒绝。
            // 当日 info 只用于展示/幂等，不参与合同限购（否则剩余量会与当日计数叠加误拒）。
            let bought = crate::credit_shop::purchased_count(state, &item_id);
            if bought.saturating_add(count) > crate::credit_shop::CONTRACT_MAX {
                return Ok(BuyOutcome::rejected());
            }
            avail = -1;
        }
        let Some(items) = settle_flat_good(
            state,
            package,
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
        // 任务事件：商店购买（BuyShopItem，LS/HS/ES 计次；SOCIAL 计次与社交点消耗）。
        if let Some(pkg) = package {
            let social_point = if kind == ShopListKind::Social {
                price.saturating_mul(count)
            } else {
                0
            };
            crate::mission::on_shop_purchase(state, pkg, now, store_key(kind), social_point)?;
        }
        Ok(BuyOutcome::accepted(items))
    })
}

/// 普通商品结算：限购 → 扣费 → 写购买记录 → 发货。任何校验失败返回 None（无副作用）。
#[allow(clippy::too_many_arguments)]
fn settle_flat_good(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    store: &str,
    good_id: &str,
    count: i64,
    unit_price: i64,
    avail: i64,
    currency: &Currency,
    item: (&str, &str, i64),
) -> Result<Option<Vec<GrantedItem>>, RuleError> {
    if exceeds_avail(state, store, good_id, count, avail) {
        return Ok(None);
    }
    let total = checked_product(unit_price, count)?;
    let qty = checked_product(item.2, count)?;
    if qty <= 0 || qty > i64::from(i32::MAX) {
        return Err(RuleError::internal("商品奖励数量无效或超出 Int32"));
    }
    if !charge(state, package, now, currency, total)? {
        return Ok(None);
    }
    record_purchase(state, store, good_id, count)?;
    let (item_id, item_ty, item_count) = item;
    let _ = item_count;
    if qty <= 0 {
        return Ok(Some(Vec::new()));
    }
    let items = grant_rewards(
        state,
        package,
        now,
        &[RewardBundle::new(item_id, qty, item_ty)],
    )?;
    Ok(Some(items))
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
    // 只写 SOCIAL 下的叶子字段：整节点写回会让 `shop.SOCIAL` 变成 Raw，之后
    // `shop.SOCIAL.charPurchase` 等更深路径读不到（旧实现曾因此报 INTERNAL_ERROR）。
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
    if !charge(state, package, now, &currency, price)? {
        return Ok(BuyOutcome::rejected());
    }
    let next = if (order as usize) < tiers.len() {
        json!({ "order": order + 1, "count": bought_times })
    } else {
        json!({ "order": order, "count": bought_times + 1 })
    };
    if !progress.is_object() {
        progress = json!({});
    }
    progress[progress_good_id] = next;
    state.set_value(&["shop", store, "progressInfo"], progress)?;
    let items = if item_count > 0 {
        grant_rewards(
            state,
            package,
            now,
            &[RewardBundle::new(item_id, item_count, item_ty)],
        )?
    } else {
        Vec::new()
    };
    if erato {
        firework_exchange::refresh_firework_exchange(state)?;
    }
    Ok(BuyOutcome::accepted(items))
}

/// 现金商店（钻石充值）：外部支付通道未接入，`free_cash` 为 false 时一律拒绝。
pub fn buy_cash_good(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    tables: &ShopTables,
    good_id: &str,
    free_cash: bool,
) -> Result<BuyOutcome, RuleError> {
    atomic_purchase(state, |state| {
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
        // fail-closed：异常/测试礼包（如夹具 CS_6 diamondNum=doubleCount=99999）一律不可售。
        // 加载期已在 ShopTables::from_dir 过滤一次，这里再复核一遍（覆盖 /pay/confirmOrder 的
        // 历史订单与其它表源注入的 goodId），避免 99999 源石超发。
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
        // 官方口径（PRTS 源石交易所）：首充总量由内容包 `doubleCount` 给出
        // （6 元档 1+2=3、30 元档 6+6=12……），非首充为 `diamondNum + plusNum`。
        // 参考实现按 `diamondNum * 2 + plusNum` 算是简化，会在 CS_1 少发、CS_6 超发。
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
    })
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
pub fn buy_furni_good(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    tables: &ShopTables,
    good_id: &str,
    buy_count: i64,
    cost_type: Option<&str>,
) -> Result<BuyOutcome, RuleError> {
    atomic_purchase(state, |state| {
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
        let Some(items) = settle_flat_good(
            state,
            package,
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
        Ok(BuyOutcome::accepted(items))
    })
}

/// 家具组购买：同一商品先聚合；组归属、窗口、限购与整单余额全部满足后结算。
pub fn buy_furni_group(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    tables: &ShopTables,
    group_id: Option<&str>,
    goods: &Value,
    cost_type: Option<&str>,
) -> Result<BuyOutcome, RuleError> {
    atomic_purchase(state, |state| {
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
    })
}

/// 皮肤商店购买：仅接受在售目录商品，使用配置价格，不为目录外皮肤编造售价。
pub fn buy_skin_good(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    tables: &ShopTables,
    good_id: &str,
) -> Result<BuyOutcome, RuleError> {
    atomic_purchase(state, |state| {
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
        let owned_path = ["skin", "characterSkins", skin_id.as_str()];
        if state.get_i64(&owned_path).unwrap_or(0) > 0 {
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
    })
}

/// 盲盒皮肤购买：当前内容包与静态表都没有盲盒池商品 → 一律业务拒绝（响应仍可解析）。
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

fn owns_skin(state: &mut PlayerState, id: &str) -> bool {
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

pub fn buy_gacha_skin_good(
    state: &mut PlayerState, package: Option<&Package>, tables: &ShopTables,
    now: i64, good_id: &str, seed: u64,
) -> Result<BuyOutcome, RuleError> {
    atomic_purchase(state, |state| {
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
        Ok(BuyOutcome { accepted:true, items, skin_id })
    })
}

/// 礼包商店（GP）：外部支付通道未接入，`free_cash` 为 false 时一律拒绝；
/// 月卡（monthlySub）仅供列表展示，不提供购买入口。
pub fn gp_good_is_free(tables: &ShopTables, good_id: &str) -> bool {
    find_gp_pack(tables.table(ShopListKind::Gp), good_id)
        .is_some_and(|(pack, sub)| sub != "monthlySub" && is_free_gp(&pack))
}

fn is_free_gp(pack: &Value) -> bool {
    pack.get("price").and_then(Value::as_i64) == Some(0)
        && field_i64(pack, "availCount").is_some_and(|count| count > 0)
}

pub fn buy_gp_good(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    tables: &ShopTables,
    good_id: &str,
    paid_or_developer: bool,
) -> Result<BuyOutcome, RuleError> {
    atomic_purchase(state, |state| {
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
            let Some(offer) = crate::backflow::pack_offer(state, package, now, good_id) else {
                return Ok(BuyOutcome::rejected());
            };
            let mut items = match offer {
                crate::backflow::PackOffer::Progress { .. } => Vec::new(),
                crate::backflow::PackOffer::Once { .. } => {
                    let rewards = gp_pack_rewards(Some(package), &pack);
                    if rewards.is_empty() { return Ok(BuyOutcome::rejected()); }
                    crate::grant::grant_activity_rewards(state, package, now, "backflow", &rewards, None)?
                }
            };
            let Some(reward) = crate::backflow::mark_pack_purchased(state, package, now, good_id)? else {
                return Ok(BuyOutcome::rejected());
            };
            crate::grant::merge_items(&mut items, reward.items);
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
    })
}

/// 用组合包票券（GIFTPACKAGE_TKT）兑换 GP 礼包：券价格档必须与礼包 `price` 相等；
/// 月卡（monthlySub）仅供列表展示，不提供购买入口。
pub fn buy_gp_good_with_ticket(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    tables: &ShopTables,
    good_id: &str,
    ticket_id: &str,
) -> Result<BuyOutcome, RuleError> {
    atomic_purchase(state, |state| {
        crate::shop::refresh_gp_shop(state, tables, now)?;
        let Some(package) = package else {
            return Err(RuleError::internal("内容包未加载，无法校验组合包票券"));
        };
        let gp = tables.table(ShopListKind::Gp);
        let Some((pack, sub)) = find_gp_pack(gp, good_id) else {
            return Ok(BuyOutcome::rejected());
        };
        // 月卡（monthlySub）只随列表下发展示，官方出售走充值通道，不提供购买入口。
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
    })
}

/// 潜能道具分解：把干员对应潜能道具按稀有度转换成凭证（参考实现 troop.decomposePotentialItem）。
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
            state.inventory_add(item_id, -count)?;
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

/// 每个公开写入口在副本上结算，业务拒绝和发奖错误均不提交部分状态。
fn atomic_purchase(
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
