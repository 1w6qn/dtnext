use super::*;

pub(crate) fn relic_key(id: &str) -> Option<(&str, usize)> {
    let (group, n) = id.strip_prefix("rogue_5_relic_")?.rsplit_once('_')?;
    Some((group, n.parse().ok()?))
}

// 指定事件和固定陈列另行投放，不占商店或关卡的随机名额。
pub(crate) fn fixed_relic(id: &str) -> bool {
    matches!(id, WHISTLE | TOWER | rogue_5_copper::relic_exchange::UPGRADED_LOCK)
        || matches!(relic_key(id),
            Some(("legacy", 87) | ("fight", 18) | ("farmer", 3 | 4) | ("explore", 5 | 10..=12)
                | ("richg", 1) | ("cardg", 1 | 2) | ("res", 2) | ("custog", 1..=12)))
}

pub(crate) fn reserved_for_shop(id: &str) -> bool {
    matches!(relic_key(id), Some(("legacy", 1..=9 | 12 | 151) | ("return", 23..=29)))
}

pub(crate) fn relic_pool(
    state: &mut PlayerState, detail: &Record<'_>, current: &Value, rare: bool,
) -> Vec<String> {
    let mut pool = crate::archive::relics::pool(state, detail, current, THEME);
    if rare {
        pool.retain(|id| detail.dict_record("Items", id).and_then(|row| row.i64("Rarity")).is_some_and(|rarity| rarity >= 3));
    }
    pool
}

pub(crate) fn pick_relics(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    rare: bool,
    random: u64,
    count: usize,
) -> RuleResult<Vec<String>> {
    let config = active_pool_config(state, THEME)?;
    let pool = relic_pool(state, detail, current, rare);
    Ok(pick_pool_n(random, &pool, count, config.as_ref(), PoolKind::ItemRelic))
}

fn refresh_fees(pkg: &Package) -> RuleResult<&[Value]> {
    crate::catalog::loaded(pkg)?.table("rogue_5.shopRefresh")["fees"].as_array().map(Vec::as_slice).or_internal("缺少界园刷新价目")
}

pub(crate) const WHISTLE: &str = "rogue_5_relic_explore_13";

pub(crate) const TOWER: &str = "rogue_5_relic_legacy_164";

pub(crate) const SHUTTLE: &str = "rogue_5_relic_explore_8";

pub(crate) fn offer_whistle(state: &mut PlayerState, current: &Value) -> bool {
    let path = ["rlv2", "run", "jiyuanWhistleOffered"];
    if crate::ext::ext_get(state, &path).is_some() || has_relic(current, WHISTLE) {
        return false;
    }
    run_counter_add(state, &["jiyuanWhistleOffered"], 1);
    true
}

fn sold_out(shop: &Value) -> bool {
    shop["goods"].as_array().is_some_and(|goods| {
        !goods.is_empty() && goods.iter().all(|good| good["count"] == 0)
    })
}

pub(crate) fn on_purchase(current: &Value, shop: &mut Value) {
    // 仅由最后一笔成功购买触发。额外次数随本店快照保存，刷新后恢复普通报价。
    if has_relic(current, SHUTTLE) && sold_out(shop) {
        shop["refreshCnt"] = json!(shop["refreshCnt"].i64_or_zero() + 1);
        shop["refreshCost"] = json!(0);
        shop["showRefresh"] = json!(true);
    }
}

pub(crate) fn refresh_quote(
    state: &mut PlayerState, pkg: &Package, current: &Value, shop: &Value, sky: bool,
) -> Option<i64> {
    let count = shop["refreshCnt"].as_i64()?;
    let free = shop["showRefresh"] == true && shop["refreshCost"] == 0 && sold_out(shop);
    if count <= 0 || count > shop_refresh_limit(state, pkg, sky).ok()? + i64::from(free) {
        return None;
    }
    if free { Some(0) } else { shop_refresh_cost(pkg, current, count, sky) }
}

pub(crate) fn next_shop_generation(state: &mut PlayerState) -> i64 {
    // 免费补货不改变普通次数，货架代数独立递增。
    crate::ext::ext_get_i64(state, &["rlv2", "run", "shopRefresh"]).unwrap_or(0).saturating_add(1)
}

