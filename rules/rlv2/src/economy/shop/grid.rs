use super::trade::employ_goods;
use super::*;

pub(super) fn rogue_6_can_recycle(state: &mut PlayerState, pkg: &Package, node_type: i64) -> bool {
    node_type == ROGUE_6_SCRAP_SHOP
        || (is_rogue_6_merchant(node_type) && native_growth::run(state, pkg, "rogue_6", Growth::SellScrap) > 0)
}

pub(super) fn rogue_6_relic_available(detail: &Record<'_>, current: &Value, id: &str) -> bool {
    let base = relics::base_id(id);
    if base == relics::EXHAUSTED_POOL_RELIC {
        return relics::exhausted_pool_relic(detail, current).is_some();
    }
    !relics::instances(current)
        .any(|(_, item)| item["id"].as_str().map(relics::base_id) == Some(base))
}

fn rogue_6_loot_good(good: &Value) -> bool {
    good["_retainDiscount"].as_f64() == Some(0.0) && good["priceCount"].as_i64() == Some(0)
}

pub(super) fn rogue_6_gold_quote(pkg: &Package, detail: &Record<'_>, current: &Value, good: &Value) -> Option<(i64, i64)> {
    let id = good["itemId"].as_str()?;
    // A previously materialized quote may be consumed as such; SellPrice
    // describes the scrap's resale value, never the merchant's asking price.
    let base = good["origCost"].as_i64().filter(|cost| *cost >= 0)?;
    let price = if rogue_6_loot_good(good) {
        0 // 商店战清零的货架；开打至领奖结束仍由 pending 门禁保护。
    } else {
        relics::shop_price(pkg, detail, current, id, base)?
    };
    Some((base, price))
}

pub(crate) fn sync_rogue_6_merchant_shelf(
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    shop: &mut Value,
) {
    let gold = shop_gold_id(detail, "rogue_6");
    let Some(goods) = shop["goods"].as_array_mut() else { return };
    for good in goods {
        if good["count"].i64_or_zero() <= 0 || good["priceId"].as_str() != Some(&gold) {
            continue;
        }
        // 缺基础报价不能更新折扣，也不能擅自删除已有货物。
        if let Some((base, price)) = rogue_6_gold_quote(pkg, detail, current, good) {
            if !rogue_6_loot_good(good) {
                good["origCost"] = json!(base);
                good["priceCount"] = json!(price);
                good["displayPriceChg"] = json!(base != price);
            }
        }
    }
}

pub fn repair_rogue_6_shop_prices(pkg: &Package, current: &mut Value) {
    if current["game"]["theme"] != "rogue_6" {
        return;
    }
    let Some(CursorNode { zone_key: zone, index: node, node: map_node, .. }) = cursor_node(current) else {
        return;
    };
    if !map_node["type"].as_i64().is_some_and(is_rogue_6_merchant) {
        return;
    }
    let Some((position, mut shop)) = current["player"]["pending"].as_array()
        .and_then(|pending| {
            let position = find_shop_event(pending)?;
            Some((position, shop_content(&pending[position])?))
        })
    else {
        return;
    };
    let detail = some_or!(pkg.rogue_detail("rogue_6"), return);
    if map_node["type"] != ROGUE_6_SCRAP_SHOP && shop["hasBoss"] == false {
        return;
    }
    sync_rogue_6_merchant_shelf(pkg, &detail, current, &mut shop);
    project_rogue_6_shelf(current, &zone, &node, &shop);
    replace_shop_content(&mut current["player"]["pending"][position], shop);
}

/// 客户端用 recycleGoods[].index 反查 scrap.inventory；回收报价是实例当前估价，
/// 不能从物品 ID 合并，也不能用内容包的初始估价覆盖已经变化的 value。
pub(crate) fn sync_rogue_6_scrap_recycle(pkg: &Package, shop: &mut Value, current: &Value, detail: &Record<'_>) {
    if !shop.get("recycleGoods").is_some_and(Value::is_array) {
        return;
    }
    let gold_id = shop_gold_id(detail, "rogue_6");
    let mut recycle = Vec::new();
    if let Some(inventory) = current["module"]["scrap"]["inventory"].as_object()
    {
        for (inst_id, scrap) in inventory {
            let item_id = some_or!(scrap.field_str("id"), continue);
            let value = some_or!(scrap.field_i64("value"), continue);
            let price = crate::rogue_6_mechanics::scrap_sale_value(pkg, current, value);
            recycle.push(json!({
                "index": inst_id,
                "itemId": item_id,
                "count": 1,
                "priceId": gold_id,
                "priceCount": price,
                "origCost": price,
                "displayPriceChg": false,
                "ban": 0,
            }));
        }
    }
    shop["recycleCount"] = json!(recycle.len());
    shop["recycleGoods"] = Value::Array(recycle);
}

