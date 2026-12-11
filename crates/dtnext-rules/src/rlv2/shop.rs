//! 集成战略 V2 商店内容生成与交互。

use super::blackstream_relics as relics;
use super::*;

pub(super) const RL06_SCRAP_SHOP: i64 = 2_097_152;
const RL06_REFRESH_LIMIT: i64 = 4;
const RL06_REFRESH_STEP: i64 = 4;
const RL06_FALLBACK_RELIC: &str = "rogue_6_relic_legacy_1";
const EMPLOY_LIMIT: i64 = 3;

pub(super) fn build_employ_shop(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    zone: i64,
    now: i64,
    event: i64,
    previous: Option<Value>,
) -> Value {
    let mut shop = previous.unwrap_or_else(|| {
        json!({
        "id": format!("zone_{zone}_shop"),
        "bank": {"open": false, "canPut": false, "canWithdraw": false, "withdraw": 0, "cost": 0},
        "canBattle": false, "hasBoss": false, "recycleCount": 0,
        "refreshMethod": "direct", "showRefresh": true, "refreshCnt": RL06_REFRESH_LIMIT,
        "refreshCost": super::mercenary::refresh_cost(pkg, current, RL06_REFRESH_STEP),
        "hasBuyLimit": true, "buyLimit": EMPLOY_LIMIT,
        })
    });
    // 每次进店换名单；同一地图节点的限购与付费刷新余额保持不变。
    shop["goods"] = json!(employ_goods(state, pkg, detail, current, now, event, 0));
    shop
}

fn employ_goods(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    now: i64,
    event: i64,
    generation: i64,
) -> Vec<Value> {
    let gold = shop_gold_id(detail, "rogue_6");
    let unlocked = state.get(&["rlv2", "outer", "rogue_6", "buff", "unlocked"]);
    let discounted = buff_unlocked(unlocked.as_ref(), "rogue_6_outbuff_60");
    super::mercenary::goods(pkg, detail, current, &gold, now, event, generation, discounted)
}

/// BATTLE_SHOP 事件内容（ShopContent 投影）。
///
/// WEAK：id/withdrawMethod/refreshMethod/折扣触发均无内容包来源（§3），这里按抓包
/// 规律投影：普通层 zone_<layer>_shop、attach 商店 default_shop（半价）、
/// 1 券 + 1 战术道具 + 分层藏品，bank 档位决定 bank/canBattle/showRefresh。
pub(super) fn build_shop_content(
    state: &mut PlayerState,
    detail: &Record<'_>,
    pkg: &Package,
    current: &Value,
    theme: &str,
    zone: i64,
    node: &Value,
    reward_keys: &[String],
    now: i64,
    event_index: i64,
    refresh_generation: i64,
    pool_config: Option<&RunPoolConfig>,
) -> Value {
    let investment = theme != "rogue_2" || !matches!(current["game"]["mode"].as_str(), Some("MONTH_TEAM" | "CHALLENGE"));
    let has = |key: &str| investment && reward_keys.iter().any(|reward| reward == key);
    let attached = node
        .get("attach")
        .and_then(Value::as_array)
        .map(|attach| !attach.is_empty())
        .unwrap_or(false);
    let id = if attached {
        String::from("default_shop")
    } else {
        format!("zone_{zone}_shop")
    };
    // 半价店按主题抓包（docs/research/rlv2-shop-data.md §3.3/§3.4）：
    // r3 = default_shop/zone_6_shop，r4 = zone_6_shop；r2 不按店半价，由每件的 rd 决定；
    // r1 没有抓包，沿用旧口径（default_shop 半价）并标 WEAK。
    let theme_no = theme_number(theme);
    let half = match theme_no {
        2 | 6 => false,
        3 => id == "default_shop" || id == "zone_6_shop"
            || super::sami_story::portal_variation(current, &zone.to_string()) == Some("variation_shop"),
        4 => id == "zone_6_shop",
        _ => id == "default_shop",
    };
    let mut rng = SeededRng::new(seed(
        now,
        theme,
        &format!("shop|{zone}|{event_index}|{refresh_generation}"),
    ));
    let caerula_relics = (theme == "rogue_2").then(|| super::caerula_archive::pool(state, detail, current, "relic"));
    let draw = |kind: &str| {
        if let Some(pool) = caerula_relics.as_ref().filter(|_| kind == "relic") {
            return pool.clone();
        }
        item_pool(detail, theme, kind)
    };
    let mut specs: Vec<(String, i64)> = Vec::new();
    let sarkaz = theme == super::sarkaz_mechanics::THEME;
    if theme_no == 1 && zone == 1 {
        let ticket = ["pioneer", "caster", "medic"][rng_below(&mut rng, 3)];
        specs.push((format!("rogue_1_recruit_ticket_{ticket}"), 4));
    } else {
        take_shop_item(&draw, "ticket", 4, &mut rng, &mut specs, pool_config);
    }
    if theme_no != 6 && !sarkaz {
        take_shop_item(&draw, "relic", 8, &mut rng, &mut specs, pool_config);
    }
    take_shop_item(&draw, "tool", 8, &mut rng, &mut specs, pool_config);
    if theme_no != 6 && !sarkaz {
        take_shop_item(&draw, "relic", 8, &mut rng, &mut specs, pool_config);
        take_shop_item(&draw, "relic", 12, &mut rng, &mut specs, pool_config);
    }
    if theme_no == 3 {
        take_shop_item(
            &draw,
            "relic",
            16,
            &mut rng,
            &mut specs,
            pool_config,
        );
    }
    if theme_no == 1 {
        for reward in ["bank_reward_1", "bank_reward_5"] {
            if has(reward) {
                take_shop_item(&draw, "relic", 8, &mut rng, &mut specs, pool_config);
            }
        }
    }
    if !matches!(theme_no, 1 | 6) && has("bank_reward_4") {
        take_shop_item(
            &draw,
            "vision",
            12,
            &mut rng,
            &mut specs,
            pool_config,
        );
        take_shop_item(&draw, "totem", 8, &mut rng, &mut specs, pool_config);
    }
    if !matches!(theme_no, 1 | 6) && has("bank_reward_2") {
        take_shop_item(
            &draw,
            "boss_relic",
            1,
            &mut rng,
            &mut specs,
            pool_config,
        );
    }
    if !matches!(theme_no, 1 | 6) {
        for reward in ["bank_reward_3", "bank_reward_5"] {
            if has(reward) {
                take_shop_item(&draw, "relic", 8, &mut rng, &mut specs, pool_config);
            }
        }
    }
    if sarkaz {
        if let Some((id, price)) = super::sarkaz_weights::shop_fragment(pkg, &mut rng) {
            specs.push((id.to_owned(), price));
        }
    }
    // 抓包商品数：r4 zone_1_shop 9、其余 r4 店 10；r3 半价店 9、普通店 6-7。
    // 内容包没有货架槽位表，只能按店 id 补齐藏品候选（WEAK：类型分布未取证）。
    let target_goods = match theme_no {
        3 if half => 9,
        3 => 6 + rng_below(&mut rng, 2),
        4 if id == "zone_1_shop" => 9,
        4 => 10,
        _ => specs.len(),
    };
    while specs.len() < target_goods {
        let count = specs.len();
        if sarkaz {
            let rarity = super::sarkaz_weights::shop_relic_tier(&mut rng);
            for tier in [rarity, 2, 3, 4] {
                let candidates = super::sarkaz_mechanics::relic_candidates(pkg, current, tier..=tier).unwrap_or_default();
                let available: Vec<_> = candidates.into_iter()
                    .filter(|id| specs.iter().all(|(selected, _)| selected != id))
                    .collect();
                if !available.is_empty() {
                    specs.push((available[rng_below(&mut rng, available.len())].into(), tier * 4));
                    break;
                }
            }
        } else {
            take_shop_item(&draw, "relic", 8, &mut rng, &mut specs, pool_config);
        }
        if specs.len() == count {
            break;
        }
    }
    if theme == "rogue_5" && (1..=8).contains(&zone) {
        if zone == 1 {
            specs.push(("rogue_5_relic_legacy_151".into(), 8));
        }
        if let Some(coin) = super::jiyuan_copper::stock_coin(detail, now, &format!("shop-copper|{zone}|{event_index}|{refresh_generation}"), false) {
            specs.push(coin);
        }
    }
    let mut goods: Vec<Value> = specs
        .iter()
        .enumerate()
        .map(|(index, (item_id, cost))| {
            let item_id = if item_id.contains("_recruit_ticket_") {
                super::battle_reward::recruit_ticket_variant(
                    pkg,
                    current,
                    theme,
                    item_id,
                    "shop",
                )
            } else {
                item_id.clone()
            };
            let base = *cost;
            // 折扣比例（priceCount = ceil(origCost * ratio)）：
            // - r2：按件 rd ∈ {0.4, 1, 1.5}（抓包 141 条里 14/111/13 条；0 只出现在全零清空快照）；
            // - r3/r4：半价店 ratio=0.5，其余 1；
            // - 其余主题（含 r1）：沿用旧口径 half → 0.5。
            let ratio = if theme_no == 2 {
                r2_price_ratio(&mut rng)
            } else if half {
                0.5
            } else {
                1.0
            };
            let price = if sarkaz {
                sarkaz_price(pkg, detail, current, &item_id, base, half)
            } else {
                (base as f64 * ratio).ceil() as i64
            };
            let display = if sarkaz { price != base } else if theme_no == 2 { ratio != 1.0 } else { half };
            // _retainDiscount 的口径（抓包）：
            // - r2：写 rd 本身；
            // - r3/r4：无论全价/半价都写 1，折扣由 displayPriceChg 表达（§7.2#3）；
            // - r1（无抓包）：半价店写 0.5，其余 1。
            let retain = if theme_no == 2 {
                if ratio == 1.0 { json!(1) } else { json!(ratio) }
            } else if theme_no == 3 || theme_no == 4 {
                json!(1)
            } else if half {
                json!(0.5)
            } else {
                json!(1)
            };
            json!({
                "index": index.to_string(),
                "itemId": item_id,
                "count": 1,
                "priceId": format!("{theme}_gold"),
                "priceCount": price,
                "origCost": base,
                "displayPriceChg": display,
                "_retainDiscount": retain,
            })
        })
        .collect();
    if theme_no == 2 {
        sync_caerula_gold_prices(pkg, current, &mut goods);
    }
    let open = if sarkaz {
        current["game"]["mode"].as_str() == Some("NORMAL")
    } else {
        theme_no != 1 && (has("bank_reward_1") || has("bank_reward_2") || has("bank_reward_3"))
    };
    let can_withdraw = open && has("bank_reward_1");
    let can_battle = theme_no != 1 && has("bank_reward_2");
    let can_refresh = if sarkaz {
        sarkaz_shop_upgrade(current, "node_update_6")
    } else {
        theme_no != 1 && has("bank_reward_5")
    };
    let withdraw_method = if theme_no == 2 { "exchange" } else { "fee_add" };
    let refresh_method = if theme_no == 2 { "dice" } else { "direct" };
    let mut bank = json!({
        "open": open,
        "canPut": open,
        "canWithdraw": can_withdraw,
        "withdraw": 0,
        "cost": if theme_no == 2 { 0 } else { 1 },
    });
    if sarkaz {
        bank["withdrawLimit"] = json!(super::trader::sarkaz_withdraw_limit(detail, current));
    }
    let mut shop = json!({
        "bank": bank,
        "id": id,
        "goods": goods,
        "canBattle": can_battle,
        "hasBoss": true,
        "refreshCnt": i64::from(can_refresh),
        "showRefresh": can_refresh,
        "withdrawMethod": withdraw_method,
        "refreshMethod": refresh_method,
        "_done": false,
    });
    if sarkaz {
        let enabled = sarkaz_shop_upgrade(current, "node_update_7");
        shop["recycleCount"] = json!(if enabled { 5 } else { 0 });
        sync_sarkaz_recycle(&mut shop, current, detail);
    }
    shop
}

