//! /shop/getLMTGSGoodList 与 /shop/buyLMTGSGood 共享限定兑换目录。
//! 卡池、兑换代币与兑换截止用于范围校验；寻访 UP 和历史干员不代表可兑换商品。
//! 只有该期已配置的正式目录行可展示或查找，未配置时返回空目录。

use std::collections::HashSet;

use serde_json::{json, Value};

use crate::gacha::GachaTables;
use crate::shop::{ShopListKind, ShopTables};

#[derive(Debug, Clone, Default)]
pub struct LimitedShopView {
    pub pool_id: Option<String>,
    pub coin_id: String,
    pub goods: Vec<Value>,
}

/// 当前兑换窗的卡池与币种。仅有排期不能生成商品；带正式目录的查询使用 list_body。
pub fn view(tables: Option<&GachaTables>, now: i64) -> LimitedShopView {
    let Some(tables) = tables else {
        return LimitedShopView::default();
    };
    let Some(pool) = tables.current_limited_pool(now) else {
        return LimitedShopView::default();
    };
    // 兑换可以延续至寻访关闭后，结束时间必须与包内本池、币种精确匹配。
    if pool.lmtgsid.is_empty()
        || !tables
            .limited_shop_end(pool)
            .is_some_and(|end| pool.open_time <= now && now <= end)
    {
        return LimitedShopView::default();
    }
    LimitedShopView {
        pool_id: Some(pool.pool_id.clone()),
        coin_id: pool.lmtgsid.clone(),
        goods: Vec::new(),
    }
}

fn exact_int(value: Option<&Value>) -> Option<i64> {
    let value = value?;
    value.as_i64().or_else(|| {
        let n = value.as_f64()?;
        (n.is_finite()
            && n.fract() == 0.0
            && n >= i64::MIN as f64
            && n < -(i64::MIN as f64))
            .then_some(n as i64)
    })
}

/// 时间字段沿用 good_window_open 的别名；缺失或相互冲突的数据不能当成永久有效。
fn explicit_time(row: &Value, aliases: &[&str]) -> Option<i64> {
    let mut values = aliases.iter().filter_map(|key| row.get(*key));
    let time = exact_int(values.next())?;
    if time <= 0 || values.any(|value| exact_int(Some(value)) != Some(time)) {
        return None;
    }
    Some(time)
}

fn positive_count(value: Option<&Value>) -> bool {
    exact_int(value).is_some_and(|value| (1..=i64::from(i32::MAX)).contains(&value))
}

fn row_matches(row: &Value, good_id: &str, pool_id: &str, coin_id: &str, now: i64) -> bool {
    if !good_id
        .strip_prefix(pool_id)
        .and_then(|part| part.strip_prefix('_'))
        .is_some_and(|suffix| !suffix.is_empty())
    {
        return false;
    }
    let (Some(price), Some(item)) = (row.get("price"), row.get("item")) else {
        return false;
    };
    let (Some(start), Some(end)) = (
        explicit_time(row, &["goodStartTime", "startTime", "startDateTime", "saleBegin"]),
        explicit_time(row, &["goodEndTime", "endTime", "endDateTime", "saleEnd", "end"]),
    ) else {
        return false;
    };
    start <= now
        && now <= end
        && price.get("id").and_then(Value::as_str) == Some(coin_id)
        && price.get("type").and_then(Value::as_str) == Some("LMTGS_COIN")
        && positive_count(price.get("count"))
        && item
            .get("id")
            .and_then(Value::as_str)
            .is_some_and(|id| !id.trim().is_empty())
        && item.get("type").and_then(Value::as_str) == Some("CHAR")
        && positive_count(item.get("count"))
        && exact_int(row.get("availCount"))
            .is_some_and(|limit| (-1..=i64::from(i32::MAX)).contains(&limit))
}

fn explicit_rows(static_list: &Value, pool_id: &str, coin_id: &str, now: i64) -> Vec<Value> {
    let Some(rows) = static_list.get("goodList").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    rows.iter()
        .filter(|row| {
            let Some(id) = row.get("goodId").and_then(Value::as_str) else {
                return false;
            };
            row_matches(row, id, pool_id, coin_id, now) && seen.insert(id.to_owned())
        })
        .cloned()
        .collect()
}
/// 正式目录保持原始行、顺序与限购；过期、跨池或错误币种的行不进入同一份清单。
pub fn limit_list(static_list: &Value, tables: Option<&GachaTables>, now: i64) -> Value {
    let mut selected = view(tables, now);
    if let Some(pool_id) = selected.pool_id.as_deref() {
        selected.goods = explicit_rows(static_list, pool_id, &selected.coin_id, now);
    }
    json!({ "goodList": selected.goods, "newFlag": [] })
}

pub fn list_body(shop: &ShopTables, tables: Option<&GachaTables>, now: i64) -> Value {
    limit_list(shop.table(ShopListKind::Lmtgs), tables, now)
}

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
