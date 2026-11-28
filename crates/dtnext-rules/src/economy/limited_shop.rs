//! 限定商店（/shop/getLMTGSGoodList、/shop/buyLMTGSGood）当期卡池商品生成。
//!
//! 官方限定商店只展示当期 LIMITED 卡池对应的商品，商品代币 = 当期池的寻访数据契约
//! （LMTGS_COIN_<池号>）。内容包只给出「池 → 契约」映射，商品清单（当期 UP 六星/新五星、
//! 历史限定六星回看位）由服务端按卡池详情生成——参考实现同样在运行时生成以避免每期手动补表。
//!
//! 口径（参考 app/game/modules/shop/logic/fes.ts buildLMTGSGoodList）：
//! - 当期池：LIMITED 池中开放窗口覆盖 now 的一期；窗口空档期回退最近已开放的一期
//!   （数据版本落后时商店仍有内容，官方语义无法在离线包里判定空档展示规则）。
//! - 每池生成：本池 UP 六星各 300 契约、本池 UP 五星各 75 契约、历史限定六星最多 4 个各 300
//!   契约（按池开放时间顺序去重收集，排除本池 UP 六星）。
//! - goodId = <poolId>_<序号>（稳定，客户端回传给 buyLMTGSGood）；availCount = -1 不限购。
//! - 静态 LMTGSGoodList.json 只保留当期池前缀的商品，与自动生成按 goodId 去重后合并
//!   （自动在前）——非当期池商品用旧池契约无法购买，不应下发。

use serde_json::{json, Value};

use crate::gacha::GachaTables;
use crate::shop::{ShopListKind, ShopTables};

/// 当期 UP 六星价格（寻访数据契约枚数）。
pub const SIX_STAR_PRICE: i64 = 300;
/// 当期 UP 五星价格。
pub const FIVE_STAR_PRICE: i64 = 75;
/// 历史限定六星回看位数量上限。
pub const HISTORICAL_LIMIT: usize = 4;
/// 寻访数据契约物品类型（与客户端 ItemType 枚举同名）。
pub const COIN_TYPE: &str = "LMTGS_COIN";
/// 商品物品类型（干员）。
pub const CHAR_TYPE: &str = "CHAR";
/// 卡池详情的 UP 干员容器字段。
const UP_CHAR_FIELD: &str = "upCharInfo";
const PER_CHAR_LIST_FIELD: &str = "perCharList";
const RARITY_RANK_FIELD: &str = "rarityRank";
const CHAR_ID_LIST_FIELD: &str = "charIdList";
/// 六星在卡池详情里的 rarityRank（0 基枚举，5 = 六星）。
const SIX_RANK: i64 = 5;
/// 五星 rarityRank。
const FIVE_RANK: i64 = 4;

/// 限定商店视图：当期池 + 契约 + 自动生成商品。
#[derive(Debug, Clone, Default)]
pub struct LimitedShopView {
    /// 当期池 id（无 LIMITED 池时为空）。
    pub pool_id: Option<String>,
    /// 商品使用的寻访数据契约 id。
    pub coin_id: String,
    /// 自动生成商品（goodId 以池 id 前缀）。
    pub goods: Vec<Value>,
}

/// 取卡池详情里某稀有度的 UP 干员列表（rarityRank 0 基：5=六星、4=五星）。
fn up_chars(tables: &GachaTables, pool_id: &str, rank: i64) -> Vec<String> {
    let Some(detail) = tables.detail(pool_id) else {
        return Vec::new();
    };
    let Some(list) = detail
        .get(UP_CHAR_FIELD)
        .and_then(|info| info.get(PER_CHAR_LIST_FIELD))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for entry in list {
        if entry
            .get(RARITY_RANK_FIELD)
            .and_then(Value::as_i64)
            .unwrap_or(-1)
            != rank
        {
            continue;
        }
        let Some(ids) = entry.get(CHAR_ID_LIST_FIELD).and_then(Value::as_array) else {
            continue;
        };
        for id in ids.iter().filter_map(Value::as_str) {
            if !out.iter().any(|item| item == id) {
                out.push(id.to_string());
            }
        }
    }
    out
}

/// 历史限定六星：全部 LIMITED 池按开放时间升序收集 UP 六星（去重）。
pub fn historical_six_stars(tables: &GachaTables) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for pool in tables.limited_pools() {
        for id in up_chars(tables, &pool.pool_id, SIX_RANK) {
            if !out.iter().any(|item| item == &id) {
                out.push(id);
            }
        }
    }
    out
}