const CAERULA_DISCOUNT_RELIC: &str = "rogue_2_relic_grace_49";
const CAERULA_REFRESH_RELIC: &str = "rogue_2_relic_grace_68";

fn sync_caerula_gold_prices(pkg: &Package, current: &Value, goods: &mut [Value]) {
    let active = current["inventory"]["relic"].as_object().is_some_and(|relics| {
        relics.values().any(|relic| {
            relic["id"].as_str() == Some(CAERULA_DISCOUNT_RELIC)
                && relic["used"].as_bool() != Some(true)
        })
    });
    let multiplier: f64 = if active {
        relic_buffs(pkg, "rogue_2", CAERULA_DISCOUNT_RELIC)
            .into_iter().flatten()
            .filter(|buff| buff.key == "shop_discount" && buff.text("id").as_deref() == Some("rogue_2_gold"))
            .filter_map(|buff| buff.num("up"))
            .map(|up| (1.0 + up).max(0.0))
            .product()
    } else {
        1.0
    };
    for good in goods {
        if good["priceId"].as_str() != Some("rogue_2_gold") || good["count"].as_i64().unwrap_or(0) <= 0 {
            continue;
        }
        let Some(base) = good["origCost"].as_i64().filter(|&cost| cost > 0) else { continue };
        let Some(retained) = good["_retainDiscount"].as_f64().filter(|ratio| ratio.is_finite() && *ratio > 0.0) else { continue };
        // 保留骰子折扣，按原价重新计算，购买铁锤或重复打开商店时不会被再次乘算。
        let ratio = retained * multiplier;
        good["priceCount"] = json!(((base as f64 * ratio).ceil() as i64).max(1));
        good["displayPriceChg"] = json!(ratio != 1.0);
    }
}

pub(super) fn offer_caerula_refresh_relic(
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    shop: &mut Value,
    roll: i64,
    now: i64,
    event: &str,
    pool_config: Option<&RunPoolConfig>,
) {
    if roll < 7 || roguelike_item_type(pkg, detail, CAERULA_REFRESH_RELIC).as_deref() != Some("RELIC")
        || super::blackstream_mechanics::has_relic(current, CAERULA_REFRESH_RELIC)
        || pool_config.and_then(|config| config.weight(PoolKind::ItemRelic, CAERULA_REFRESH_RELIC)) == Some(0)
    {
        return;
    }
    let Some(goods) = shop["goods"].as_array_mut() else { return };
    if goods.iter().any(|good| good["itemId"].as_str() == Some(CAERULA_REFRESH_RELIC)) {
        return;
    }
    // PRTS 已确认骰点门槛，缺少官服出现率和货位样本。
    let mut rng = SeededRng::new(seed(now, "rogue_2", &format!("merchant-refresh-relic|{event}")));
    if !rng_chance(&mut rng, 0.25) {
        return;
    }
    let offer = goods.iter_mut().filter(|good| {
        good["itemId"].as_str().is_some_and(|id| {
            roguelike_item_type(pkg, detail, id).as_deref() == Some("RELIC")
        })
    }).max_by_key(|good| good["origCost"].as_i64().unwrap_or_default());
    if let Some(offer) = offer {
        offer["itemId"] = json!(CAERULA_REFRESH_RELIC);
        offer["origCost"] = json!(12);
        sync_caerula_gold_prices(pkg, current, goods);
    }
}

pub(super) fn shop_gold_id(detail: &Record<'_>, theme: &str) -> String {
    detail
        .table("GameConst")
        .and_then(|consts| {
            consts
                .str("GoldItemId")
                .or_else(|| consts.str("goldItemId"))
        })
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{theme}_gold"))
}

pub(super) fn is_rl06_merchant(node_type: i64) -> bool {
    matches!(node_type, EV_SHOP | EV_BATTLE_SHOP | RL06_SCRAP_SHOP)
}

pub(super) fn configure_sami_shop(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    shop: &mut Value,
    now: i64,
    event_index: i64,
    generation: i64,
) {
    if generation == 0 && super::sami_progress::unlocked(state, 19) {
        shop["refreshCnt"] = json!(1);
        shop["showRefresh"] = json!(true);
    }
    let Some(goods) = shop["goods"].as_array_mut() else {
        return;
    };
    let mut rng = SeededRng::new(seed(now, "rogue_3", &format!("invite|{event_index}|{generation}")));
    if super::sami_chaos::invite_available(state, detail, current, now)
        && rng_chance(&mut rng, 0.8)
    {
        if let Some(good) = goods.iter_mut().rev().find(|good| {
            good["itemId"].as_str().is_some_and(|id| id.starts_with("rogue_3_relic_"))
        }) {
            good["itemId"] = json!("rogue_3_relic_boss_4a");
            good["origCost"] = json!(1);
            good["priceCount"] = json!(1);
            good["displayPriceChg"] = json!(false);
        }
    }
    for good in goods {
        let Some(base) = good["origCost"].as_i64() else {
            continue;
        };
        let previous = good["priceCount"].as_i64().unwrap_or(base);
        let price = super::sami_chaos::shop_price(current, base, previous);
        good["priceCount"] = json!(price);
        good["displayPriceChg"] = json!(price != base);
    }
}

fn rl06_can_recycle(state: &mut PlayerState, node_type: i64) -> bool {
    node_type == RL06_SCRAP_SHOP
        || (is_rl06_merchant(node_type) && rl06_shop_buff_unlocked(state, "rogue_6_outbuff_11"))
}

fn rl06_shop_buff_unlocked(state: &mut PlayerState, buff: &str) -> bool {
    let unlocked = state.get(&["rlv2", "outer", "rogue_6", "buff", "unlocked"]);
    buff_unlocked(unlocked.as_ref(), buff)
}

fn rl06_relic_available(current: &Value, id: &str) -> bool {
    let base = relics::base_id(id);
    if base == RL06_FALLBACK_RELIC {
        return relics::fallback(current).is_some();
    }
    !relics::instances(current)
        .any(|(_, item)| item["id"].as_str().map(relics::base_id) == Some(base))
}

fn rl06_relic_base_price(detail: &Record<'_>, id: &str) -> i64 {
    // PRTS 拟造物质编目列出常规稀有度基础价；两种特殊标价取路标档案馆拓展一期快照。
    match id {
        "rogue_6_relic_artifact_1" => 4,
        super::blackstream_effects::SANDBOX_BETA => 1,
        _ => match relics::rarity(detail, id) {
            4 => 16,
            3 => 12,
            _ => 8,
        },
    }
}

fn append_rl06_relic_goods(
    state: &mut PlayerState,
    current: &Value,
    detail: &Record<'_>,
    goods: &mut Vec<Value>,
    gold: &str,
    zone: &str,
    rng: &mut SeededRng,
) {
    let zone = zone.parse::<i64>().unwrap_or(0);
    let code = if (1000..1005).contains(&zone) {
        format!("node_battle_shop_merchant_f{}", zone - 999)
    } else if (3000..3900).contains(&zone) {
        let origin = crate::ext::ext_get_i64(state, &["rlv2","run","gridPortal","returnZone"]).unwrap_or(0);
        if (1002..1005).contains(&origin) {
            format!("node_battle_shop_merchant_f{}-treehole", origin - 999)
        } else { "node_battle_shop_merchant".into() }
    } else { "node_battle_shop_merchant".into() };
    let mut pool = relics::pool(state, detail, current, &code);
    let config = active_pool_config(state, "rogue_6").ok().flatten();
    let rewards = state.get(&["rlv2", "outer", "rogue_6", "bank", "reward"]);
    let extra = ["bank_reward_3", "bank_reward_5"]
        .into_iter()
        .filter(|id| rewards.as_ref().is_some_and(|rows| rows.get(*id).is_some()))
        .count();
    for _ in 0..(3 + extra) {
        let Some(index) = pool_index(rng, &pool, config.as_ref(), PoolKind::ItemRelic) else {
            if pool.is_empty() {
                if let Some(id) = relics::fallback(current) {
                    append_rl06_relic_good(detail, goods, gold, &id);
                }
            }
            break;
        };
        let id = pool.swap_remove(index);
        append_rl06_relic_good(detail, goods, gold, &id);
    }
}

