use super::rewards::apply_percentages;
use super::*;

const SHOP_DRAMA: &[&str] = &["rlv2", "run", "shopDrama"];

pub(crate) fn enter_shop(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    detail: &Record<'_>,
    shop: &mut Value,
    event: i64,
) -> RuleResult {
    let event_id = format!("e_{event}");
    let capsule = drama_id(current);
    if matches!(capsule, 4 | 11 | 17 | 24) {
        current["buff"]["capsule"]["active"] = json!(true);
        crate::ext::ext_set(state, SHOP_DRAMA, json!({"event": event_id, "bought": 0}))?;
    }
    reprice(state, pkg, detail, current, shop, capsule, &event_id, 0);
    Ok(())
}

fn reprice(
    state: &mut PlayerState, pkg: &Package, detail: &Record<'_>, current: &Value, shop: &mut Value,
    capsule: i64, event: &str, bought: i64,
) {
    let gold = crate::shop::shop_gold_id(detail, THEME);
    let discount = relic_modifiers(pkg, current, "shop_discount", &gold);
    let zone = current["player"]["cursor"]["zone"].i64_or_zero().to_string();
    let surcharge = fusion_number(detail, current, &zone, "商店的定价+", "%").unwrap_or(0);
    if discount.is_empty() && surcharge == 0 && !matches!(capsule, 11 | 24) {
        return;
    }
    let mut rng = SeededRng::new(random::keyed(state, current, "castle-prices", &format!("{event}|{bought}")));
    for good in shop["goods"].as_array_mut().into_iter().flatten() {
        let percent = match capsule {
            11 => 50,
            24 => 10 + rng_below(&mut rng, 141) as i64,
            _ => 100,
        };
        if good["priceId"].as_str() != Some(gold.as_str()) || good["count"].i64_or_zero() <= 0 {
            continue;
        }
        let Some(base) = good["origCost"].as_i64() else { continue };
        // 当店取得铁锤后从货位原价重算，避免重复叠加上次结账的剧目折扣。
        let shelf = (base as f64 * good["_retainDiscount"].as_f64().unwrap_or(1.0)).ceil();
        let cost = (apply_percentages(shelf, &discount) * (1.0 + surcharge as f64 / 100.0))
            .ceil().max(0.0) as i64;
        let price = cost.saturating_mul(percent).saturating_add(99) / 100;
        good["priceCount"] = json!(price);
        good["displayPriceChg"] = json!(price != base);
    }
}

pub(crate) fn shop_purchase(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    shop: &mut Value,
    event: &str,
    now: i64,
) -> RuleResult {
    let Some(mut status) = crate::ext::ext_get(state, SHOP_DRAMA)
        .filter(|status| status["event"].as_str() == Some(event))
    else {
        reprice(state, pkg, detail, current, shop, 0, event, 0);
        return Ok(());
    };
    let bought = status["bought"].i64_or_zero() + 1;
    status["bought"] = json!(bought);
    crate::ext::ext_set(state, SHOP_DRAMA, status)?;
    let capsule = drama_id(current);
    if capsule == 4 && bought == 1 || capsule == 17 && bought == 2 {
        let mut rng = SeededRng::new(random::keyed(state, current, "castle-shop-gift", event));
        if let Some(id) = random_relic(state, detail, current, &mut rng, capsule == 17) {
            RunRewards::new(pkg, THEME, detail, now).give(state, player, current, &id, 1)?;
        }
        leave_shop(state, current, event)?;
    }
    reprice(state, pkg, detail, current, shop, capsule, event, bought);
    Ok(())
}

pub(crate) fn leave_shop(
    state: &mut PlayerState,
    current: &mut Value,
    event: &str,
) -> RuleResult {
    if crate::ext::ext_get(state, SHOP_DRAMA)
        .is_some_and(|status| status["event"].as_str() == Some(event))
    {
        current["buff"]["capsule"] = Value::Null;
        crate::ext::ext_remove(state, SHOP_DRAMA)?;
    }
    Ok(())
}