fn push_good(
    goods: &mut Vec<Value>,
    pool: &crate::gacha::PoolInfo,
    coin_id: &str,
    char_id: &str,
    price: i64,
) {
    let seq = goods.len() as i64 + 1;
    goods.push(json!({
        "goodId": format!("{}_{}", pool.pool_id, seq),
        "goodType": "NORMAL",
        "startTime": pool.open_time,
        "endTime": pool.end_time,
        "availCount": -1,
        "item": { "id": char_id, "count": 1, "type": CHAR_TYPE },
        "price": { "id": coin_id, "count": price, "type": COIN_TYPE },
        "sortId": seq,
    }));
}

/// 生成当期限定商店视图（无 LIMITED 池时返回空商品与空池 id）。
pub fn view(tables: Option<&GachaTables>, now: i64) -> LimitedShopView {
    let Some(tables) = tables else {
        return LimitedShopView::default();
    };
    let Some(pool) = tables.current_limited_pool(now) else {
        return LimitedShopView::default();
    };
    let coin_id = if pool.lmtgsid.is_empty() {
        "LMTGS_COIN".to_string()
    } else {
        pool.lmtgsid.clone()
    };
    let mut goods: Vec<Value> = Vec::new();
    let up6 = up_chars(tables, &pool.pool_id, SIX_RANK);
    for char_id in &up6 {
        push_good(&mut goods, pool, &coin_id, char_id, SIX_STAR_PRICE);
    }
    for char_id in up_chars(tables, &pool.pool_id, FIVE_RANK) {
        push_good(&mut goods, pool, &coin_id, &char_id, FIVE_STAR_PRICE);
    }
    let mut added = 0usize;
    for char_id in historical_six_stars(tables) {
        if added >= HISTORICAL_LIMIT {
            break;
        }
        if up6.iter().any(|item| item == &char_id) {
            continue;
        }
        push_good(&mut goods, pool, &coin_id, &char_id, SIX_STAR_PRICE);
        added += 1;
    }
    // 寻访关闭后仍有兑换期；只认官方 LimitedShopSchedule，不借寻访 end_time 当商店期限。
    let Some(end) = tables
        .limited_shop_end(pool)
        .filter(|end| pool.open_time <= now && now <= *end)
    else {
        return LimitedShopView::default();
    };
    for good in &mut goods {
        good["endTime"] = json!(end);
    }
    LimitedShopView {
        pool_id: Some(pool.pool_id.clone()),
        coin_id,
        goods,
    }
}

/// 限定商店列表：自动生成（当期池）+ 静态表当期池商品（按 goodId 去重，自动在前）。
pub fn limit_list(static_list: &Value, tables: Option<&GachaTables>, now: i64) -> Value {
    let view = view(tables, now);
    let mut good_list: Vec<Value> = view.goods.clone();
    let mut seen: Vec<String> = good_list
        .iter()
        .filter_map(|good| good.get("goodId").and_then(Value::as_str))
        .map(str::to_string)
        .collect();
    if let Some(pool_id) = view.pool_id.as_deref() {
        if let Some(list) = static_list.get("goodList").and_then(Value::as_array) {
            for good in list {
                let Some(good_id) = good.get("goodId").and_then(Value::as_str) else {
                    continue;
                };
                if !good_id.starts_with(pool_id)
                    || seen.iter().any(|item| item == good_id)
                    || !crate::shop::good_window_open(good, now)
                {
                    continue;
                }
                seen.push(good_id.to_string());
                good_list.push(good.clone());
            }
        }
    }
    json!({ "goodList": good_list, "newFlag": [] })
}

/// 限定商店列表体（/shop/getLMTGSGoodList 与 buyLMTGSGood 共用同一份清单）。
pub fn list_body(shop: &ShopTables, tables: Option<&GachaTables>, now: i64) -> Value {
    limit_list(shop.table(ShopListKind::Lmtgs), tables, now)
}

/// 在当期清单里查商品（自动生成 + 静态合并）。
pub fn find_good(
    static_list: &Value,
    tables: Option<&GachaTables>,
    now: i64,
    good_id: &str,
) -> Option<Value> {
    let list = limit_list(static_list, tables, now);
    list.get("goodList")
        .and_then(Value::as_array)
        .and_then(|goods| {
            goods
                .iter()
                .find(|good| good.get("goodId").and_then(Value::as_str) == Some(good_id))
                .cloned()
        })
}
