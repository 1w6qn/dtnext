// 寻访 UP 和历史干员不能证明兑换资格，只有当期正式目录才能授权兑换。

use crate::gacha::GachaTables;
use crate::shop::{ShopListKind, ShopTables};
use dtnext_rules_core::character::GAME_DATA_TABLE;
use dtnext_rules_core::item::{consumable, item_type_name};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::tables::SHOP_CLIENT_TABLE;
use std::collections::{BTreeMap, HashSet};

const MODEL: &str = "EPGS_COIN";

struct ContractTerms {
    rate: i64,
    end_by_coin: BTreeMap<String, i64>,
}

fn contract_terms(package: &Package) -> Option<ContractTerms> {
    let rate = package
        .root(GAME_DATA_TABLE)?
        .i64("LmtgstoEpgsratio")
        .filter(|&n| (1..=i64::from(i32::MAX)).contains(&n))?;
    if item_type_name(package, MODEL).as_deref() != Some("EPGS_COIN") {
        return None;
    }
    let shop = package.root(SHOP_CLIENT_TABLE)?;
    let mut windows = BTreeMap::new();
    for row in shop.records("LimitedShopSchedule") {
        let (Some(pool), Some(coin), Some(start), Some(end)) = (
            row.nonempty_str("GachaPoolId"),
            row.nonempty_str("LMTGSId"),
            row.i64("StartTime"),
            row.i64("EndTime"),
        ) else {
            continue;
        };
        if start <= 0
            || end < start
            || item_type_name(package, coin).as_deref() != Some("LMTGS_COIN")
        {
            continue;
        }
        let window = Some((pool, start, end));
        windows
            .entry(coin)
            .and_modify(|old| {
                if *old != window {
                    *old = None;
                }
            })
            .or_insert(window);
    }
    let end_by_coin = windows
        .into_iter()
        .filter_map(|(coin, window)| Some((coin.to_owned(), window?.2)))
        .collect();
    Some(ContractTerms { rate, end_by_coin })
}

/// The published shop expiry (not the draw expiry) and a saved instance must agree.
pub fn settle_expired_contracts(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> RuleResult<i64> {
    let terms = package.cached_projection(|| contract_terms(package));
    let Some(terms) = terms.as_ref() else {
        return Ok(0);
    };
    let mut debits = Vec::new();
    let mut total = 0_i64;
    for (coin, &end) in &terms.end_by_coin {
        if consumable::active(end, now) {
            continue;
        }
        for key in state.object_keys(&["consumable", coin]).unwrap_or_default() {
            if !key.parse::<i32>().is_ok_and(|id| id > 0)
                || state.get_i64(&["consumable", coin, &key, "ts"]) != Some(end)
            {
                continue;
            }
            let Some(count) = state
                .get_i64(&["consumable", coin, &key, "count"])
                .filter(|&n| (1..=i64::from(i32::MAX)).contains(&n))
            else {
                continue;
            };
            total = total
                .checked_add(count)
                .or_internal("寻访数据契约数量溢出")?;
            debits.push((coin, key));
        }
    }
    if total == 0 {
        return Ok(0);
    }
    let gain = total
        .checked_mul(terms.rate)
        .or_internal("寻访参数模型数量溢出")?;
    let balance = state
        .inventory_count(MODEL)
        .checked_add(gain)
        .filter(|&count| (0..=i64::from(i32::MAX)).contains(&count))
        .or_internal("寻访参数模型余额超出范围")?;
    state.try_update(|candidate| {
        for (coin, key) in debits {
            candidate.set_i64(&["consumable", coin, &key, "count"], 0)?;
        }
        candidate.inventory_set(MODEL, balance)?;
        Ok(gain)
    })
}

fn exact_int(value: Option<&Value>) -> Option<i64> {
    let value = value?;
    value.as_i64().or_else(|| {
        let n = value.as_f64()?;
        (n.is_finite() && n.fract() == 0.0 && n >= i64::MIN as f64 && n < -(i64::MIN as f64))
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
        explicit_time(row, crate::shop::GOOD_START),
        explicit_time(row, crate::shop::GOOD_END),
    ) else {
        return false;
    };
    start <= now
        && now <= end
        && price.field_str("id") == Some(coin_id)
        && price.field_str("type") == Some("LMTGS_COIN")
        && positive_count(price.get("count"))
        && item.field_str("id").is_some_and(|id| !id.trim().is_empty())
        && item.field_str("type") == Some("CHAR")
        && positive_count(item.get("count"))
        && exact_int(row.get("availCount"))
            .is_some_and(|limit| (-1..=i64::from(i32::MAX)).contains(&limit))
}

fn explicit_rows(static_list: &Value, pool_id: &str, coin_id: &str, now: i64) -> Vec<Value> {
    let rows = some_or!(static_list.field_array("goodList"), return Vec::new());
    let mut seen = HashSet::new();
    rows.iter()
        .filter(|row| {
            let id = some_or!(row.field_str("goodId"), return false);
            row_matches(row, id, pool_id, coin_id, now) && seen.insert(id.to_owned())
        })
        .cloned()
        .collect()
}

pub fn list_body(shop: &ShopTables, tables: Option<&GachaTables>, now: i64) -> Value {
    let goods = tables.and_then(|tables| {
        let pool = tables.current_limited_pool(now)?;
        let end = tables.limited_shop_end(pool)?;
        if pool.lmtgsid.is_empty() || now < pool.open_time || !consumable::active(end, now) {
            return None;
        }
        let captured = explicit_rows(
            shop.table(ShopListKind::Lmtgs), &pool.pool_id, &pool.lmtgsid, now,
        );
        if !shop.original || !captured.is_empty() {
            return Some(captured);
        }
        let terms = tables.limited_contract_members(pool)?;
        let goods = terms.into_iter().enumerate().map(|(i, (id, rarity))| {
            let cheaper = shop.exchange_facts["contractReductions"]
                .get(&id)
                .and_then(Value::as_str)
                .and_then(|threshold| tables.pool(threshold))
                .is_some_and(|p| pool.open_time >= p.open_time);
            let price = if rarity == 4 { 75 } else if cheaper { 200 } else { 300 };
            let slot = i + 1;
            json!({
                "goodId": format!("{}_{slot}", pool.pool_id),
                "goodType": "NORMAL", "startTime": pool.open_time, "endTime": end,
                "availCount": -1, "sortId": slot,
                "item": {"id": id, "count": 1, "type": "CHAR"},
                "price": {"id": pool.lmtgsid, "count": price, "type": "LMTGS_COIN"},
            })
        }).collect();
        Some(goods)
    }).unwrap_or_default();
    json!({ "goodList": goods, "newFlag": [] })
}