pub(crate) fn shop_refresh_limit(state: &mut PlayerState, pkg: &Package, sky: bool) -> RuleResult<i64> {
    let effect = if sky { Growth::SkyRefresh } else { Growth::MerchantRefresh };
    Ok(if native_growth::run(state, pkg, THEME, effect) > 0 { refresh_fees(pkg)?.len() as i64 } else { 0 })
}

fn shop_refresh_cost(pkg: &Package, current: &Value, remaining: i64, sky: bool) -> Option<i64> {
    let fees = refresh_fees(pkg).ok()?;
    let remaining = usize::try_from(remaining).ok().filter(|r| *r > 0)?;
    let base = fees.get(fees.len().checked_sub(remaining)?)?.as_i64().filter(|cost| *cost > 0)?;
    if !crate::difficulty_effects::current(pkg,current).enabled("shop.ticketSurcharge") {
        return Some(base);
    }
    let extra = if sky {
        crate::buffs::View::new(THEME).with_package(pkg).with_current(current)
            .amount("shop", "rogue_5.skyRefreshSurcharge").map(|n| n as i64)
    } else {
        crate::catalog::loaded(pkg).ok()?.table("rogue_5.shopRefresh")["merchantSurcharge"].as_i64()
    };
    base.checked_add(extra.filter(|cost| *cost > 0)?)
}

pub(crate) fn project_refresh_cost(pkg: &Package, current: &Value, shop: &mut Value, remaining: i64, sky: bool) {
    let price = shop_refresh_cost(pkg, current, remaining, sky);
    if price.is_none() {
        shop["showRefresh"] = json!(false);
        shop["refreshCnt"] = json!(0);
    }
    shop["refreshCost"] = json!(price.unwrap_or_default());
}

pub(crate) fn is_sky_shop(current: &Value, zone: &str, node: &str) -> bool {
    zone.parse().ok()
        .and_then(|zone| crate::portal::sky_node_kind(current, zone, node)) == Some("SHOP")
}

pub(crate) fn trade_hope(pkg: &Package, current: &Value, player: &mut Value, trigger: &str) {
    let id = "rogue_5_population";
    let amount: i64 = rogue_5_copper::active_buffs(pkg, current).into_iter()
        .filter(|buff| buff.key == trigger && buff.text("id").as_deref() == Some(id))
        .filter_map(|buff| buff.num("count"))
        .map(|amount| amount as i64)
        .sum();
    if amount > 0 {
        let gain = rogue_5_copper::gain_count(pkg, current, id, amount);
        let hope = &mut player["property"]["population"]["max"];
        *hope = json!(hope.as_i64().unwrap_or(0).saturating_add(gain));
    }
}

// 690cf020 只给出 SHOP_REFRESH_UPGRADE，缺少升档权重。每个随机藏品位补抽一次取高档。
pub(crate) fn upgrade_shop_relics(
    pkg: &Package, detail: &Record<'_>, current: &Value, specs: &mut [(String, i64)],
    pool: &[String], config: Option<&RunPoolConfig>, rng: &mut SeededRng,
) {
    if !rogue_5_copper::active_buffs(pkg, current).iter().any(|buff| {
        buff.key == "unlock_system" && buff.text("type").as_deref() == Some("SHOP_REFRESH_UPGRADE")
    }) {
        return;
    }
    let rarity = |id: &str| detail.dict_record("Items", id).and_then(|item| item.i64("Rarity"));
    let mut remaining: Vec<_> = pool.iter()
        .filter(|id| !specs.iter().any(|(item, _)| item == *id))
        .cloned().collect();
    for (id, _) in specs.iter_mut().filter(|(id, _)| pool.contains(id)) {
        let Some(index) = pool_index(rng, &remaining, config, PoolKind::ItemRelic) else { break };
        if rarity(&remaining[index]) > rarity(id) {
            std::mem::swap(id, &mut remaining[index]);
        }
    }
}