pub(super) fn recycle_rogue_6_scrap(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    player: &mut Value,
    shop: &mut Value,
    inst_id: &str,
    now: i64,
    event_index: &str,
    pushes: &mut Vec<Value>,
) -> RuleResult<bool> {
    let listed = shop.field_array("recycleGoods")
        .is_some_and(|goods| {
            goods.iter().any(|good| {
                good.field_str("index") == Some(inst_id)
                    && good.field_i64("count") == Some(1)
            })
        });
    let owned = current
        .pointer("/module/scrap/inventory")
        .is_some_and(|inventory| inventory.get(inst_id).is_some());
    if !listed || !owned {
        return Ok(false);
    }
    let free_refresh = scrap::sale_refreshes_shop(current, inst_id);
    pushes.extend(scrap::sell(state, pkg, current, player, inst_id, now)?);
    if free_refresh {
        let detail = pkg.rogue_detail("rogue_6").or_internal("黑流树海主题缺失")?;
        let seq = event_index
            .strip_prefix("e_").and_then(|s| s.parse().ok()).or_internal("商店事件缺少 index")?;
        refresh_rogue_6_shelf(state, pkg, current, &detail, shop, now, seq)?;
    }
    Ok(true)
}

pub(crate) fn project_rogue_6_shelf(current: &mut Value, zone: &str, node: &str, shop: &Value) {
    let goods = shop.field_array("goods")
        .into_iter()
        .flatten()
        .filter(|good| {
            good.field_i64("count")
                .is_some_and(|count| count > 0)
        })
        .filter_map(|good| good.field_str("itemId"));
    let Some(zone_id) = current["map"]["zones"][zone]["id"].as_str() else { return };
    let path = format!("/module/gridZone/zones/{zone_id}/nodes/{node}/content");
    if let Some(content) = current.pointer_mut(&path) {
        content["shop"]["goods"] = json!(goods.collect::<Vec<_>>());
    }
}

pub(super) fn rogue_6_refresh_remaining(
    state: &mut PlayerState,
    pkg: &Package,
    shop: &Value,
    node_type: i64,
) -> Option<i64> {
    let limit = crate::mercenary::hiring_terms(pkg).ok()?.refresh_limit;
    let remaining = shop["refreshCnt"].as_i64().filter(|count| (1..=limit).contains(count))?;
    if matches!(node_type, EV_SHOP | EV_BATTLE_SHOP) && shop["hasBoss"] == false {
        return None;
    }
    if node_type == crate::mercenary::NODE
        || (is_rogue_6_merchant(node_type) && native_growth::run(state, pkg, "rogue_6", Growth::MerchantRefresh) > 0)
    {
        Some(remaining)
    } else {
        None
    }
}

pub(super) fn rogue_6_refresh_cost(pkg: &Package, current: &Value, node_type: i64, remaining: i64) -> RuleResult<i64> {
    let terms = crate::mercenary::hiring_terms(pkg)?;
    let base = terms.refresh_step * (terms.refresh_limit - remaining + 1);
    Ok(crate::mercenary::refresh_cost(pkg, current, node_type, base))
}

/// 刷新只更新本节点的货架，不能重开银行、回收或战斗。
pub(crate) fn refresh_rogue_6_shelf(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    detail: &Record<'_>,
    shop: &mut Value,
    now: i64,
    seq: i64,
) -> RuleResult<bool> {
    let Some(CursorNode { node: map_node, .. }) = cursor_node(current) else {
        return Ok(false);
    };
    let node_type = map_node["type"].i64_or_zero();
    let remaining = some_or!(rogue_6_refresh_remaining(state, pkg, shop, node_type), return Ok(false));
    let generation = crate::mercenary::hiring_terms(pkg)?.refresh_limit - remaining + 1;
    let next_remaining = remaining - 1;
    let next_price = if next_remaining > 0 {
        rogue_6_refresh_cost(pkg, current, node_type, next_remaining)?
    } else {
        0
    };
    shop["goods"] = if node_type == crate::mercenary::NODE {
        json!(employ_goods(state, pkg, detail, current, seq, generation)?)
    } else {
        let pool = active_pool_config(state, "rogue_6")?;
        let mut rebuilt = rebuild_shop_for_event(
            state, pkg, now, "rogue_6", detail, current, seq, ShopRound::Direct(generation), pool.as_ref(),
        )?.or_internal("黑流树海商店缺少当前节点")?;
        rebuilt["goods"].take()
    };
    shop["showRefresh"] = json!(next_remaining > 0);
    shop["refreshCnt"] = json!(next_remaining);
    shop["refreshCost"] = json!(next_price);
    Ok(true)
}