fn append_rl06_relic_good(detail: &Record<'_>, goods: &mut Vec<Value>, gold: &str, id: &str) {
    let base = rl06_relic_base_price(detail, id);
    goods.push(json!({
        "index": goods.len().to_string(), "itemId": id, "count": 1,
        "priceId": gold, "priceCount": base, "origCost": base, "displayPriceChg": false,
        "_retainDiscount": 1,
    }));
}

fn rl06_loot_good(good: &Value) -> bool {
    good["_retainDiscount"].as_f64() == Some(0.0) && good["priceCount"].as_i64() == Some(0)
}

fn rl06_gold_quote(pkg: &Package, detail: &Record<'_>, current: &Value, good: &Value) -> Option<(i64, i64)> {
    let id = good["itemId"].as_str()?;
    let base = if id.starts_with("rogue_6_scrap_") {
        rl06_scrap_buy_price(id)?
    } else {
        good["origCost"].as_i64().filter(|cost| *cost >= 0)?
    };
    let price = if rl06_loot_good(good) {
        0 // 商店战清零的货架；开打至领奖结束仍由 pending 门禁保护。
    } else {
        relics::shop_price(pkg, detail, current, id, base)
    };
    Some((base, price))
}

pub(super) fn sync_rl06_merchant_shelf(
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    shop: &mut Value,
) {
    let gold = shop_gold_id(detail, "rogue_6");
    let Some(goods) = shop["goods"].as_array_mut() else {
        return;
    };
    goods.retain_mut(|good| {
        if good["count"].as_i64().unwrap_or(0) <= 0 || good["priceId"].as_str() != Some(&gold) {
            return true;
        }
        let Some((base, price)) = rl06_gold_quote(pkg, detail, current, good) else {
            return !good["itemId"].as_str().is_some_and(|id| id.starts_with("rogue_6_scrap_"));
        };
        if !rl06_loot_good(good) {
            good["origCost"] = json!(base);
            good["priceCount"] = json!(price);
            good["displayPriceChg"] = json!(base != price);
        }
        true
    });
}

pub(crate) fn repair_rl06_shop_prices(pkg: &Package, current: &mut Value) {
    if current["game"]["theme"] != "rogue_6" {
        return;
    }
    let Some((zone, node, _, _, _, map_node)) = cursor_node_with_index(current) else {
        return;
    };
    if !map_node["type"].as_i64().is_some_and(is_rl06_merchant) {
        return;
    }
    let Some((position, mut shop)) = current.pointer("/player/pending").and_then(Value::as_array)
        .and_then(|pending| {
            let position = find_shop_event(pending)?;
            Some((position, shop_content(&pending[position])?))
        })
    else {
        return;
    };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, "rogue_6") else {
        return;
    };
    sync_rl06_merchant_shelf(pkg, &detail, current, &mut shop);
    project_rl06_shelf(current, &zone, &node, &shop);
    replace_shop_content(&mut current["player"]["pending"][position], shop);
}

/// 补齐黑流树海的主题货架。秘境行商只交易零件；普通行商保留常规商品。
pub(super) fn configure_rl06_shop(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    detail: &Record<'_>,
    shop: &mut Value,
    zone: &str,
    node: &str,
    node_type: i64,
    now: i64,
    event_index: i64,
    refresh_generation: i64,
) -> usize {
    let theme = "rogue_6";
    let secret = node_type == RL06_SCRAP_SHOP;
    if !is_rl06_merchant(node_type) {
        return 0;
    }
    let data = pkg
        .record(RLV2_TABLE, RLV2_MODULES, theme)
        .and_then(|module| module.table("Scrap"));
    let gold_id = shop_gold_id(detail, theme);
    if secret {
        shop["goods"] = json!([]);
        shop["bank"]["open"] = json!(false);
        shop["bank"]["canPut"] = json!(false);
        shop["bank"]["canWithdraw"] = json!(false);
        shop["canBattle"] = json!(false);
        shop["hasBoss"] = json!(false);
    }
    if current.pointer("/game/mode").and_then(Value::as_str) == Some("MONTH_TEAM") {
        shop["bank"]["open"] = json!(false);
        shop["bank"]["canPut"] = json!(false);
        shop["bank"]["canWithdraw"] = json!(false);
    }
    if let Some(goods) = shop.get_mut("goods").and_then(Value::as_array_mut) {
        let mut rng = SeededRng::new(seed(
            now,
            theme,
            &format!("scrapShop|{event_index}|{refresh_generation}"),
        ));
        if !secret {
            let mut relic_rng = SeededRng::new(seed(
                now,
                theme,
                &format!("shopRelics|{event_index}|{refresh_generation}"),
            ));
            append_rl06_relic_goods(state, current, detail, goods, &gold_id, zone, &mut relic_rng);
            let effects = super::blackstream_bands::recruit_effect(pkg, current, 0);
            if let Some(ticket) = ["pool_recruit_2", "pool_shop_upgrade_1"].into_iter()
                .find_map(|slot| effects.shop_slot_pool(slot))
                .and_then(|pool| super::blackstream_bands::tactical_shop_ticket(detail, pool))
            {
                if let Some(slot) = goods.iter_mut().find(|good| good["itemId"].as_str()
                    .is_some_and(|item| item.starts_with("rogue_6_recruit_ticket_")))
                {
                    slot["itemId"] = json!(ticket);
                }
            }
        }
        if let Some(data) = &data {
            append_scrap_goods(goods, data, "GoodsScrapData", 2, &gold_id, &mut rng);
        }
        let zone: i64 = zone.parse().unwrap_or(0);
        let beta = super::blackstream_effects::SANDBOX_BETA;
        if !secret && (1000..=1002).contains(&zone)
            && super::blackstream_story::base_routes_unlocked(state, current)
            && rng_below(&mut rng, 4) != 0
            && !super::blackstream_mechanics::has_relic(current, beta)
            && !goods.iter().any(|good| good.get("itemId").and_then(Value::as_str) == Some(beta))
        {
            append_rl06_relic_good(detail, goods, &gold_id, beta);
        }
        if let Some(data) = &data {
            if secret {
                append_scrap_goods(goods, data, "MoveScrapData", 1, &gold_id, &mut rng);
                append_scrap_goods(goods, data, "PassiveScrapData", 1, &gold_id, &mut rng);
            } else {
                let unlocked = super::development::run_unlocked(state);
                if super::development::difficulty_active(pkg, current, unlocked.as_ref(), super::development::OVIPAROUS) {
                    append_scrap_goods(goods, data, "GoodsScrapData", 2, &gold_id, &mut rng);
                }
            }
        }
    }
    sync_rl06_merchant_shelf(pkg, detail, current, shop);
    // PRTS r450683：秘境行商自带回收，诡意行商需要生命游戏「额叶」。
    if refresh_generation == 0 {
        let enabled = rl06_shop_buff_unlocked(state, "rogue_6_outbuff_10");
        shop["refreshCnt"] = json!(if enabled { RL06_REFRESH_LIMIT } else { 0 });
        shop["showRefresh"] = json!(enabled);
        shop["refreshCost"] = json!(rl06_refresh_base(pkg, current));
    }
    if rl06_can_recycle(state, node_type) {
        shop["recycleGoods"] = json!([]);
        sync_rl06_scrap_recycle(shop, current, detail);
    } else {
        shop["recycleCount"] = json!(0);
    }
    if refresh_generation == 0 {
        if let Some((lost, _)) = super::blackstream_mechanics::storeroom_at(current, zone, node) {
            trim_storeroom_shelf(shop, lost);
            return lost;
        }
    }
    0
}

fn trim_storeroom_shelf(shop: &mut Value, lost: usize) {
    if let Some(goods) = shop.get_mut("goods").and_then(Value::as_array_mut) {
        goods.truncate(goods.len().saturating_sub(lost));
    }
}

/// 2.7.91 的 SellPrice 是基础估价。行商售价与可售范围取自对应版本的引擎配件目录。
fn rl06_scrap_buy_price(id: &str) -> Option<i64> {
    match id.strip_prefix("rogue_6_scrap_")? {
        "M_01" | "M_02" | "M_15" => Some(2),
        "G_01" | "G_02" | "G_03" | "G_15" | "M_03" | "M_05" | "M_06" | "M_07" | "M_13"
        | "P_01" | "P_02" | "P_03" | "P_07" | "P_08" => Some(4),
        "G_05" | "G_13" | "G_14" | "G_19" | "M_04" => Some(6),
        "G_04" | "G_17" | "M_08" | "M_09" | "P_04" | "P_05" | "P_06" | "P_09" => Some(8),
        "G_06" | "G_07" | "M_10" | "M_14" => Some(12),
        "M_16" => Some(16),
        _ => None,
    }
}