// 通宝降价概率未公开，暂在匹配币种和稀有度的货位间随机选一件。
// 午商梭和商贾分队按币种覆盖整架，重合取最低价。仅新生成的货架调用。
pub(crate) fn discount_shop(
    pkg: &Package, detail: &Record<'_>, current: &Value, goods: &mut [Value], rng: &mut SeededRng,
) {
    let discounts = |buff: &RelicBuff| buff.key == "shop_discount_rarity";
    let fixed: Vec<_> = current["inventory"]["relic"].object_values()
        .filter(|row| row["used"] != true)
        .filter_map(|row| row["id"].as_str())
        .flat_map(|id| relic_buffs(pkg, THEME, id).into_iter().flatten())
        .filter(discounts).collect();
    let random: Vec<_> = rogue_5_copper::active_buffs(pkg, current).into_iter()
        .filter(discounts).collect();
    if fixed.is_empty() && random.is_empty() {
        return;
    }
    let mut offers = Vec::new();
    for (index, good) in goods.iter_mut().enumerate() {
        let Some(base) = good["origCost"].as_i64().filter(|cost| *cost > 0) else { continue };
        let Some(target) = shop::DiscountTarget::good(detail, good) else { continue };
        let quote = |buff: &RelicBuff| {
            if !target.matches(buff) {
                return None;
            }
            let rate = 1.0 + buff.num("up")?;
            (rate > 0.0 && rate < 1.0).then(|| (base as f64 * rate).ceil() as i64)
        };
        let price = good["priceCount"].as_i64().unwrap_or(base);
        let fixed_price = fixed.iter().filter_map(quote).min().unwrap_or(price).min(price);
        if let Some(offer) = random.iter().filter_map(quote).min().filter(|n| *n < fixed_price) {
            offers.push((index, offer));
        }
        if fixed_price < price {
            good["priceCount"] = json!(fixed_price);
            good["displayPriceChg"] = json!(true);
        }
    }
    if !offers.is_empty() {
        let (index, price) = offers[rng_below(rng, offers.len())];
        goods[index]["priceCount"] = json!(price);
        goods[index]["displayPriceChg"] = json!(true);
    }
}

pub(crate) fn sky_shop(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    detail: &Record<'_>,
    zone: &str,
    node: &str,
    now: i64,
) -> RuleResult<Value> {
    if let Some(shop) = crate::ext::ext_get(state, &["rlv2", "run", "jiyuanShops", zone, node]) {
        return Ok(shop);
    }
    let visited = ["rlv2", "run", "jiyuanShopVisited"];
    let first = crate::ext::ext_get_i64(state, &visited).is_none();
    crate::ext::ext_set_i64(state, &visited, 1)?;
    let refreshes = shop_refresh_limit(state, pkg, true)?;
    let shop = sky_shop_stock(
        state, pkg, current, detail, zone, node, now, first, refreshes,
    )?;
    save_sky_shop(state, zone, node, &shop)?;
    Ok(shop)
}

// PRTS《珍玩集册》按稀有度列出易与基础生命价，单独标价的藏品优先。
fn sky_relic_price(detail: &Record<'_>, id: &str) -> RuleResult<i64> {
    let item = detail.dict_record("Items", id).or_internal("易与收藏品缺少物品定义")?;
    match id {
        TOWER | "rogue_5_relic_legacy_12" => Ok(1),
        "rogue_5_relic_legacy_158" | "rogue_5_relic_legacy_159" => Ok(2),
        "rogue_5_relic_return_27" | "rogue_5_relic_return_28" | "rogue_5_relic_return_29" => Ok(0),
        _ => match item.require_i64("Rarity")? {
            2 => Ok(3),
            3 => Ok(4),
            4 => Ok(5),
            _ => Err(RuleError::internal("易与收藏品稀有度无对应生命价")),
        },
    }
}

