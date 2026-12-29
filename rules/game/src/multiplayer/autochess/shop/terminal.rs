use super::*;

struct Offer<'a> {
    group: &'a str,
    good: &'a str,
    price: i64,
    limit: i64,
}

fn missing_themes(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    shop: &Value,
) -> RuleResult<Vec<(String, i64)>> {
    let mut targets = Vec::new();
    let Some(prizes) = shop["accumulativePrizeGoods"].as_object() else {
        return Ok(targets);
    };
    for prize in prizes.values() {
        if !matches!(
            enum_name(package, prize.get("itemType"), ITEM_TYPE_ENUM),
            Ok("AUTOCHESS_SKIN")
        ) || prize["count"] != 1
        {
            continue;
        }
        let skin = required_string(prize, "itemId")?;
        if !data.shared["skinDataDict"]
            .get(skin)
            .is_some_and(Value::is_object)
            || state.contains(&[ROOT, "skins", skin])
        {
            continue;
        }
        let threshold = nonnegative_integer(prize, "costTotal")?;
        targets.push((skin.to_owned(), threshold));
    }

    Ok(targets)
}

fn offers<'a>(package: &Package, shop: &'a Value) -> RuleResult<Vec<Offer<'a>>> {
    let groups = shop["shopGroup"]
        .as_object()
        .or_internal("卫戍商店分组目录缺失")?;
    let mut offers = Vec::new();
    for (group_id, group) in groups {
        for (good_id, good) in group["shopGood"].object_entries() {
            if !matches!(
                enum_name(package, good.get("goodType"), GOOD_TYPE),
                Ok("NORMAL")
            ) || !matches!(
                enum_name(package, good["item"].get("type"), ITEM_TYPE_ENUM),
                Ok("MATERIAL" | "CARD_EXP" | "GOLD")
            ) {
                continue;
            }
            let Some(limit) = good["availCount"].as_i64().filter(|&limit| limit > 0) else {
                continue;
            };
            let price = configured_price(good)?;
            if price > 0 {
                offers.push(Offer {
                    group: group_id,
                    good: good_id,
                    price,
                    limit,
                });
            }
        }
    }

    Ok(offers)
}

fn next_purchase<'a>(
    package: &Package,
    ledger: &Ledger,
    shop: &Value,
    now: i64,
    offers: &[Offer<'a>],
    gap: i64,
) -> RuleResult<Option<(&'a str, i64)>> {
    let wallet = ledger.balance();
    let mut choices = Vec::new();
    for offer in offers {
        let remaining = offer.limit.saturating_sub(ledger.bought_count(offer.good));
        if remaining <= 0 || offer.price > wallet {
            continue;
        }
        match check_group(package, ledger, shop, offer.group, now) {
            Ok(()) => choices.push((offer.good, offer.price, remaining)),
            Err(RuleError::BadRequest(_)) => {}
            Err(error) => return Err(error),
        }
    }
    let Some((good, price, remaining)) = choices
        .into_iter()
        .min_by_key(|&(id, price, _)| (price > gap, if price > gap { price } else { -price }, id))
    else {
        return Ok(None);
    };
    let count = (gap / price).max(1).min(remaining).min(wallet / price);

    Ok(Some((good, count)))
}

// 满档模板只补足任务结算后仍缺的货币，通过当季实际购买达成里程碑，不计入周收益。
pub(crate) fn settle_authored_terminal_themes(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    now: i64,
) -> RuleResult<usize> {
    let Some(active) = active_season_shop(data, now) else {
        return Ok(0);
    };
    let id = required_string(active, "shopId")?;
    let catalog = Catalog::resolve(data, None, id, now)?;
    let shop = catalog.goods();
    if shop != active || check_window(shop, now).is_err() {
        return Ok(0);
    }
    let start = Ledger::load(state, &catalog)?;
    let starting_spend = start.spent();
    let coin = start.balance();
    let targets = missing_themes(state, package, data, shop)?;
    let Some(target) = targets.iter().map(|(_, threshold)| *threshold).max() else {
        return Ok(0);
    };

    let offers = offers(package, shop)?;
    let mut draft = state.fork();
    let authored_merit = target
        .saturating_sub(starting_spend)
        .saturating_sub(coin)
        .max(0);
    if authored_merit > 0 {
        let funded = coin
            .checked_add(authored_merit)
            .filter(|balance| *balance <= MAX_COUNT)
            .or_internal("满配卫戍主题初始预算超限")?;
        draft.set_i64(&season_balance_path(id), funded)?;
        sync_permanent_balance(&mut draft, data, now)?;
    }
    let notices = crate::system_push::RequestNotices::capture(&mut draft);
    for _ in 0..=offers.len().saturating_mul(2) {
        let ledger = Ledger::load(&mut draft, &catalog)?;
        let gap = target.saturating_sub(ledger.spent());
        if gap <= 0 {
            execute(
                &mut draft,
                package,
                data,
                None,
                now,
                "recvAccumulativePrize",
                &json!({"shopId":id}),
            )?;
            let unlocked = targets
                .iter()
                .filter(|(skin, _)| {
                    draft
                        .get_i64(&[ROOT, "skins", skin, "unlockTs"])
                        .is_some_and(|time| time <= now)
                })
                .count();
            if unlocked > 0 {
                // 模板预载的收藏不能触发新获得提示。
                notices.take(&mut draft)?;
                *state = draft;
            }
            return Ok(unlocked);
        }
        let Some((good, count)) = next_purchase(package, &ledger, shop, now, &offers, gap)? else {
            return Ok(0);
        };
        execute(
            &mut draft,
            package,
            data,
            None,
            now,
            "buyGood",
            &json!({"shopId":id,"goodId":good,"count":count}),
        )?;
    }
    Ok(0)
}
