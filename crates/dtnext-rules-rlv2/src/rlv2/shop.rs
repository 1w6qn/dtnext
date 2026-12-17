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

pub(super) enum ShopRound {
    Direct(i64),
    Dice(i64),
}

/// 萨卡兹、界园的月队和深入探索，以及黑流树海的实践者列表不继承投资权益。
/// 只限制当前商店，不清除常规行动已获得的奖励或余额。
pub(super) fn investment_suspended(theme: &str, current: &Value) -> bool {
    matches!(
        (theme, current["game"]["mode"].as_str()),
        ("rogue_4" | "rogue_5", Some("MONTH_TEAM" | "CHALLENGE"))
            | ("rogue_6", Some("MONTH_TEAM"))
    )
}

/// 基础货架参照抓包估算，投资和成长额外货位独立追加。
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
    round: ShopRound,
    pool_config: Option<&RunPoolConfig>,
) -> Value {
    let (refresh_generation, high_roll) = match round {
        ShopRound::Direct(n) => (n, false),
        ShopRound::Dice(roll) => (1, roll >= 7),
    };
    let investigation = theme == "rogue_3" && current["game"]["mode"] == "CHALLENGE";
    let investment = !investigation && !investment_suspended(theme, current)
        && (theme != "rogue_2" || !matches!(current["game"]["mode"].as_str(), Some("MONTH_TEAM" | "CHALLENGE")));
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
    // r3 = 惊讶协同/第六层/商店异变，r4 = zone_6_shop；r2 不按店半价，由每件的 rd 决定；
    // r1 没有抓包，沿用旧口径（default_shop 半价）并标 WEAK。
    let theme_no = theme_number(theme);
    let half = match theme_no {
        2 | 6 => false,
        3 => zone == 6 || super::sami_totem::has_effect(node, "node_effect_G_E2_a")
            || super::sami_story::portal_variation(current, &zone.to_string()) == Some("variation_shop"),
        4 => id == "zone_6_shop",
        _ => id == "default_shop",
    };
    let mut rng = SeededRng::new(seed(
        now,
        theme,
        &format!("shop|{zone}|{event_index}|{refresh_generation}"),
    ));
    let locked = if !investigation && matches!(theme_no, 1 | 3..=5) {
        let archive = state.get(&["rlv2", "outer", theme, "collect", "relic"]).unwrap_or_default();
        dtnext_data::record::key_values(detail.list("Items"))
            .filter(|(id, item)| {
                if theme_no == 1 {
                    return !super::phantom_battle::relic_unlocked(
                        archive[*id]["state"].as_i64(), item.str("UnlockCondDesc"),
                    ) || !(2..=4).contains(&item.i64("Rarity").unwrap_or(0));
                }
                item.i64("Type") == Some(9)
                    && super::sarkaz_mechanics::relic_upgrade(id).is_none()
                    && item.str("UnlockCondDesc").is_some_and(|desc| !desc.trim().is_empty())
                    && archive[*id]["state"].as_i64().unwrap_or(0) < 1
            })
            .map(|(id, _)| id)
            .collect::<std::collections::BTreeSet<_>>()
    } else {
        Default::default()
    };
    // 低点只局部换货，先排除旧货架（含售罄商品），避免抽到原物或货位互换。
    let previous = if theme_no == 2 && matches!(round, ShopRound::Dice(roll) if roll < 5) {
        let event = format!("e_{event_index}");
        current["player"]["pending"].as_array().into_iter().flatten()
            .find(|entry| entry["index"].as_str() == Some(event.as_str()))
            .and_then(shop_content)
    } else {
        None
    };
    let available = |id: &str| !previous.as_ref().is_some_and(|shop| {
        shop["goods"].as_array().into_iter().flatten().any(|good| good["itemId"] == id)
    });
    let fixed_candle = theme_no == 5 && zone == 1 && node.is_object();
    let discs: Vec<_> = if fixed_candle {
        (1..=8).map(|n| format!("rogue_5_relic_legacy_{n}")).collect()
    } else {
        Vec::new()
    };
    let relic_pool = match theme_no {
        2 => super::caerula_archive::pool(state, detail, current, "relic")
            .into_iter().filter(|id| available(id)).collect(),
        4 | 6 => Vec::new(),
        _ => item_pool(detail, theme, "relic").into_iter()
            .filter(|id| !locked.contains(id.as_str())
                && !(fixed_candle && (id == "rogue_5_relic_legacy_151" || discs.contains(id)))
                && !super::blackstream_mechanics::has_relic(current, id))
            .collect(),
    };
    let draw = |kind: &str| {
        if kind == "relic" {
            return relic_pool.clone();
        }
        if kind == "ticket" && theme_no == 5 {
            return super::jiyuan_mechanics::profession_tickets(detail);
        }
        item_pool(detail, theme, kind).into_iter().filter(|id| available(id)).collect()
    };
    let mut specs: Vec<(String, i64)> = Vec::new();
    let sarkaz = theme == super::sarkaz_mechanics::THEME;
    let preferred = if theme_no == 5 && node.is_object() {
        jiyuan_shop_tickets(pkg, current, detail)
    } else {
        Vec::new()
    };
    let preferred_slot = (!preferred.is_empty() && rng_chance(&mut rng, 0.5))
        .then(|| pool_index(&mut rng, &preferred, pool_config, PoolKind::ItemTicket)).flatten();
    if let Some(index) = preferred_slot {
        specs.push((preferred[index].clone(), 4));
    } else if zone == 1 && (matches!(theme_no, 1 | 3) || (theme_no == 2 && !high_roll)) {
        let tickets: Vec<_> = ["pioneer", "caster", "medic"].into_iter()
            .map(|job| format!("{theme}_recruit_ticket_{job}")).filter(|id| available(id)).collect();
        if let Some(index) = pool_index(&mut rng, &tickets, pool_config, PoolKind::ItemTicket) {
            specs.push((tickets[index].clone(), 4));
        }
    } else {
        take_shop_item(&draw, "ticket", 4, &mut rng, &mut specs, pool_config);
    }
    // 高点优先补两个稀有以上货位。若配置禁用了全部贵重候选，退回普通池。
    let premium = if high_roll {
        let ids: Vec<_> = relic_pool.iter().filter(|id| {
            scrap::row(detail, "Items", id).and_then(|row| row.i64("Rarity")).is_some_and(|r| r >= 3)
        }).cloned().collect();
        pool_pick_indices(&mut rng, &ids, 2, pool_config, PoolKind::ItemRelic)
            .into_iter().map(|i| ids[i].clone()).collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    if theme_no != 6 && !sarkaz {
        if let Some(id) = premium.first() {
            specs.push((id.clone(), 12));
        } else {
            take_shop_item(&draw, "relic", 8, &mut rng, &mut specs, pool_config);
        }
    }
    take_shop_item(&draw, "tool", 8, &mut rng, &mut specs, pool_config);
    if theme_no != 6 && !sarkaz {
        if let Some(id) = premium.get(1) {
            specs.push((id.clone(), 12));
        } else {
            take_shop_item(&draw, "relic", 8, &mut rng, &mut specs, pool_config);
        }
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
    // 深埋迷境有独立区域键，即使由初霜湖泽进入也出售维护装置。
    if theme_no == 3 && (zone != 1 || investigation) {
        take_shop_item(&draw, "vision", 12, &mut rng, &mut specs, pool_config);
    }
    if theme_no == 3 && half && !investigation {
        take_shop_item(&draw, "totem", 8, &mut rng, &mut specs, pool_config);
    }
    if sarkaz {
        if let Some((id, price)) = super::sarkaz_weights::shop_fragment(pkg, &mut rng) {
            specs.push((id.to_owned(), price));
        }
    }
    // 按店型估算基础货位，额外货位在补齐前计入目标；黑流用独立货架追加。
    let extra_slots = match theme_no {
        1 => ["bank_reward_1", "bank_reward_5"].into_iter().filter(|id| has(id)).count(),
        6 => 0,
        _ => ["bank_reward_3", "bank_reward_5"].into_iter().filter(|id| has(id)).count(),
    };
    let bonus = match theme_no {
        3 => !investigation && super::sami_progress::difficulty_active(pkg, state, &current["game"], 2),
        4 => super::sarkaz_mechanics::development_unlocked(state, "rogue_4_difficulty_2"),
        5 => super::development::jiyuan_difficulty_active(pkg, state, current, 2),
        _ => false,
    };
    let rare_refresh = sarkaz && refresh_generation > 0 && sarkaz_shop_upgrade(current, "temp_update_4");
    let sale_refresh = sarkaz && refresh_generation > 0 && sarkaz_shop_upgrade(current, "temp_update_5");
    let target_goods = extra_slots + 2 * usize::from(bonus) + match theme_no {
        3 if investigation => 7,
        3 if half => 9,
        3 => 6 + rng_below(&mut rng, 2),
        4 if id == "zone_1_shop" => 9,
        4 => 10,
        _ => specs.len(),
    };
    while specs.len() < target_goods {
        let count = specs.len();
        if sarkaz {
            let mut rarity = super::sarkaz_weights::shop_relic_tier(&mut rng);
            if rare_refresh {
                rarity = rarity.max(super::sarkaz_weights::shop_relic_tier(&mut rng));
            }
            for tier in [rarity, 2, 3, 4] {
                let candidates = super::sarkaz_mechanics::relic_candidates(pkg, current, tier..=tier).unwrap_or_default();
                let available: Vec<_> = candidates.into_iter()
                    .filter(|id| !locked.contains(*id) && specs.iter().all(|(selected, _)| selected != id))
                    .map(str::to_owned)
                    .collect();
                if let Some(i) = pool_index(&mut rng, &available, pool_config, PoolKind::ItemRelic) {
                    specs.push((available[i].clone(), tier * 4));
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
    if theme_no == 5 {
        super::jiyuan_mechanics::upgrade_shop_relics(
            pkg, detail, current, &mut specs, &relic_pool, pool_config, &mut rng,
        );
    }
    if theme == "rogue_5" && (1..=8).contains(&zone) {
        if fixed_candle {
            let candidates: Vec<_> = discs.into_iter()
                .filter(|id| !locked.contains(id.as_str())
                    && !super::blackstream_mechanics::has_relic(current, id)
                    && scrap::row(detail, "Items", id).is_some())
                .collect();
            if let Some(i) = pool_index(&mut rng, &candidates, pool_config, PoolKind::ItemRelic) {
                let disc = (candidates[i].clone(), 8);
                if let Some(slot) = specs.iter_mut().find(|(id, _)| id.starts_with("rogue_5_relic_")) {
                    *slot = disc;
                } else {
                    specs.push(disc);
                }
            }
        }
        if zone > 1 && node.is_object() && refresh_generation == 0
            && super::jiyuan_mechanics::offer_whistle(state, current)
        {
            specs.push((super::jiyuan_mechanics::WHISTLE.into(), 16));
        }
        if fixed_candle && !super::blackstream_mechanics::has_relic(current, "rogue_5_relic_legacy_151") {
            specs.push(("rogue_5_relic_legacy_151".into(), 8));
        }
        if let Some(coin) = super::jiyuan_copper::stock_coin(detail, now, &format!("shop-copper|{zone}|{event_index}|{refresh_generation}"), false) {
            specs.push(coin);
        }
    }
    let sale_slot = (sale_refresh && !half && !specs.is_empty()).then(|| rng_below(&mut rng, specs.len()));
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
            let base = match theme_no {
                2 | 3 | 5 if item_id.contains("_relic_") || item_id.contains("_totem_") => {
                    scrap::row(detail, "Items", &item_id).and_then(|row| row.i64("Rarity"))
                        .filter(|r| (2..=4).contains(r)).map_or(*cost, |r| 4 * r)
                }
                2 | 3 if item_id.contains("_recruit_ticket_double_") => 5,
                4 if item_id == "rogue_4_recruit_ticket_temp_6" => 8,
                _ => *cost,
            };
            let sale = sale_slot == Some(index);
            let ratio: f64 = if half { 0.5 } else { 1.0 };
            let price = if sarkaz {
                sarkaz_price(pkg, detail, current, &item_id, base, half || sale)
            } else {
                (base as f64 * ratio).ceil() as i64
            };
            let display = price != base;
            let retain = if sale || (half && !matches!(theme_no, 3 | 4)) { json!(0.5) } else { json!(1) };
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
    if theme_no == 5 && node.is_object() {
        super::jiyuan_mechanics::discount_shop(pkg, detail, current, &mut goods, &mut rng);
    }
    if theme_no == 2 {
        let mut slots: Vec<_> = (0..goods.len()).collect();
        for (reward, ratio) in [("bank_reward_3", 1.5), ("bank_reward_5", 2.0)] {
            if has(reward) && !slots.is_empty() {
                let index = slots.swap_remove(rng_below(&mut rng, slots.len()));
                goods[index]["_retainDiscount"] = json!(ratio);
            }
        }
        sync_caerula_gold_prices(pkg, current, &mut goods);
    }
    // 首笔投资发生在解锁任何银行奖励之前，傀影首次开通另行判定。
    let mode = current["game"]["mode"].as_str();
    let open = theme_no != 1 && investment && mode != Some("MONTH_TEAM")
        && (!sarkaz || mode == Some("NORMAL"));
    let bank_max = detail.table("GameConst").and_then(|row| row.i64("BankMaxGold"))
        .filter(|value| *value > 0).unwrap_or(999);
    let can_put = open && state.get_i64(&["rlv2", "outer", theme, "bank", "current"]).unwrap_or(0) < bank_max;
    let can_withdraw = open && has("bank_reward_1");
    let can_battle = theme_no != 1 && has("bank_reward_2");
    let refresh_count = match theme_no {
        2 => 1,
        3 => i64::from(investigation || super::sami_progress::unlocked(state, 19)),
        4 => i64::from(sarkaz_shop_upgrade(current, "node_update_6")),
        5 => super::jiyuan_mechanics::shop_refresh_limit(state, false),
        _ => 0,
    };
    let withdraw_method = if theme_no == 2 { "exchange" } else { "fee_add" };
    let refresh_method = if theme_no == 2 { "dice" } else { "direct" };
    let mut bank = json!({
        "open": open,
        "canPut": can_put,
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
        "refreshCnt": refresh_count,
        "showRefresh": refresh_count > 0,
        "withdrawMethod": withdraw_method,
        "refreshMethod": refresh_method,
        "_done": false,
    });
    if theme_no == 3 {
        configure_sami_shop(state, detail, current, &mut shop, now, event_index, refresh_generation);
        if let Some(goods) = shop["goods"].as_array_mut() {
            apply_sami_hammer(pkg, detail, current, goods);
        }
    }
    if theme_no == 5 {
        shop["refreshCost"] = json!(super::jiyuan_mechanics::shop_refresh_cost(current, refresh_count));
    }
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
        good["displayPriceChg"] = json!(retained != 1.0);
    }
}

// 低点只换两个货位，保留其余商品的售罄状态和原折扣。
pub(super) fn apply_caerula_roll(
    state: &mut PlayerState, pkg: &Package, current: &Value, previous: &Value,
    rebuilt: &mut Value, roll: i64, now: i64, event: &str,
) {
    let Some(goods) = rebuilt["goods"].as_array_mut() else { return };
    let mut rng = SeededRng::new(seed(now, "rogue_2", &format!("shop-roll|{event}")));
    let mut changed: Vec<_> = (0..goods.len()).collect();
    if roll < 5 {
        let Some(old) = previous["goods"].as_array() else { return };
        let mut merged = old.clone();
        // 招募券变体转换后仍可能与旧货架重复。候选与货位分别抽取，避免短货架漏换。
        let mut slots: Vec<_> = (0..old.len()).collect();
        let mut picked = Vec::new();
        while picked.len() < 2 && !changed.is_empty() && !slots.is_empty() {
            let i = changed.swap_remove(rng_below(&mut rng, changed.len()));
            if old.iter().chain(&merged).any(|good| good["itemId"] == goods[i]["itemId"]) {
                continue;
            }
            let slot = slots.swap_remove(rng_below(&mut rng, slots.len()));
            goods[i]["_retainDiscount"] = old[slot]["_retainDiscount"].clone();
            goods[i]["index"] = old[slot]["index"].clone();
            merged[slot] = goods[i].take();
            picked.push(slot);
        }
        *goods = merged;
        changed = picked;
    }
    let unlocked = super::caerula_progress::run_development(state);
    let discount = [("rogue_2_outbuff_54", 0.4), ("rogue_2_outbuff_12", 0.6), ("rogue_2_outbuff_9", 0.8)]
        .into_iter().find(|(id, _)| buff_unlocked(unlocked.as_ref(), id));
    let mut offers = Vec::new();
    if roll >= 7 {
        let mut candidates: Vec<_> = changed.iter().copied().filter(|&i| {
            goods[i]["origCost"].as_i64().unwrap_or(0) >= 12
                && goods[i]["itemId"].as_str().is_some_and(|id| id.starts_with("rogue_2_relic_"))
        }).collect();
        for _ in 0..2.min(candidates.len()) {
            offers.push(candidates.swap_remove(rng_below(&mut rng, candidates.len())));
        }
    }
    for i in changed {
        let ratio = if offers.contains(&i) {
            discount.map_or(0.8, |(_, rate)| rate)
        } else if let Some((_, rate)) = discount.filter(|_| rng_chance(&mut rng, 14.0 / 141.0)) {
            rate
        } else {
            continue;
        };
        let retained = goods[i]["_retainDiscount"].as_f64().unwrap_or(1.0);
        goods[i]["_retainDiscount"] = json!(retained * ratio);
    }
    sync_caerula_gold_prices(pkg, current, goods);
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
    }).min_by_key(|good| good["origCost"].as_i64().unwrap_or_default());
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

const SAMI_HAMMER: &str = "rogue_3_relic_legacy_58";

// 只在生成货架、当场购入铁锤时调用一次，保留坍缩和密文的价格效果。
fn apply_sami_hammer(pkg: &Package, detail: &Record<'_>, current: &Value, goods: &mut [Value]) {
    if !super::blackstream_mechanics::has_relic(current, SAMI_HAMMER) {
        return;
    }
    let effects = relic_buffs(pkg, "rogue_3", SAMI_HAMMER).unwrap_or_default();
    for good in goods {
        if good["priceId"] != "rogue_3_gold" || good["count"].as_i64().unwrap_or(0) <= 0 {
            continue;
        }
        let Some(price) = good["priceCount"].as_i64().filter(|n| *n > 0) else { continue };
        let Some(rarity) = good["itemId"].as_str()
            .and_then(|id| scrap::row(detail, "Items", id))
            .and_then(|row| row.i64("Rarity"))
            .and_then(|value| pkg.enum_name("enum__Torappu_RoguelikeGameItemRarity", value))
        else { continue };
        if let Some(up) = effects.iter().find(|buff| {
            buff.key == "shop_discount_rarity" && buff.text("id").as_deref() == Some("rogue_3_gold")
                && buff.text("rarity").as_deref() == Some(rarity)
        }).and_then(|buff| buff.num("up")) {
            let discounted = ((1.0 + up) * price as f64).ceil() as i64;
            good["priceCount"] = json!(discounted.max(1));
            good["displayPriceChg"] = json!(good["priceCount"] != good["origCost"]);
        }
    }
}

// 前四组有对应的协议券，岁影回音的其余组合回退到分队减免希望的职业。
fn jiyuan_shop_tickets(pkg: &Package, current: &Value, detail: &Record<'_>) -> Vec<String> {
    let mut tickets = std::collections::BTreeSet::new();
    for row in current["inventory"]["relic"].as_object().into_iter().flat_map(|rows| rows.values()) {
        let Some(id) = row["id"].as_str().filter(|_| row["used"] != true) else { continue };
        let Some(buffs) = relic_buffs(pkg, "rogue_5", id) else { continue };
        let Some(ticket) = buffs.iter().filter(|buff| buff.key == "change_shop_slot_pool")
            .find_map(|buff| {
                let mapping = buff.text("mapping")?;
                let (slot, pool) = mapping.split_once(':')?;
                if !matches!(slot, "pool_recruit_2" | "pool_shop_upgrade") {
                    return None;
                }
                let group = pool.strip_prefix("pool_recruit_double_")?;
                Some(format!("rogue_5_recruit_ticket_double_{group}"))
            }) else { continue };
        if scrap::row(detail, "RecruitTickets", &ticket).is_some() {
            tickets.insert(ticket);
            continue;
        }
        for jobs in buffs.iter().filter(|buff| buff.key == "recruit_cost").filter_map(|buff| buff.text("profession")) {
            for job in jobs.split(',') {
                let ticket = format!("rogue_5_recruit_ticket_{}", job.trim().to_ascii_lowercase());
                if scrap::row(detail, "RecruitTickets", &ticket).is_some() {
                    tickets.insert(ticket);
                }
            }
        }
    }
    tickets.into_iter().collect()
}

fn configure_sami_shop(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    shop: &mut Value,
    now: i64,
    event_index: i64,
    generation: i64,
) {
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
    let rewards = (!investment_suspended("rogue_6", current))
        .then(|| state.get(&["rlv2", "outer", "rogue_6", "bank", "reward"]))
        .flatten();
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

pub fn repair_rl06_shop_prices(pkg: &Package, current: &mut Value) {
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
    if map_node["type"] != RL06_SCRAP_SHOP && shop["hasBoss"] == false {
        return;
    }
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
        if matches!(theme, "rogue_1" | "rogue_4" | "rogue_5" | "rogue_6") {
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
    pkg: &crate::Context<'_>,
    theme: &str,
    detail: &Record<'_>,
    now: i64,
    player: &mut Value,
    current: &mut Value,
    shop: &mut Value,
    select: &str,
    sky_shop: bool,
    event_index: &str,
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
            |base| sarkaz_price(pkg, detail, current, &item_id, base, half || good["_retainDiscount"] == 0.5),
        )
    } else {
        good.get("priceCount").and_then(Value::as_i64).unwrap_or(0)
    };
    if !pay_shop_price(state, player, current, detail, theme, &price_id, price_count) {
        return Ok(false);
    }
    if theme == super::sarkaz_mechanics::THEME {
        super::sarkaz_relics::trade_rewards(state, pkg, detail, current, player, true, now)?;
    } else if theme == "rogue_3" {
        super::sami_exchange::grant_trade_hope(pkg, current, player, "gift_on_buy");
    } else if theme == "rogue_5" {
        super::jiyuan_mechanics::trade_hope(pkg, current, player, "gift_on_buy");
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
    } else if kind == "EXPLORE_TOOL" {
        add_explore_tool(current, &item_id, 1, now);
        count_exploration_item(state, theme, 1);
    } else if kind == "FRAGMENT" && theme == super::sarkaz_mechanics::THEME {
        super::sarkaz_mechanics::add_fragment(state, pkg, current, &item_id, now)?;
    } else {
        let item = json!({ "id": item_id, "type": "ITEM", "count": 1 });
        pushes.extend(grant_reward_item(state, pkg, theme, detail, player, current, &item, now)?);
        if theme == "rogue_5" && !sky_shop && item_id == super::jiyuan_mechanics::WHISTLE {
            crate::ext::ext_set(state, &["rlv2", "run", "whistleShop"], json!(event_index))?;
        }
    }
    if theme == super::sarkaz_mechanics::THEME {
        for good in goods.iter_mut().filter(|good| {
            good["priceId"] == "rogue_4_gold" && good["_retainDiscount"].as_f64() != Some(0.0)
        }) {
            if let (Some(id), Some(base)) = (good["itemId"].as_str(), good["origCost"].as_i64()) {
                let price = sarkaz_price(pkg, detail, current, id, base, half || good["_retainDiscount"] == 0.5);
                good["priceCount"] = json!(price);
                good["displayPriceChg"] = json!(price != base);
            }
        }
    } else if theme == "rogue_2" && item_id == CAERULA_DISCOUNT_RELIC {
        sync_caerula_gold_prices(pkg, current, goods);
    } else if theme == "rogue_3" && item_id == SAMI_HAMMER {
        apply_sami_hammer(pkg, detail, current, goods);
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
    pkg: &crate::Context<'_>,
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
    round: ShopRound,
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
        round,
        pool_config.as_ref(),
    );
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
    pkg: &crate::Context<'_>,
    now: i64,
    buy: &[String],
    recycle: &[String],
    leave: bool,
) -> Result<bool, RuleError> {
    shop_action_with_pushes(state, pkg, now, buy, recycle, leave).map(|(changed, _)| changed)
}

pub fn shop_action_with_pushes(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    buy: &[String],
    recycle: &[String],
    leave: bool,
) -> Result<(bool, Vec<Value>), RuleError> {
    // 一次结账可能修改收集、奖励和探索计数，所有动作成功后才发布。
    let mut candidate = state.fork();
    let outcome = apply_shop_action(&mut candidate, pkg, now, buy, recycle, leave)?;
    if outcome.0 {
        super::sami_modes::refresh_investigation_tasks(&mut candidate, pkg)?;
        super::jiyuan_progress::update_challenge(&mut candidate, pkg)?;
        *state = candidate;
    }
    Ok(outcome)
}

fn apply_shop_action(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    buy: &[String],
    recycle: &[String],
    leave: bool,
) -> Result<(bool, Vec<Value>), RuleError> {
    let theme = common::require_theme(state)?;
    let detail = common::theme_detail(pkg, &theme)?;
    let mut current = common::require_current(state)?;
    let mut player = common::player_from_current(&current)?;
    let pending = player
        .get("pending")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    if pending_has_battle(pending) {
        return Ok((false, Vec::new()));
    }
    let Some(shop_position) = find_shop_event(pending).filter(|&pos| pos == 0) else {
        return Ok((false, Vec::new()));
    };
    let rl06_node_type = if theme == "rogue_6" {
        let node_type = cursor_node(&current)
            .and_then(|(_, node)| node["type"].as_i64())
            .unwrap_or(0);
        if !(is_rl06_merchant(node_type) || node_type == super::mercenary::NODE
            || (node_type == super::event_kind::EMPTY_GLADE && pending[shop_position]["type"] == "BATTLE_SHOP"))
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
    let loot = rl06_node_type == super::event_kind::EMPTY_GLADE;
    let closed = matches!(rl06_node_type, EV_SHOP | EV_BATTLE_SHOP) && shop["hasBoss"] == false;
    if (loot && shop["hasBoss"] != false)
        || (closed && (!leave || !buy.is_empty() || !recycle.is_empty()))
    {
        return Ok((false, Vec::new()));
    }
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
                &event_index,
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
    if bought == 0 && sold == 0 && (!leave || !buy.is_empty() || !recycle.is_empty()) {
        return Ok((false, Vec::new()));
    }
    if theme == super::sarkaz_mechanics::THEME {
        sync_sarkaz_recycle(&mut shop, &current, &detail);
    }
    // 先完成商品附带的招募，再从商店推进地图。
    let leave = leave && bought == buy.len() as i64 && sold == recycle.len() as i64
        && ticket_indexes.is_empty()
        && player["pending"].as_array().is_some_and(|events| find_shop_event(events) == Some(0));
    if theme == "rogue_6" && !employ && !loot && !closed {
        sync_rl06_merchant_shelf(pkg, &detail, &current, &mut shop);
        if can_recycle {
            sync_rl06_scrap_recycle(&mut shop, &current, &detail);
        }
    }

    if theme == "rogue_6" && !loot && !closed {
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
        // 打劫后坎诺特已经离场，拾取剩余商品不能重新开启普通商店。
        if bought > 0 && (sky_shop || shop["hasBoss"] == true) {
            super::jiyuan_mechanics::on_purchase(&current, &mut shop);
        }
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
    player["state"] = json!(if pending.is_empty() { "WAIT_MOVE" } else { "PENDING" });
    player["pending"] = Value::Array(pending);

    let mut map_changed = false;
    if leave {
        let still_pending = player
            .get("pending")
            .and_then(Value::as_array)
            .map(|pending| !pending.is_empty())
            .unwrap_or(false);
        if !still_pending && theme == "rogue_5" && !sky_shop
            && crate::ext::ext_get(state, &["rlv2", "run", "whistleShop"]).as_ref().and_then(Value::as_str)
                == Some(event_index.as_str())
        {
            super::portal::enter_sky(
                state, pkg, &detail, &mut current, &mut player, super::jiyuan_mechanics::WHISTLE, now,
            )?;
            crate::ext::ext_remove(state, &["rlv2", "run", "whistleShop"])?;
            let advance = super::choice::advance_after_sky_entry(
                state, pkg, now, &detail, &mut current, &mut player, &event_index,
            )?;
            player["pending"] = Value::Array(advance.events);
            player["state"] = json!(advance.next_state);
            pushes.extend(advance.pushes);
            map_changed = advance.map_changed;
        } else if !still_pending {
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
    if theme == "rogue_3" && module_before.as_ref().map(super::exploration::vision_value)
        != current.get("module").map(super::exploration::vision_value)
    {
        super::exploration::refresh_cursor_fog(state, &mut current)?;
    }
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
    pkg: &crate::Context<'_>,
    now: i64,
    select: &[String],
    leave: bool,
) -> Result<bool, RuleError> {
    shop_action(state, pkg, now, select, &[], leave)
}

/// `/rlv2/leaveShop`：空 request，清商店并按层末规则推进。
pub fn leave_shop(state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64) -> Result<bool, RuleError> {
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
    if matches!(node_type, EV_SHOP | EV_BATTLE_SHOP) && shop["hasBoss"] == false {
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
        rebuild_shop_for_event(state, pkg, now, "rogue_6", detail, current, seq, ShopRound::Direct(generation))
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
    let theme = common::require_theme(state)?;
    let pool_config = active_pool_config(state, &theme)?;
    let detail = common::theme_detail(pkg, &theme)?;
    let mut current = common::require_current(state)?;
    let mut player = common::player_from_current(&current)?;
    let mut pending = common::pending_events(&player);
    if pending_has_battle(&pending) {
        return Ok(false);
    }
    let Some(shop_position) = find_shop_event(&pending).filter(|&pos| pos == 0) else {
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
                let Some(cost) = super::jiyuan_mechanics::refresh_quote(state, &current, &shop, true) else {
                    return Ok(false);
                };
                if !pay_shop_price(
                    state, &mut player, &mut current, &detail, &theme, "rogue_5_divinationkit", cost,
                ) {
                    return Ok(false);
                }
                let shop = super::jiyuan_mechanics::sky_shop_stock(
                    state, pkg, &current, &detail, &zone, &node, now, false, count - 1,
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
    let refresh_cnt = shop.get("refreshCnt").and_then(Value::as_i64).unwrap_or(0);
    if refresh_cnt <= 0
        || (theme == "rogue_3" && current["game"]["mode"] != "CHALLENGE" && !super::sami_progress::unlocked(state, 19))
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
        let mission_before = super::caerula_commission::resource(&player, &current);
        let module = current
            .get_mut("module")
            .ok_or_else(|| RuleError::bad_request("骰子模块缺失"))?;
        module["dice"]["count"] = json!(dice_count - 1);
        super::caerula_combat::on_spend_dice(pkg, &mut current, 1);
        super::caerula_modes::progress(pkg, &current, &mut player, "ITEM_COST", "DICE_POINT", 1);
        super::caerula_commission::resources(&mut player, &current, mission_before);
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
                "rogue_2_dicegroup_5",
                false,
                0,
                Vec::new(),
                pool_config.as_ref(),
            ),
        });
        let mut shop = shop;
        shop["refreshCnt"] = json!(refresh_cnt - 1);
        replace_shop_content(&mut pending[shop_position], shop);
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

    let (cost, generation) = if theme == "rogue_5" {
        let Some(cost) = super::jiyuan_mechanics::refresh_quote(state, &current, &shop, false) else {
            return Ok(false);
        };
        (cost, super::jiyuan_mechanics::next_shop_generation(state))
    } else {
        (1, 1)
    };
    let cost_id = detail
        .table("GameConst")
        .and_then(|consts| consts.str("ShopRefreshCostId"))
        .unwrap_or_default()
        .to_string();
    if !cost_id.is_empty()
        && !pay_shop_price(state, &mut player, &mut current, &detail, &theme, &cost_id, cost)
    {
        return Ok(false);
    }
    let Some(mut rebuilt) =
        rebuild_shop_for_event(state, pkg, now, &theme, &detail, &current, event_index, ShopRound::Direct(generation))
    else {
        return Ok(false);
    };
    if !investment_suspended(&theme, &current) {
        rebuilt["bank"] = shop["bank"].clone();
    }
    if theme == "rogue_5" {
        rebuilt["refreshCnt"] = json!(refresh_cnt - 1);
        rebuilt["showRefresh"] = json!(refresh_cnt > 1);
        rebuilt["refreshCost"] = json!(super::jiyuan_mechanics::shop_refresh_cost(&current, refresh_cnt - 1));
    }
    if theme == super::sarkaz_mechanics::THEME {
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
    let theme = common::require_theme(state)?;
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Ok(false);
    };
    let Some(mut player) = current.get("player").cloned() else {
        return Ok(false);
    };
    if player.get("state").and_then(Value::as_str) != Some("PENDING") {
        return Ok(false);
    }
    let mut pending = common::pending_events(&player);
    if pending_has_battle(&pending) || pending_has_copper(&pending) {
        return Ok(false);
    }
    let Some(shop_position) = pending
        .iter()
        .position(|event| event.get("type").and_then(Value::as_str) == Some("BATTLE_SHOP"))
    else {
        return Ok(false);
    };
    if shop_position != 0 {
        return Ok(false);
    }
    let Some(mut shop) = shop_content(&pending[shop_position]) else {
        return Ok(false);
    };
    if shop.get("canBattle").and_then(Value::as_bool) != Some(true)
        || shop["hasBoss"] == false
        || (theme == "rogue_3" && current["game"]["mode"] == "CHALLENGE")
        || investment_suspended(&theme, &current)
    {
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
    if theme == "rogue_6" {
        shop["showRefresh"] = json!(false);
        shop["recycleCount"] = json!(0);
        shop["recycleGoods"] = json!([]);
    }
    if let Some(bank) = shop.get_mut("bank").and_then(Value::as_object_mut) {
        bank.insert("open".into(), json!(false));
        bank.insert("canPut".into(), json!(false));
        bank.insert("canWithdraw".into(), json!(false));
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
/// 往商店商品表里按类别随机取一件（池空时跳过）。
fn take_shop_item(
    draw: &impl Fn(&str) -> Vec<String>,
    kind: &str,
    price: i64,
    rng: &mut SeededRng,
    out: &mut Vec<(String, i64)>,
    pool_config: Option<&RunPoolConfig>,
) {
    let mut pool = draw(kind);
    pool.retain(|id| !out.iter().any(|(selected, _)| selected == id));
    if pool.is_empty() {
        return;
    }
    let Some(index) = pool_index(rng, &pool, pool_config, item_pool_kind(kind)) else {
        return;
    };
    out.push((pool[index].clone(), price));
}