fn append_scrap_goods(
    goods: &mut Vec<Value>,
    data: &Record<'_>,
    table: &str,
    count: usize,
    gold_id: &str,
    rng: &mut SeededRng,
) {
    let Some(rows) = data.list(table) else {
        return;
    };
    let mut candidates: Vec<_> = (0..rows.len())
        .filter_map(|i| {
            let row = rows.table(i)?;
            let id = row.str("Key")?;
            Some((id, rl06_scrap_buy_price(id)?))
        })
        .collect();
    for _ in 0..count.min(candidates.len()) {
        let index = rng_below(rng, candidates.len());
        let (item_id, price) = candidates.swap_remove(index);
        goods.push(json!({
            "index": goods.len().to_string(),
            "itemId": item_id,
            "count": 1,
            "priceId": gold_id,
            "priceCount": price,
            "origCost": price,
            "displayPriceChg": false,
            "ban": 0,
            "_retainDiscount": 1,
        }));
    }
}

/// 客户端用 recycleGoods[].index 反查 scrap.inventory；回收报价是实例当前估价，
/// 不能从物品 ID 合并，也不能用内容包的初始估价覆盖已经变化的 value。
pub(super) fn sync_rl06_scrap_recycle(shop: &mut Value, current: &Value, detail: &Record<'_>) {
    if !shop.get("recycleGoods").is_some_and(Value::is_array) {
        return;
    }
    let gold_id = shop_gold_id(detail, "rogue_6");
    let mut recycle = Vec::new();
    if let Some(inventory) = current
        .pointer("/module/scrap/inventory")
        .and_then(Value::as_object)
    {
        for (inst_id, scrap) in inventory {
            let Some(item_id) = scrap.get("id").and_then(Value::as_str) else {
                continue;
            };
            let Some(value) = scrap.get("value").and_then(Value::as_i64) else {
                continue;
            };
            let price = super::blackstream_mechanics::scrap_sale_value(current, value);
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

/// 定位 BATTLE_SHOP pending（旧版参考实现的 SHOP 形状也兼容）。
pub(super) fn find_shop_event(pending: &[Value]) -> Option<usize> {
    if pending_has_copper(pending) {
        return None;
    }
    pending.iter().position(|event| {
        matches!(
            event.get("type").and_then(Value::as_str),
            Some("BATTLE_SHOP") | Some("SHOP")
        )
    })
}

fn pending_has_copper(pending: &[Value]) -> bool {
    pending.iter().any(|event| event["type"].as_str() == Some("CHANGE_COPPER"))
}

/// 商店战尚未结算时，所有商店/银行动作都必须停在规则层，避免零价拿货或
/// 在 BATTLE_REWARD 期间继续改商店状态。
pub(super) fn pending_has_battle(pending: &[Value]) -> bool {
    pending.iter().any(|event| {
        matches!(
            event.get("type").and_then(Value::as_str),
            Some("BATTLE") | Some("BATTLE_REWARD")
        )
    })
}

/// 商店事件内容键：当前客户端 battleShop，旧参考实现 shop。
fn shop_content_key(event: &Value) -> Option<&'static str> {
    let content = event.get("content")?;
    if content.get("battleShop").is_some() {
        Some("battleShop")
    } else if content.get("shop").is_some() {
        Some("shop")
    } else {
        None
    }
}

/// 商店事件里的 ShopContent 副本。
pub(super) fn shop_content(event: &Value) -> Option<Value> {
    let key = shop_content_key(event)?;
    event
        .get("content")
        .and_then(|content| content.get(key))
        .cloned()
}

/// 把重建后的 ShopContent 写回同 index 的事件。
pub(super) fn replace_shop_content(event: &mut Value, shop: Value) {
    if let Some(key) = shop_content_key(event) {
        event["content"][key] = shop;
    }
}

/// select/recycle 里的商品 index。官方字段是字符串，并容忍数字。
fn shop_index(value: &str) -> Option<usize> {
    value.trim().parse::<usize>().ok()
}

/// 商品下标优先按数组位置；旧快照允许 index 字段与位置不一致时按 index 字段兜底。
fn good_position(goods: &[Value], select: &str) -> Option<usize> {
    let wanted = shop_index(select)?;
    if goods.get(wanted).is_some_and(|good| {
        good.get("index")
            .and_then(Value::as_str)
            .map(|index| shop_index(index) == Some(wanted))
            .unwrap_or(true)
    }) {
        return Some(wanted);
    }
    goods
        .iter()
        .position(|good| good.get("index").and_then(Value::as_str) == Some(select))
}

/// 商店购买支付：gold/hp 走 player.property，其它 priceId 走 inventory.consumable。
/// 余额不足时返回 false 且不改任何状态（官方静默 no-op）。
fn pay_shop_price(
    state: &mut PlayerState,
    player: &mut Value,
    current: &mut Value,
    detail: &Record<'_>,
    theme: &str,
    price_id: &str,
    price_count: i64,
) -> bool {
    if price_count <= 0 {
        return true;
    }
    let game_const = detail.table("GameConst");
    let gold_id = shop_gold_id(detail, theme);
    let hp_id = game_const
        .as_ref()
        .and_then(|consts| consts.str("HpItemId"))
        .unwrap_or_default()
        .to_string();

    if price_id == gold_id {
        let Some(property) = player.get_mut("property").and_then(Value::as_object_mut) else {
            return false;
        };
        let gold = property.get("gold").and_then(Value::as_i64).unwrap_or(0);
        if gold < price_count {
            return false;
        }
        property.insert("gold".into(), json!(gold - price_count));
        if theme == "rogue_2" {
            super::caerula_commission::gold_spent(player, price_count);
            super::caerula_archive::shop_spend(state, price_count);
        }
        if matches!(theme, "rogue_1" | "rogue_5" | "rogue_6") {
            run_counter_add(state, &["goldSpent"], price_count);
        }
        return true;
    }
    if !hp_id.is_empty() && price_id == hp_id {
        let Some(hp) = player
            .get_mut("property")
            .and_then(|property| property.get_mut("hp"))
            .and_then(Value::as_object_mut)
        else {
            return false;
        };
        let current_hp = hp.get("current").and_then(Value::as_i64).unwrap_or(0);
        // HP 商店不能把当前生命扣到 0；余额不足同样静默 no-op。
        if current_hp <= price_count {
            return false;
        }
        hp.insert("current".into(), json!(current_hp - price_count));
        if theme == "rogue_5" {
            run_counter_add(state, &["hpSpent"], price_count);
        } else if theme == "rogue_2" {
            super::caerula_archive::lose_hp(state, price_count);
        }
        return true;
    }

    let Some(inv) = current.get_mut("inventory") else {
        return false;
    };
    let Some(consumable) = inv.get_mut("consumable").and_then(Value::as_object_mut) else {
        return false;
    };
    let have = consumable
        .get(price_id)
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if have < price_count {
        return false;
    }
    consumable.insert(price_id.to_string(), json!(have - price_count));
    true
}

/// 购买一个商店条目：先支付、再售罄、再发货；支付失败时整条 no-op。
fn buy_shop_good(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    detail: &Record<'_>,
    now: i64,
    player: &mut Value,
    current: &mut Value,
    shop: &mut Value,
    select: &str,
    sky_shop: bool,
    ticket_indexes: &mut Vec<String>,
    pushes: &mut Vec<Value>,
) -> Result<bool, RuleError> {
    let half = shop["id"] == "zone_6_shop";
    let Some(goods) = shop.get_mut("goods").and_then(Value::as_array_mut) else {
        return Ok(false);
    };
    let position = if sky_shop {
        // 易与下发字符串货位（如 g_final），客户端原样回传。只认当前货架的唯一原值。
        let mut matches = goods.iter().enumerate().filter(|(_, good)| {
            !select.is_empty() && good.get("index").and_then(Value::as_str) == Some(select)
        });
        matches.next().and_then(|(position, _)| matches.next().is_none().then_some(position))
    } else {
        good_position(goods, select)
    };
    let Some(position) = position else {
        return Ok(false);
    };
    let good = &goods[position];
    let count = good.get("count").and_then(Value::as_i64).unwrap_or(0);
    if count <= 0 {
        return Ok(false);
    }
    let item_id = good
        .get("itemId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let price_id = good
        .get("priceId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if item_id.is_empty() {
        return Ok(false);
    }
    let kind = roguelike_item_type(pkg, detail, &item_id).unwrap_or_else(|| "NONE".into());
    let price_count = if theme == "rogue_6" {
        if matches!(kind.as_str(), "RELIC" | "LEGACY") && !rl06_relic_available(current, &item_id) {
            return Ok(false);
        }
        if price_id != shop_gold_id(detail, theme) {
            return Ok(false);
        }
        let Some((_, price)) = rl06_gold_quote(pkg, detail, current, good) else {
            return Ok(false);
        };
        price
    } else if theme == super::sarkaz_mechanics::THEME && price_id == "rogue_4_gold"
        && good["_retainDiscount"].as_f64() != Some(0.0)
    {
        good["origCost"].as_i64().map_or_else(
            || good["priceCount"].as_i64().unwrap_or(0),
            |base| sarkaz_price(pkg, detail, current, &item_id, base, half),
        )
    } else {
        good.get("priceCount").and_then(Value::as_i64).unwrap_or(0)
    };
    if !pay_shop_price(state, player, current, detail, theme, &price_id, price_count) {
        return Ok(false);
    }
    if theme == super::sarkaz_mechanics::THEME {
        super::sarkaz_relics::trade_rewards(state, pkg, detail, current, player, true, now)?;
    }
    if let Some(good) = goods.get_mut(position).and_then(Value::as_object_mut) {
        good.insert("count".into(), json!(count - 1));
    }

    let is_ticket = kind == "RECRUIT_TICKET"
        || kind == "UPGRADE_TICKET"
        || (kind == "CUSTOM_TICKET" && item_id.ends_with("_candle"));
    if theme == "rogue_6" && kind == "SCRAP" {
        pushes.extend(super::scrap::gain(state, pkg, current, &item_id, now)?);
    } else if is_ticket {
        let index = add_recruit_ticket_entry(current, &item_id, now);
        ticket_indexes.push(index);
    } else if kind == "ACTIVE_TOOL" && theme != "rogue_1" {
        add_active_tool(current, &item_id, now);
        if theme == "rogue_2" {
            super::caerula_progress::note_collectible(state, &item_id)?;
        }
        if theme == "rogue_6" {
            count_exploration_item(state, theme, 1);
        }
        if matches!(theme, "rogue_5" | "rogue_6") {
            run_counter_add(state, &["activeTools"], 1);
        }
    } else if kind == "EXPLORE_TOOL" {
        add_explore_tool(current, &item_id, 1, now);
        count_exploration_item(state, theme, 1);
    } else if kind == "FRAGMENT" && theme == super::sarkaz_mechanics::THEME {
        super::sarkaz_mechanics::add_fragment(state, pkg, current, &item_id, now)?;
    } else {
        let item = json!({ "id": item_id, "type": "ITEM", "count": 1 });
        pushes.extend(grant_reward_item(state, pkg, theme, detail, player, current, &item, now)?);
    }
    if theme == super::sarkaz_mechanics::THEME {
        for good in goods.iter_mut().filter(|good| {
            good["priceId"] == "rogue_4_gold" && good["_retainDiscount"].as_f64() != Some(0.0)
        }) {
            if let (Some(id), Some(base)) = (good["itemId"].as_str(), good["origCost"].as_i64()) {
                let price = sarkaz_price(pkg, detail, current, id, base, half);
                good["priceCount"] = json!(price);
                good["displayPriceChg"] = json!(price != base);
            }
        }
    } else if theme == "rogue_2" && item_id == CAERULA_DISCOUNT_RELIC {
        sync_caerula_gold_prices(pkg, current, goods);
    }
    Ok(true)
}

fn sarkaz_price(
    pkg: &Package, detail: &Record<'_>, current: &Value, id: &str, base: i64, half: bool,
) -> i64 {
    let ratio = if half { 0.5 } else { 1.0 };
    (base as f64 * ratio * super::sarkaz_era::shop_multiplier(current)
        * super::sarkaz_relics::shop_multiplier(pkg, detail, current, id)).ceil() as i64
}

fn hire_shop_good(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    player: &mut Value,
    current: &mut Value,
    shop: &mut Value,
    select: &str,
) -> Result<bool, RuleError> {
    let remaining = shop["buyLimit"].as_i64().unwrap_or(0);
    if remaining <= 0 {
        return Ok(false);
    }
    let Some(goods) = shop["goods"].as_array_mut() else {
        return Ok(false);
    };
    let Some(position) = good_position(goods, select) else {
        return Ok(false);
    };
    let good = &mut goods[position];
    let Some(id) = good["itemId"].as_str() else {
        return Ok(false);
    };
    let Some(cost) = good["priceCount"].as_i64().filter(|cost| *cost >= 0) else {
        return Ok(false);
    };
    let gold = shop_gold_id(detail, "rogue_6");
    if good["count"].as_i64() != Some(1)
        || good["priceId"].as_str() != Some(&gold)
        || super::mercenary::in_troop(current, id, false)
    {
        return Ok(false);
    }
    let Some(chars) = current.pointer("/troop/chars").and_then(Value::as_object) else {
        return Err(RuleError::internal("对局编队缺失"));
    };
    let inst = super::recruit::next_troop_inst(state, chars)?;
    let Some(mut character) = super::mercenary::character(pkg, id, inst) else {
        return Err(RuleError::internal("佣兵养成数据缺失"));
    };
    if !pay_shop_price(state, player, current, detail, "rogue_6", &gold, cost) {
        return Ok(false);
    }
    super::training_effects::project_char(state, "rogue_6", id, &mut character);
    current["troop"]["chars"][inst.to_string()] = character;
    good["count"] = json!(0);
    run_counter_add(state, &["hiredChars"], 1);
    shop["buyLimit"] = json!(remaining - 1);
    Ok(true)
}

fn sarkaz_shop_upgrade(current: &Value, id: &str) -> bool {
    current["game"]["mode"].as_str() == Some("NORMAL")
        && super::sarkaz_upgrade::unlocked(current, "BATTLE_SHOP", id)
}

fn sarkaz_recycle_price(weight: i64) -> i64 {
    if weight >= 4 { 2 } else { 1 }
}

fn sync_sarkaz_recycle(shop: &mut Value, current: &Value, detail: &Record<'_>) {
    let enabled = sarkaz_shop_upgrade(current, "node_update_7");
    let remaining = shop["recycleCount"].as_i64().unwrap_or(0).clamp(0, 5);
    let remaining = if enabled { remaining } else { 0 };
    shop["recycleCount"] = json!(remaining);

    let gold = shop_gold_id(detail, super::sarkaz_mechanics::THEME);
    let mut slots: Vec<_> = current
        .pointer("/module/fragment/fragments")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(_, fragment)| fragment["used"].as_bool() != Some(true))
        .filter_map(|(index, fragment)| {
            Some((index, fragment["id"].as_str()?, fragment["weight"].as_i64()?))
        })
        .collect();
    slots.sort_by_key(|(index, _, _)| index.strip_prefix("f_").and_then(|n| n.parse::<u64>().ok()));
    let goods = if remaining > 0 {
        slots.into_iter().map(|(index, id, weight)| {
            let price = sarkaz_recycle_price(weight);
            json!({
                "index": index,
                "itemId": id,
                "priceId": gold,
                "priceCount": price,
                "origCost": price,
                "displayPriceChg": false,
                "count": 1,
            })
        }).collect()
    } else {
        Vec::new()
    };
    shop["recycleGoods"] = Value::Array(goods);
}

fn recycle_sarkaz_fragment(
    current: &mut Value,
    player: &mut Value,
    shop: &mut Value,
    index: &str,
) -> Result<(), RuleError> {
    let remaining = shop["recycleCount"].as_i64().unwrap_or(0).clamp(0, 5);
    if remaining == 0 || !sarkaz_shop_upgrade(current, "node_update_7") {
        return Err(RuleError::bad_request("本商店当前不能回购思绪"));
    }
    let fragment = current
        .pointer_mut("/module/fragment/fragments")
        .and_then(Value::as_object_mut)
        .and_then(|fragments| fragments.get_mut(index))
        .filter(|fragment| fragment["used"].as_bool() != Some(true))
        .ok_or_else(|| RuleError::bad_request("没有这缕可回购的思绪"))?;
    let weight = fragment["weight"]
        .as_i64()
        .ok_or_else(|| RuleError::bad_request("思绪负荷缺失"))?;
    let gold = player
        .pointer("/property/gold")
        .and_then(Value::as_i64)
        .ok_or_else(|| RuleError::bad_request("源石锭余额缺失"))?;

    player["property"]["gold"] = json!(gold.saturating_add(sarkaz_recycle_price(weight)));
    fragment["used"] = json!(true);
    super::sarkaz_mechanics::update_weight(current);
    shop["recycleCount"] = json!(remaining - 1);
    Ok(())
}

fn recycle_rl06_scrap(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    player: &mut Value,
    shop: &mut Value,
    inst_id: &str,
    now: i64,
    event_index: &str,
    pushes: &mut Vec<Value>,
) -> Result<bool, RuleError> {
    let listed = shop
        .get("recycleGoods")
        .and_then(Value::as_array)
        .is_some_and(|goods| {
            goods.iter().any(|good| {
                good.get("index").and_then(Value::as_str) == Some(inst_id)
                    && good.get("count").and_then(Value::as_i64) == Some(1)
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
        let detail = pkg
            .record(RLV2_TABLE, RLV2_DETAILS, "rogue_6")
            .ok_or_else(|| RuleError::internal("黑流树海主题缺失"))?;
        let seq = event_index
            .strip_prefix("e_")
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| RuleError::internal("商店事件缺少 index"))?;
        refresh_rl06_shelf(state, pkg, current, &detail, shop, now, seq)?;
    }
    Ok(true)
}

/// 基于当前 cursor 节点重建同 index 的 ShopContent（用于 direct refresh / r2 DICE 后换货）。
pub(super) fn rebuild_shop_for_event(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    theme: &str,
    detail: &Record<'_>,
    current: &Value,
    event_index: i64,
    generation: i64,
) -> Option<Value> {
    let player = current.get("player")?;
    let zone = player
        .get("cursor")
        .and_then(|cursor| cursor.get("zone"))
        .and_then(Value::as_i64)?;
    let (_, node) = cursor_node(current)?;
    let pool_config = active_pool_config(state, theme).ok().flatten();
    let reward_keys = state
        .get(&["rlv2", "outer", theme, "bank", "reward"])
        .and_then(|value| {
            value
                .as_object()
                .map(|rewards| rewards.keys().cloned().collect::<Vec<_>>())
        })
        .unwrap_or_default();
    let mut shop = build_shop_content(
        state,
        detail,
        pkg,
        current,
        theme,
        zone,
        &node,
        &reward_keys,
        now,
        event_index,
        generation,
        pool_config.as_ref(),
    );
    if theme == "rogue_3" {
        configure_sami_shop(state, detail, current, &mut shop, now, event_index, generation);
        super::sami_totem::discount_shop(&mut shop, &node);
    }
    shop["refreshCnt"] = json!(0);
    shop["showRefresh"] = json!(true);
    Some(shop)
}

/// `/rlv2/shopAction` 的统一语义：buy[] → recycle[] → leave。
///
/// 2.7.71 客户端用本入口；2.7.91 的 `buyGoods/leaveShop` 由 shard 适配到同一规则。
/// 返回 false 表示没有可消费商店或购买/回收全部为 no-op。
pub fn shop_action(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    buy: &[String],
    recycle: &[String],
    leave: bool,
) -> Result<bool, RuleError> {
    shop_action_with_pushes(state, pkg, now, buy, recycle, leave).map(|(changed, _)| changed)
}

pub fn shop_action_with_pushes(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    buy: &[String],
    recycle: &[String],
    leave: bool,
) -> Result<(bool, Vec<Value>), RuleError> {
    if !matches!(current_theme(state).as_deref(), Some(super::sarkaz_mechanics::THEME | "rogue_5" | "rogue_6")) {
        return apply_shop_action(state, pkg, now, buy, recycle, leave);
    }
    // 一次结账可能修改收集、奖励和探索计数，所有动作成功后才发布。
    let mut candidate = state.fork();
    let outcome = apply_shop_action(&mut candidate, pkg, now, buy, recycle, leave)?;
    if outcome.0 {
        super::jiyuan_progress::update_challenge(&mut candidate, pkg)?;
        *state = candidate;
    }
    Ok(outcome)
}

fn apply_shop_action(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    buy: &[String],
    recycle: &[String],
    leave: bool,
) -> Result<(bool, Vec<Value>), RuleError> {
    let Some(theme) = current_theme(state) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(mut player) = current.get("player").cloned() else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let pending = player
        .get("pending")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    if pending_has_battle(pending) {
        return Ok((false, Vec::new()));
    }
    let Some(shop_position) = find_shop_event(pending) else {
        return Ok((false, Vec::new()));
    };
    let rl06_node_type = if theme == "rogue_6" {
        let node_type = cursor_node(&current)
            .and_then(|(_, node)| node["type"].as_i64())
            .unwrap_or(0);
        if shop_position != 0
            || !(is_rl06_merchant(node_type) || node_type == super::mercenary::NODE)
        {
            return Ok((false, Vec::new()));
        }
        node_type
    } else {
        0
    };
    let event_index = pending[shop_position]
        .get("index")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if event_index.is_empty() {
        return Err(RuleError::bad_request("商店事件缺少 index"));
    }
    let Some(mut shop) = shop_content(&pending[shop_position]) else {
        return Err(RuleError::bad_request("商店事件内容缺失"));
    };
    if theme == "rogue_2" {
        if let Some(goods) = shop["goods"].as_array_mut() {
            sync_caerula_gold_prices(pkg, &current, goods);
        }
    }
    let employ = rl06_node_type == super::mercenary::NODE;
    let sky_shop = theme == "rogue_5"
        && cursor_node_with_index(&current).is_some_and(|(zone, node, ..)| {
            super::jiyuan_mechanics::is_sky_shop(&current, &zone, &node)
        });

    let inventory_before = current.get("inventory").cloned();
    let buff_before = current.get("buff").cloned();
    let module_before = current.get("module").cloned();
    let troop_before = current.get("troop").cloned();
    let map_before = current.get("map").cloned();
    let mut bought = 0;
    let mut sold = 0;
    let mut ticket_indexes = Vec::new();
    let mut pushes = Vec::new();
    for select in buy {
        let purchased = if employ {
            hire_shop_good(state, pkg, &detail, &mut player, &mut current, &mut shop, select)?
        } else {
            buy_shop_good(
                state,
                pkg,
                &theme,
                &detail,
                now,
                &mut player,
                &mut current,
                &mut shop,
                select,
                sky_shop,
                &mut ticket_indexes,
                &mut pushes,
            )?
        };
        if purchased {
            bought += 1;
            if theme == "rogue_1" {
                super::phantom_battle::shop_purchase(
                    state, pkg, &detail, &mut current, &mut player, &mut shop, &event_index, now,
                )?;
            }
        } else if theme == super::sarkaz_mechanics::THEME {
            return Err(RuleError::bad_request("当前无法购买所选商品"));
        }
    }
    let can_recycle = theme != "rogue_6" || rl06_can_recycle(state, rl06_node_type);
    for recycle_index in recycle.iter().filter(|_| can_recycle) {
        let recycled = if theme == "rogue_6" {
            recycle_rl06_scrap(
                state,
                pkg,
                &mut current,
                &mut player,
                &mut shop,
                recycle_index,
                now,
                &event_index,
                &mut pushes,
            )?
        } else if theme == super::sarkaz_mechanics::THEME {
            recycle_sarkaz_fragment(&mut current, &mut player, &mut shop, recycle_index)?;
            true
        } else {
            false
        };
        if recycled {
            sold += 1;
        }
    }
    if bought == 0 && sold == 0 && !leave {
        return Ok((false, Vec::new()));
    }
    if theme == super::sarkaz_mechanics::THEME {
        sync_sarkaz_recycle(&mut shop, &current, &detail);
    }
    // 先完成商品附带的招募，再从商店推进地图。
    let leave = leave
        && !player["pending"].as_array().is_some_and(|pending| pending_has_copper(pending))
        && !(matches!(theme.as_str(), "rogue_1" | "rogue_6")
            && (!ticket_indexes.is_empty()
                || player["pending"]
                    .as_array()
                    .is_some_and(|events| find_shop_event(events) != Some(0))));
    if theme == "rogue_6" && !employ {
        sync_rl06_merchant_shelf(pkg, &detail, &current, &mut shop);
        if can_recycle {
            sync_rl06_scrap_recycle(&mut shop, &current, &detail);
        }
    }

    if theme == "rogue_6" {
        if let Some((zone, node, ..)) = cursor_node_with_index(&current) {
            project_rl06_shelf(&mut current, &zone, &node, &shop);
            if leave {
                crate::ext::ext_set(
                    state,
                    &["rlv2", "run", "scrapShops", &zone, &node],
                    shop.clone(),
                )?;
            }
        }
    }
    if theme == "rogue_5" {
        if let Some((zone, node, ..)) = cursor_node_with_index(&current) {
            if super::jiyuan_mechanics::is_sky_shop(&current, &zone, &node) {
                super::jiyuan_mechanics::save_sky_shop(state, &zone, &node, &shop)?;
                super::jiyuan_mechanics::project_sky_shelf(&mut current, &zone, &node, &shop);
            }
        }
    }
    // 收藏品入手效果可能在 player.pending 前插招募，结账时不能用旧队列覆盖。
    let mut pending = player["pending"].as_array().cloned().unwrap_or_default();
    if let Some(event) = pending
        .iter_mut()
        .find(|event| event.get("index").and_then(Value::as_str) == Some(event_index.as_str()))
    {
        replace_shop_content(event, shop);
    }
    if leave {
        if theme == "rogue_1" {
            super::phantom_battle::leave_shop(state, &mut current, &event_index)?;
        }
        pending.retain(|event| {
            event.get("index").and_then(Value::as_str) != Some(event_index.as_str())
        });
    }
    player["pending"] = Value::Array(pending);
    player["state"] = json!(if leave { "WAIT_MOVE" } else { "PENDING" });

    let mut map_changed = false;
    if leave {
        let still_pending = player
            .get("pending")
            .and_then(Value::as_array)
            .map(|pending| !pending.is_empty())
            .unwrap_or(false);
        if !still_pending {
            let advance = advance_after_node_leave(
                state,
                pkg,
                now,
                &theme,
                &detail,
                &mut current,
                &mut player,
                &event_index,
            )?;
            map_changed = advance.map_changed;
            pushes.extend(advance.pushes);
            if advance.map_changed {
                let mut pending = player
                    .get("pending")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                pending.extend(advance.events);
                player["pending"] = Value::Array(pending);
                player["state"] = json!(advance.next_state);
            }
        }
    }

    if theme == "rogue_6" {
        if player.get("pending").and_then(Value::as_array).is_some_and(|pending| !pending.is_empty()) {
            player["state"] = json!("PENDING");
        }
        map_changed |= super::blackstream_mechanics::after_action(state, pkg, now, &mut current, &mut player, &mut pushes)?;
    }
    if current.get("buff") != buff_before.as_ref() {
        state.set_value(&["rlv2", "current", "buff"], current["buff"].clone())?;
    }
    current["player"] = player.clone();
    if matches!(theme.as_str(), super::sarkaz_mechanics::THEME | "rogue_2") && current.get("troop") != troop_before.as_ref() {
        state.set_value(&["rlv2", "current", "troop"], current["troop"].clone())?;
    }
    if theme == "rogue_2" && player["pending"].as_array().is_some_and(|events| !events.is_empty()) {
        player["state"] = json!("PENDING");
        current["player"] = player.clone();
    }
    scrap::removal_delta(state, &current)?;
    // 招募激活会重新读取 current；先保存同一笔交易里的零件箱与节点变更，避免被旧快照覆盖。
    if !ticket_indexes.is_empty() {
        state.set_value(&["rlv2", "current", "player"], player.clone())?;
        if let Some(inventory) = current.get("inventory").cloned() {
            state.set_value(&["rlv2", "current", "inventory"], inventory)?;
        }
        if current.get("module") != module_before.as_ref() {
            if let Some(module) = current.get("module").cloned() {
                state.set_value(&["rlv2", "current", "module"], module)?;
            }
        }
        if current.get("map") != map_before.as_ref() {
            if let Some(map) = current.get("map").cloned() {
                state.set_value(&["rlv2", "current", "map"], map)?;
            }
        }
        for ticket_index in ticket_indexes {
            active_recruit_ticket(state, pkg, now, &ticket_index)?;
        }
        current = state
            .get(&["rlv2", "current"])
            .ok_or_else(|| RuleError::bad_request("当前没有进行中的集成战略对局"))?;
        player = current
            .get("player")
            .cloned()
            .ok_or_else(|| RuleError::bad_request("当前没有进行中的集成战略对局"))?;
        map_changed |= current.get("map") != map_before.as_ref();
    }

    state.set_value(&["rlv2", "current", "player"], player)?;
    if employ && bought > 0 {
        state.set_value(
            &["rlv2", "current", "troop", "chars"],
            current["troop"]["chars"].take(),
        )?;
    }
    if current.get("inventory") != inventory_before.as_ref() {
        if let Some(inventory) = current.get("inventory").cloned() {
            state.set_value(&["rlv2", "current", "inventory"], inventory)?;
        }
    }
    if current.get("module") != module_before.as_ref() {
        if let Some(module) = current.get("module").cloned() {
            state.set_value(&["rlv2", "current", "module"], module)?;
        }
    }
    if map_changed || current.get("map") != map_before.as_ref() {
        if let Some(map) = current.get("map").cloned() {
            state.set_value(&["rlv2", "current", "map"], map)?;
        }
    }
    if bought > 0 && !employ {
        run_counter_add(state, &["shopBuy"], bought);
    }
    if sold > 0 {
        run_counter_add(state, &["shopSell"], sold);
    }
    Ok((true, pushes))
}

/// 2.7.91 兼容：`buyGoods {select,leave}` → 统一 shopAction。
pub fn buy_goods(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    select: &[String],
    leave: bool,
) -> Result<bool, RuleError> {
    shop_action(state, pkg, now, select, &[], leave)
}

/// `/rlv2/leaveShop`：空 request，清商店并按层末规则推进。
pub fn leave_shop(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<bool, RuleError> {
    shop_action(state, pkg, now, &[], &[], true)
}

pub(super) fn project_rl06_shelf(current: &mut Value, zone: &str, node: &str, shop: &Value) {
    let goods = shop
        .get("goods")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|good| {
            good.get("count")
                .and_then(Value::as_i64)
                .is_some_and(|count| count > 0)
        })
        .filter_map(|good| good.get("itemId").and_then(Value::as_str));
    let Some(zone_id) = current["map"]["zones"][zone]["id"].as_str() else { return };
    let path = format!("/module/gridZone/zones/{zone_id}/nodes/{node}/content");
    if let Some(content) = current.pointer_mut(&path) {
        content["shop"]["goods"] = json!(goods.collect::<Vec<_>>());
    }
}


fn rl06_refresh_base(pkg: &Package, current: &Value) -> i64 {
    RL06_REFRESH_STEP + super::blackstream_difficulty::shop_refresh_surcharge(pkg, current)
}

fn rl06_refresh_remaining(
    state: &mut PlayerState,
    current: &Value,
    shop: &Value,
    node_type: i64,
) -> Option<i64> {
    let remaining = shop["refreshCnt"]
        .as_i64()
        .filter(|count| (1..=RL06_REFRESH_LIMIT).contains(count))?;
    let pending = current.pointer("/player/pending")?.as_array()?;
    if pending_has_battle(pending) || find_shop_event(pending) != Some(0) {
        return None;
    }
    if node_type == super::mercenary::NODE
        || (is_rl06_merchant(node_type) && rl06_shop_buff_unlocked(state, "rogue_6_outbuff_10"))
    {
        Some(remaining)
    } else {
        None
    }
}

fn rl06_refresh_cost(pkg: &Package, current: &Value, node_type: i64, remaining: i64) -> i64 {
    let step = RL06_REFRESH_STEP * (RL06_REFRESH_LIMIT - remaining);
    if node_type == super::mercenary::NODE {
        super::mercenary::refresh_cost(pkg, current, RL06_REFRESH_STEP + step)
    } else {
        (rl06_refresh_base(pkg, current) + step).max(0)
    }
}

/// 刷新只更新本节点的货架，不能重开银行、回收或战斗。
pub(super) fn refresh_rl06_shelf(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    detail: &Record<'_>,
    shop: &mut Value,
    now: i64,
    seq: i64,
) -> Result<bool, RuleError> {
    let Some((zone, node, _, _, _, map_node)) = cursor_node_with_index(current) else {
        return Ok(false);
    };
    let node_type = map_node["type"].as_i64().unwrap_or(0);
    let Some(remaining) = rl06_refresh_remaining(state, current, shop, node_type) else {
        return Ok(false);
    };
    let generation = RL06_REFRESH_LIMIT - remaining + 1;
    let next_remaining = remaining - 1;
    let next_price = rl06_refresh_cost(pkg, current, node_type, next_remaining);
    if node_type == super::mercenary::NODE {
        shop["goods"] = json!(employ_goods(state, pkg, detail, current, now, seq, generation));
        shop["refreshCnt"] = json!(next_remaining);
        shop["refreshCost"] = json!(next_price);
        return Ok(true);
    }
    let mut rebuilt =
        rebuild_shop_for_event(state, pkg, now, "rogue_6", detail, current, seq, generation)
            .ok_or_else(|| RuleError::internal("无法刷新黑流树海商店"))?;
    configure_rl06_shop(
        state,
        pkg,
        current,
        detail,
        &mut rebuilt,
        &zone,
        &node,
        node_type,
        now,
        seq,
        generation,
    );
    let lost = crate::ext::ext_get_i64(state, &["rlv2", "run", "storeroomShops", &zone, &node])
        .unwrap_or(0);
    trim_storeroom_shelf(&mut rebuilt, lost.clamp(0, 3) as usize);
    shop["goods"] = rebuilt["goods"].take();
    shop["refreshCnt"] = json!(next_remaining);
    shop["refreshCost"] = json!(next_price);
    run_counter_add(state, &["shopRefresh"], 1);
    Ok(true)
}

/// `/rlv2/refreshShop`：r2 先扣骰子并生成 DICE（延迟换货），其余主题直接换货。
pub fn refresh_shop(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<bool, RuleError> {
    if current_theme(state).as_deref() != Some("rogue_6") {
        return apply_refresh_shop(state, pkg, now);
    }
    let mut candidate = state.fork();
    let changed = apply_refresh_shop(&mut candidate, pkg, now)?;
    if changed {
        *state = candidate;
    }
    Ok(changed)
}

fn apply_refresh_shop(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<bool, RuleError> {
    let Some(theme) = current_theme(state) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let pool_config = active_pool_config(state, &theme)?;
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(mut player) = current.get("player").cloned() else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let mut pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if pending_has_battle(&pending) {
        return Ok(false);
    }
    let Some(shop_position) = find_shop_event(&pending) else {
        return Ok(false);
    };
    let event_index_text = pending[shop_position]
        .get("index")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let Some(event_index) = event_index_text
        .strip_prefix("e_")
        .and_then(|value| value.parse::<i64>().ok())
    else {
        return Err(RuleError::bad_request("商店事件缺少 index"));
    };
    let Some(shop) = shop_content(&pending[shop_position]) else {
        return Err(RuleError::bad_request("商店事件内容缺失"));
    };
    if theme == "rogue_6" {
        let mut shop = shop;
        let Some((zone, node, _, _, _, map_node)) = cursor_node_with_index(&current) else {
            return Ok(false);
        };
        let node_type = map_node["type"].as_i64().unwrap_or(0);
        let Some(remaining) = rl06_refresh_remaining(state, &current, &shop, node_type) else {
            return Ok(false);
        };
        let cost = rl06_refresh_cost(pkg, &current, node_type, remaining);
        let gold = shop_gold_id(&detail, &theme);
        if !pay_shop_price(state, &mut player, &mut current, &detail, &theme, &gold, cost)
            || !refresh_rl06_shelf(state, pkg, &current, &detail, &mut shop, now, event_index)?
        {
            return Ok(false);
        }
        project_rl06_shelf(&mut current, &zone, &node, &shop);
        state.set_value(&["rlv2", "current", "module"], current["module"].take())?;
        replace_shop_content(&mut pending[shop_position], shop);
        player["pending"] = Value::Array(pending);
        state.set_value(&["rlv2", "current", "player"], player)?;
        return Ok(true);
    }
    if theme == "rogue_5" {
        if let Some((zone, node, ..)) = cursor_node_with_index(&current) {
            if super::jiyuan_mechanics::is_sky_shop(&current, &zone, &node) {
                let count = shop["refreshCnt"].as_i64().unwrap_or(0);
                let cost = shop["refreshCost"].as_i64().unwrap_or(1);
                if count <= 0 || !pay_shop_price(
                    state, &mut player, &mut current, &detail, &theme, "rogue_5_divinationkit", cost,
                ) {
                    return Ok(false);
                }
                let shop = super::jiyuan_mechanics::sky_shop_stock(
                    state, pkg, &current, &detail, &zone, &node, now, false, count - 1, cost + 1,
                )?;
                super::jiyuan_mechanics::save_sky_shop(state, &zone, &node, &shop)?;
                super::jiyuan_mechanics::project_sky_shelf(&mut current, &zone, &node, &shop);
                replace_shop_content(&mut pending[shop_position], shop);
                player["pending"] = json!(pending);
                state.set_value(&["rlv2", "current", "player"], player)?;
                state.set_value(&["rlv2", "current", "inventory"], current["inventory"].take())?;
                state.set_value(&["rlv2", "current", "module"], current["module"].take())?;
                run_counter_add(state, &["shopRefresh"], 1);
                return Ok(true);
            }
        }
    }
    if theme == "rogue_6" {
        let mut shop = shop;
        let Some((zone, node, _, _, _, map_node)) = cursor_node_with_index(&current) else {
            return Ok(false);
        };
        let node_type = map_node["type"].as_i64().unwrap_or(0);
        let Some(remaining) = rl06_refresh_remaining(state, &current, &shop, node_type) else {
            return Ok(false);
        };
        let cost = rl06_refresh_cost(pkg, &current, node_type, remaining);
        let gold = shop_gold_id(&detail, &theme);
        if !pay_shop_price(state, &mut player, &mut current, &detail, &theme, &gold, cost)
            || !refresh_rl06_shelf(state, pkg, &current, &detail, &mut shop, now, event_index)?
        {
            return Ok(false);
        }
        project_rl06_shelf(&mut current, &zone, &node, &shop);
        state.set_value(&["rlv2", "current", "module"], current["module"].take())?;
        replace_shop_content(&mut pending[shop_position], shop);
        player["pending"] = Value::Array(pending);
        state.set_value(&["rlv2", "current", "player"], player)?;
        return Ok(true);
    }
    let refresh_cnt = shop.get("refreshCnt").and_then(Value::as_i64).unwrap_or(0);
    if refresh_cnt <= 0
        || (theme == super::sarkaz_mechanics::THEME && !sarkaz_shop_upgrade(&current, "node_update_6"))
    {
        return Ok(false);
    }
    let method = shop
        .get("refreshMethod")
        .and_then(Value::as_str)
        .unwrap_or("direct");
    let inventory_before = current.get("inventory").cloned();
    let module_before = current.get("module").cloned();

    if method == "dice" {
        let dice_count = current
            .get("module")
            .and_then(|module| module.get("dice"))
            .and_then(|dice| dice.get("count"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if dice_count <= 0 {
            return Ok(false);
        }
        let module = current
            .get_mut("module")
            .ok_or_else(|| RuleError::bad_request("骰子模块缺失"))?;
        module["dice"]["count"] = json!(dice_count - 1);
        super::caerula_combat::on_spend_dice(pkg, &mut current, 1);
        let san = current["module"]
            .get("san")
            .and_then(|san| san.get("sanity"))
            .and_then(Value::as_i64)
            .unwrap_or(100);
        super::caerula_modes::progress(pkg, &current, &mut player, "ITEM_COST", "DICE_POINT", 1);
        super::caerula_commission::spent_dice(&mut player, 1);
        let base =
            sancheck_group(pkg, &theme, san).unwrap_or_else(|| "rogue_2_dicegroup_1".to_string());
        let mode = current
            .get("game")
            .and_then(|game| game.get("mode"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        let group = if mode == "CHALLENGE" {
            challenge_group(&current, &base).unwrap_or(base)
        } else {
            base
        };
        let seq = next_event_index(state)?;
        let dice_event = json!({
            "index": format!("e_{seq}"),
            "type": "DICE",
            "content": dice_event_content(
                pkg,
                &theme,
                now,
                seq,
                &current,
                &detail,
                &group,
                false,
                0,
                Vec::new(),
                pool_config.as_ref(),
            ),
        });
        pending.insert(0, dice_event);
        set_event_seq(state, seq + 1)?;
        player["pending"] = Value::Array(pending);
        player["state"] = json!("PENDING");
        current["player"] = player.clone();
        // 延迟换货标记只存在 dnExt，不污染客户端 current。
        crate::ext::ext_set(
            state,
            &["rlv2", "shopRefresh"],
            json!({ "event": event_index_text, "generation": 1 }),
        )?;
        state.set_value(&["rlv2", "current", "player"], player)?;
        if current.get("module") != module_before.as_ref() {
            if let Some(module) = current.get("module").cloned() {
                state.set_value(&["rlv2", "current", "module"], module)?;
            }
        }
        super::common::run_counter_add(state, &["shopRefresh"], 1);
        return Ok(true);
    }

    // direct：r3/r4 抓包刷新不扣 gold；其他主题若有 shopRefreshCostId，按 1 次消耗。
    let cost_id = detail
        .table("GameConst")
        .and_then(|consts| consts.str("shopRefreshCostId"))
        .unwrap_or_default()
        .to_string();
    if !cost_id.is_empty()
        && !pay_shop_price(state, &mut player, &mut current, &detail, &theme, &cost_id, 1)
    {
        return Ok(false);
    }
    let Some(mut rebuilt) =
        rebuild_shop_for_event(state, pkg, now, &theme, &detail, &current, event_index, 1)
    else {
        return Ok(false);
    };
    if theme == super::sarkaz_mechanics::THEME {
        if shop["bank"].is_object() {
            rebuilt["bank"] = shop["bank"].clone();
            rebuilt["bank"]["withdrawLimit"] =
                json!(super::trader::sarkaz_withdraw_limit(&detail, &current));
        }
        rebuilt["recycleCount"] = shop["recycleCount"].clone();
        sync_sarkaz_recycle(&mut rebuilt, &current, &detail);
    }
    if let Some(event) = pending
        .iter_mut()
        .find(|event| event.get("index").and_then(Value::as_str) == Some(event_index_text.as_str()))
    {
        replace_shop_content(event, rebuilt);
    }
    player["pending"] = Value::Array(pending);
    player["state"] = json!("PENDING");
    current["player"] = player.clone();
    state.set_value(&["rlv2", "current", "player"], player)?;
    if current.get("inventory") != inventory_before.as_ref() {
        if let Some(inventory) = current.get("inventory").cloned() {
            state.set_value(&["rlv2", "current", "inventory"], inventory)?;
        }
    }
    super::common::run_counter_add(state, &["shopRefresh"], 1);
    Ok(true)
}

/// `/rlv2/shopBattleStart`：把当前商店切成战后洗劫状态，并在队首排入
/// `BATTLE { state: 0, addExcludeList }`。
///
/// 官服样本要求从 cursor 所在商店节点读取关卡；没有 stage 时保持 no-op，
/// 不在规则层猜关卡。所有校验完成前不得修改 eventSeq、pending 或 dnExt。
pub fn shop_battle_start(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<bool, RuleError> {
    let _ = pkg;
    let Some(theme) = current_theme(state) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Ok(false);
    };
    let Some(mut player) = current.get("player").cloned() else {
        return Ok(false);
    };
    if player.get("state").and_then(Value::as_str) != Some("PENDING") {
        return Ok(false);
    }
    let mut pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if pending_has_battle(&pending) || pending_has_copper(&pending) {
        return Ok(false);
    }
    let Some(shop_position) = pending
        .iter()
        .position(|event| event.get("type").and_then(Value::as_str) == Some("BATTLE_SHOP"))
    else {
        return Ok(false);
    };
    if theme == "rogue_6" && shop_position != 0 {
        return Ok(false);
    }
    let Some(mut shop) = shop_content(&pending[shop_position]) else {
        return Ok(false);
    };
    if shop.get("canBattle").and_then(Value::as_bool) != Some(true) {
        return Ok(false);
    }
    let Some(goods) = shop.get("goods").and_then(Value::as_array) else {
        return Ok(false);
    };
    let mut add_exclude_list = Vec::with_capacity(goods.len());
    for good in goods {
        let Some(item_id) = good.get("itemId").and_then(Value::as_str) else {
            return Ok(false);
        };
        add_exclude_list.push(item_id.to_string());
    }
    let Some((_zone_key, node_index, zone, x, y, node)) = cursor_node_with_index(&current) else {
        return Ok(false);
    };
    let Some(stage) = node
        .get("stage")
        .and_then(Value::as_str)
        .filter(|stage| !stage.is_empty())
        .map(str::to_string)
    else {
        return Ok(false);
    };
    let node_type = node.get("type").and_then(Value::as_i64).unwrap_or(0);
    if node_type != EV_BATTLE_SHOP && node_type != EV_SHOP {
        return Ok(false);
    }

    let event_index = next_event_index(state)?;
    let battle_id = battle_id_for(now, &theme, zone, x, y);
    if let Some(goods) = shop.get_mut("goods").and_then(Value::as_array_mut) {
        for good in goods {
            good["priceCount"] = json!(0);
            good["_retainDiscount"] = json!(0);
            good["displayPriceChg"] = json!(false);
        }
    }
    shop["canBattle"] = json!(false);
    shop["hasBoss"] = json!(false);
    shop["refreshCnt"] = json!(0);
    shop["showRefresh"] = json!(true);
    if let Some(bank) = shop.get_mut("bank").and_then(Value::as_object_mut) {
        bank.insert("open".into(), json!(false));
        bank.insert("canPut".into(), json!(false));
    }
    replace_shop_content(&mut pending[shop_position], shop);
    pending.insert(
        0,
        json!({
            "index": format!("e_{event_index}"),
            "type": "BATTLE",
            "content": { "battle": {
                "state": 0,
                "addExcludeList": add_exclude_list,
            } }
        }),
    );
    player["pending"] = Value::Array(pending);
    current["player"] = player.clone();
    state.set_value(&["rlv2", "current", "player"], player)?;
    crate::ext::ext_set(
        state,
        &["rlv2", "battle"],
        json!({
            "battleId": battle_id,
            "stage": stage,
            "zone": zone,
            "position": { "x": x, "y": y },
            "node": node_index,
            "ts": now,
        }),
    )?;
    Ok(true)
}
/// r2 每件商品的折扣 rd（抓包 r2 141 条：rd=1 111 条、0.4 14 条、1.5 13 条；
/// 0 只出现在全零清空/免费特殊快照，不参与生成）。
fn r2_price_ratio(rng: &mut SeededRng) -> f64 {
    let x = rng.next_f64();
    if x < 0.101 {
        0.4
    } else if x < 0.195 {
        1.5
    } else {
        1.0
    }
}

/// 往商店商品表里按类别随机取一件（池空时跳过）。
fn take_shop_item(
    draw: &impl Fn(&str) -> Vec<String>,
    kind: &str,
    price: i64,
    rng: &mut SeededRng,
    out: &mut Vec<(String, i64)>,
    pool_config: Option<&RunPoolConfig>,
) {
    let pool = draw(kind);
    if pool.is_empty() {
        return;
    }
    let Some(index) = pool_index(rng, &pool, pool_config, item_pool_kind(kind)) else {
        return;
    };
    out.push((pool[index].clone(), price));
}