pub(crate) fn sky_shop_stock(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    detail: &Record<'_>,
    zone: &str,
    node: &str,
    now: i64,
    first: bool,
    refreshes: i64,
) -> RuleResult<Value> {
    let event_index = next_event_index(state)?;
    let round = if crate::ext::ext_get(state, &["rlv2", "run", "jiyuanShops", zone, node]).is_some() {
        next_shop_generation(state)
    } else {
        0
    };
    let pool_config = active_pool_config(state, THEME)?;
    let mut shop = build_shop_content(
        state,
        detail,
        pkg,
        current,
        THEME,
        zone.parse().unwrap_or_default(),
        &Value::Null,
        &[],
        now,
        event_index,
        crate::shop::ShopRound::Direct(round),
        pool_config.as_ref(),
    )?;
    let hp = detail.table("GameConst")
        .and_then(|row| row.str("HpItemId"))
        .filter(|id| !id.is_empty()).or_internal("界园内容包缺少生命支付物品")?;
    let mut goods = Vec::new();
    let good = |index: &str, item: &str, price: i64| {
        json!({
            "index": index, "itemId": item, "count": 1, "priceId": hp,
            "priceCount": price, "origCost": price, "displayPriceChg": false
        })
    };
    let locked = crate::archive::relics::unavailable(state, detail, current, THEME);
    if first {
        if !locked.contains(BOX) {
            goods.push(good("g_final", BOX, sky_relic_price(detail, BOX)?));
        }
        if !locked.contains(TOWER) {
            goods.push(good("g_tower", TOWER, sky_relic_price(detail, TOWER)?));
        }
    }
    if let Some(item) = shop["goods"].array_items()
        .filter_map(|row| row["itemId"].as_str())
        .find(|id| id.starts_with("rogue_5_relic_") && !locked.contains(id))
    {
        // 易与抽到国王、魔王、之手时，同系列尚可出售的藏品一起陈列。
        let series = match relic_key(item) {
            Some(("return", 23..=26)) => Some(23..=26),
            Some(("return", 27..=29)) => Some(27..=29),
            Some(("return", 30..=35)) => Some(30..=35),
            _ => None,
        };
        if let Some(series) = series {
            for n in series {
                let id = format!("rogue_5_relic_return_{n}");
                if !locked.contains(id.as_str()) {
                    goods.push(good(&format!("g_relic_{n}"), &id, sky_relic_price(detail, &id)?));
                }
            }
        } else {
            goods.push(good("g_relic", item, sky_relic_price(detail, item)?));
        }
    }
    let stock_seed = format!("sky-shop|{zone}|{node}|{}", round + 1);
    let mut rng = SeededRng::new(random::keyed(state, current, THEME, &stock_seed));
    let tickets = recruit::profession_tickets(detail, THEME);
    if let Some(index) = pool_index(&mut rng, &tickets, pool_config.as_ref(), item_pool_kind("ticket")) {
        let ticket = crate::battle_reward::recruit_ticket_variant(
            pkg, current, THEME, &tickets[index], "shop",
        );
        goods.push(good("g_ticket", &ticket, 2));
    }
    let coin_seed = random::keyed(state, current, "shop-copper", &stock_seed);
    if let Some((coin, price)) = crate::rogue_5_copper::stock_coin(pkg, current, coin_seed, true) {
        goods.push(good("g_copper", &coin, price));
    }
    // PRTS《岁的界园志异》只注明易与概率出售票券，690cf020 未提供概率。
    if rng_chance(&mut rng, 0.5) {
        goods.push(good("g_coupon", "rogue_5_divinationkit", 2));
    }
    discount_shop(pkg, detail, current, &mut goods, &mut rng);
    shop["goods"] = json!(goods);
    shop["canBattle"] = json!(false);
    shop["hasBoss"] = json!(false);
    shop["showRefresh"] = json!(refreshes > 0);
    shop["refreshCnt"] = json!(refreshes);
    project_refresh_cost(pkg, current, &mut shop, refreshes, true);
    shop["bank"] =
        json!({"open": false, "canPut": false, "canWithdraw": false, "withdraw": 0, "cost": 0});
    Ok(shop)
}

pub(crate) fn save_sky_shop(
    state: &mut PlayerState,
    zone: &str,
    node: &str,
    shop: &Value,
) -> RuleResult {
    crate::ext::ext_set(
        state,
        &["rlv2", "run", "jiyuanShops", zone, node],
        shop.clone(),
    )
    .map(drop)
}

pub(crate) fn project_sky_shelf(current: &mut Value, zone: &str, node: &str, shop: &Value) {
    let ids: Vec<_> = shop["goods"].array_items()
        .filter(|good| good["count"].i64_or_zero() > 0)
        .filter_map(|good| good["itemId"].as_str())
        .collect();
    let data = &mut current["module"]["sky"]["zones"][zone]["nodes"][node];
    data["shopIsEmpty"] = json!(ids.is_empty());
    data["shopGoodIds"] = json!(ids);
    data["shopRefreshShow"] = shop["showRefresh"].clone();
    data["shopRefreshCnt"] = shop["refreshCnt"].clone();
    data["shopRefreshCost"] = shop["refreshCost"].clone();
}
