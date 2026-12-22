use crate::rlv2::development::effects::{self as native_growth, Effect as Growth};
use dtnext_rules_core::prelude::*;
use super::rogue_6_relics as relics;
use super::*;

pub(super) const ROGUE_6_SCRAP_SHOP: i64 = 2_097_152;

pub(super) fn build_employ_shop(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    zone: i64,
    now: i64,
    event: i64,
    previous: Option<Value>,
) -> RuleResult<Value> {
    if !pkg.allows_custom_rlv2_rules() {
        if let Some(old) = previous.as_ref().filter(|s| s["goods"].is_array()) {
            return Ok(old.clone());
        }
    }
    let terms = super::mercenary::hiring_terms(pkg)?;
    let mut shop = previous.unwrap_or_else(|| {
        json!({
        "id": format!("zone_{zone}_shop"),
        "bank": {"open": false, "canPut": false, "canWithdraw": false, "withdraw": 0, "cost": 0},
        "canBattle": false, "hasBoss": false, "recycleCount": 0,
        "refreshMethod": "direct", "showRefresh": true, "refreshCnt": terms.refresh_limit,
        "refreshCost": super::mercenary::refresh_cost(pkg, current, super::mercenary::NODE, terms.refresh_step),
        "hasBuyLimit": true, "buyLimit": terms.purchase_limit,
        })
    });
    // 每次进店换名单；同一地图节点的限购与付费刷新余额保持不变。
    shop["goods"] = json!(employ_goods(state, pkg, detail, current, now, event, 0)?);
    Ok(shop)
}

fn employ_goods(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    now: i64,
    event: i64,
    generation: i64,
) -> RuleResult<Vec<Value>> {
    let gold = shop_gold_id(detail, "rogue_6");
    let discounted = native_growth::run(state, pkg, "rogue_6", Growth::DiscountEmploy) > 0;
    super::mercenary::goods(pkg, detail, current, &gold, now, event, generation, discounted)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DiceShelf { Partial(usize), Full, Premium }

pub(super) enum ShopRound {
    Direct(i64),
    Dice(DiceShelf),
}

struct MerchantDice {
    group: String,
    bands: std::collections::BTreeMap<i64, DiceShelf>,
}

fn merchant_dice(pkg: &Package) -> RuleResult<MerchantDice> {
    let rows = pkg.rogue_module("rogue_2").and_then(|m| m.table("Dice"))
        .and_then(|d| d.list("DiceEvents")).or_bad_request("水月原包缺少骰子事件")?;
    let mut group = None;
    let mut bands = std::collections::BTreeMap::new();
    for row in rows.records().filter_map(|entry| entry.table("Value"))
        .filter(|row| row.str("DiceEndingScene") == Some("诡意行商")) {
        let id = row.nonempty_str("DiceGroupId").or_bad_request("诡意行商原包骰子分组为空")?;
        RuleError::reject_if(group.replace(id).is_some_and(|old| old != id), "诡意行商原包骰子分组不唯一")?;
        let bound = row.i64("DicePointMax").filter(|n| *n > 0).or_bad_request("原包商店骰点范围无效")?;
        let text = row.str("ResultDesc").unwrap_or_default();
        let outcome = if let Some(n) = text.strip_prefix("坎诺特拿出了").and_then(|s| s.strip_suffix("件新的货物")) {
            let count = match n {
                "一" => Some(1), "二" | "两" => Some(2), "三" => Some(3), "四" => Some(4), "五" => Some(5),
                "六" => Some(6), "七" => Some(7), "八" => Some(8), "九" => Some(9), "十" => Some(10),
                _ => n.parse::<usize>().ok().filter(|v| *v > 0),
            }.or_bad_request("原包骰子文字未指定有效换货数量")?;
            DiceShelf::Partial(count)
        } else if text == "坎诺特愿意展示一批新到的货物" {
            DiceShelf::Full
        } else if text == "坎诺特愿意为你提供一点“高级货”" {
            DiceShelf::Premium
        } else {
            return Err(RuleError::bad_request("无法从原包文字确定商店骰子换货方式"));
        };
        RuleError::reject_if(bands.insert(bound, outcome).is_some(), "原包商店骰点档位不唯一")?;
    }
    let group = group.or_bad_request("原包缺少诡意行商骰子事件")?.to_owned();
    Ok(MerchantDice { group, bands })
}

pub(super) fn merchant_roll(pkg: &Package, roll: i64) -> RuleResult<DiceShelf> {
    let dice = merchant_dice(pkg)?;
    (roll > 0).then(|| dice.bands.range(roll..).next()).flatten().map(|(_, outcome)| *outcome)
        .or_bad_request("商店骰点没有对应的原包档位")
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

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ShelfRules {
    ticket_price: i64,
    relic_price: i64,
    premium_price: i64,
    rogue_3_extra_relic_price: i64,
    rogue_3_vision_price: i64,
    rogue_3_totem_price: i64,
    double_ticket_price: i64,
    rogue_4_temp_ticket_price: i64,
    rarity_price_step: i64,
    first_floor_jobs: Vec<String>,
    premium_slots: usize,
    premium_min_rarity: i64,
    normal_slots: Vec<(String, i64)>,
    rogue_4_slots: Vec<(String, i64)>,
    rogue_3_target: [usize; 2],
    rogue_3_reduced_price_target: usize,
    rogue_3_investigation_target: usize,
    rogue_4_first_target: usize,
    rogue_4_target: usize,
    rogue_4_repeat_tiers: Vec<i64>,
    rogue_4_recycles: i64,
    preferred_ticket_chance: f64,
    sale_ratio: f64,
    rogue_3_half_zone: i64,
    rogue_4_half_shop: String,
    rogue_5_disc_span: [usize; 2],
    rogue_5_candle: String,
    rogue_5_whistle_price: i64,
    rogue_5_shelf_zones: [i64; 2],
    rogue_1_bank_extra: Vec<String>,
    bank_extra_other: Vec<String>,
    rogue_2_bank_cost_multipliers: Vec<(String, f64)>,
    rogue_2_base_roll_rate: f64,
    rogue_2_refresh_relic_chance: f64,
    rogue_3_invitation_chance: f64,
    rogue_3_invitation_price: i64,
}

fn local_shelf(pkg: &Package) -> RuleResult<&'static ShelfRules> {
    if !pkg.allows_custom_rlv2_rules() {
        return Err(RuleError::bad_request("当前原包没有行商基础进货和购买定价表；已有货架保持不变"));
    }
    local_shelf_data()
}
pub(crate) fn validate_catalog() -> RuleResult {
    local_shelf_data()?;
    super::mercenary::validate_catalog()?;
    super::trader::validate_catalog()?;
    super::rogue_4_weights::validate_catalog()?;
    let support = crate::rlv2::catalog::table("openingSupport");
    RuleError::internal_if(support.as_object().is_none_or(|m| m.len() != 1)
        || support["offerCount"].as_u64().and_then(|n| usize::try_from(n).ok()).is_none_or(|n| n == 0),
        "data/rlv2.json: openingSupport.offerCount 需要为正整数")?;
    Ok(())
}

fn local_shelf_data() -> RuleResult<&'static ShelfRules> {
    static DATA: std::sync::OnceLock<RuleResult<ShelfRules>> = std::sync::OnceLock::new();
    DATA.get_or_init(|| {
        let data: ShelfRules = serde_json::from_value(crate::rlv2::catalog::table("merchantShelf").clone())
            .map_err(|e| RuleError::internal(format!("data/rlv2.json: merchantShelf: {e}")))?;
        let prices = [data.ticket_price, data.relic_price, data.premium_price, data.rogue_3_extra_relic_price,
            data.rogue_3_vision_price, data.rogue_3_totem_price, data.double_ticket_price, data.rogue_4_temp_ticket_price,
            data.rarity_price_step, data.rogue_5_whistle_price, data.rogue_3_invitation_price];
        let chances = [data.preferred_ticket_chance, data.sale_ratio, data.rogue_3_invitation_chance,
            data.rogue_2_refresh_relic_chance, data.rogue_2_base_roll_rate];
        RuleError::internal_if(prices.iter().any(|&n| n < 0) || data.rarity_price_step <= 0
            || chances.iter().any(|q| !q.is_finite() || !(0.0..=1.0).contains(q))
            || data.rogue_3_target[1].checked_sub(data.rogue_3_target[0]).and_then(|n| n.checked_add(1)).is_none()
            || data.rogue_5_disc_span[0] > data.rogue_5_disc_span[1] || data.rogue_5_shelf_zones[0] > data.rogue_5_shelf_zones[1]
            || data.normal_slots.is_empty() || data.rogue_4_slots.is_empty() || data.rogue_4_repeat_tiers.is_empty()
            || data.normal_slots.iter().chain(&data.rogue_4_slots).any(|(kind, price)| !matches!(kind.as_str(), "relic"|"tool") || *price < 0)
            || data.first_floor_jobs.is_empty()
            || data.rogue_2_bank_cost_multipliers.iter().any(|(id, q)| id.is_empty() || !q.is_finite() || *q <= 0.0),
            "data/rlv2.json: merchantShelf 的货位、价格、抽取范围或比例无效")?;
        Ok(data)
    }).as_ref().map_err(Clone::clone)
}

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
) -> RuleResult<Value> {
    if !matches!(theme, "rogue_1" | "rogue_2" | "rogue_3" | "rogue_4" | "rogue_5") {
        return Err(RuleError::bad_request("当前主题没有可生成的指定行商货架"));
    }
    let rules = local_shelf(pkg)?;
    let (refresh_generation, high_roll) = match round {
        ShopRound::Direct(n) => (n, false),
        ShopRound::Dice(result) => (1, result == DiceShelf::Premium),
    };
    let investigation = theme == "rogue_3" && current["game"]["mode"] == "CHALLENGE";
    let investment = !investigation && !investment_suspended(theme, current)
        && (theme != "rogue_2" || !matches!(current["game"]["mode"].as_str(), Some("MONTH_TEAM" | "CHALLENGE")));
    let has = |key: &str| investment && reward_keys.iter().any(|reward| reward == key);
    let attached = node.field_array("attach").is_some_and(|attach| !attach.is_empty());
    let id = if attached {
        String::from("default_shop")
    } else {
        format!("zone_{zone}_shop")
    };
    let theme_no = theme_number(theme);
    let half = match theme_no {
        2 | 6 => false,
        3 => zone == rules.rogue_3_half_zone || super::rogue_3_totem::has_effect(node, "node_effect_G_E2_a")
            || super::rogue_3_story::portal_variation(current, &zone.to_string()) == Some("variation_shop"),
        4 => id == rules.rogue_4_half_shop,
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
                    return !super::rogue_1_battle::relic_unlocked(
                        archive[*id]["state"].as_i64(), item.str("UnlockCondDesc"),
                    ) || !(2..=4).contains(&item.i64_or_zero("Rarity"));
                }
                item.i64("Type") == Some(9)
                    && super::rogue_4_mechanics::relic_upgrade(id).is_none()
                    && item.str("UnlockCondDesc").is_some_and(|desc| !desc.trim().is_empty())
                    && archive[*id]["state"].i64_or_zero() < 1
            })
            .map(|(id, _)| id)
            .collect::<std::collections::BTreeSet<_>>()
    } else {
        Default::default()
    };
    // 低点只局部换货，先排除旧货架（含售罄商品），避免抽到原物或货位互换。
    let previous = if theme_no == 2 && matches!(round, ShopRound::Dice(DiceShelf::Partial(_))) {
        let event = format!("e_{event_index}");
        current["player"]["pending"].array_items()
            .find(|entry| entry["index"].as_str() == Some(event.as_str()))
            .and_then(shop_content)
    } else {
        None
    };
    let available = |id: &str| !previous.as_ref().is_some_and(|shop| {
        shop["goods"].array_items().any(|good| good["itemId"] == id)
    });
    let fixed_candle = theme_no == 5 && zone == 1 && node.is_object();
    let discs: Vec<_> = if fixed_candle {
        dtnext_data::record::key_values(detail.list("Items")).filter_map(|(id, _)| {
            let n = id.strip_prefix("rogue_5_relic_legacy_")?.parse::<usize>().ok()?;
            (rules.rogue_5_disc_span[0]..=rules.rogue_5_disc_span[1]).contains(&n).then(|| (n, id))
        }).collect::<std::collections::BTreeMap<_, _>>().into_values().map(str::to_owned).collect()
    } else {
        Vec::new()
    };
    let relic_pool = match theme_no {
        2 => super::rogue_2_archive::pool(state, pkg, detail, current, "relic")
            .into_iter().filter(|id| available(id)).collect(),
        4 | 6 => Vec::new(),
        _ => item_pool(detail, theme, "relic").into_iter()
            .filter(|id| !locked.contains(id.as_str())
                && !(fixed_candle && (id == &rules.rogue_5_candle || discs.contains(id)))
                && !has_relic(current, id))
            .collect(),
    };
    let draw = |kind: &str| {
        if kind == "relic" {
            return relic_pool.clone();
        }
        if kind == "ticket" && theme_no == 5 {
            return recruit::profession_tickets(detail, "rogue_5");
        }
        item_pool(detail, theme, kind).into_iter().filter(|id| available(id)).collect()
    };
    let mut specs: Vec<(String, i64)> = Vec::new();
    let rogue_4 = theme == super::rogue_4_mechanics::THEME;
    let preferred = if theme_no == 5 && node.is_object() {
        rogue_5_shop_tickets(pkg, current, detail)
    } else {
        Vec::new()
    };
    let preferred_slot = (!preferred.is_empty() && rng_chance(&mut rng, rules.preferred_ticket_chance))
        .then(|| pool_index(&mut rng, &preferred, pool_config, PoolKind::ItemTicket)).flatten();
    if let Some(index) = preferred_slot {
        specs.push((preferred[index].clone(), rules.ticket_price));
    } else if zone == 1 && (matches!(theme_no, 1 | 3) || (theme_no == 2 && !high_roll)) {
        let tickets: Vec<_> = rules.first_floor_jobs.iter()
            .map(|job| format!("{theme}_recruit_ticket_{job}")).filter(|id| available(id) && detail.dict_record("RecruitTickets", id).is_some()).collect();
        if let Some(index) = pool_index(&mut rng, &tickets, pool_config, PoolKind::ItemTicket) {
            specs.push((tickets[index].clone(), rules.ticket_price));
        }
    } else {
        take_shop_item(&draw, "ticket", rules.ticket_price, &mut rng, &mut specs, pool_config);
    }
    // 高点优先补两个稀有以上货位。若配置禁用了全部贵重候选，退回普通池。
    let premium = if high_roll {
        let ids: Vec<_> = relic_pool.iter().filter(|id| {
            detail.dict_record("Items", id).and_then(|row| row.i64("Rarity")).is_some_and(|r| r >= rules.premium_min_rarity)
        }).cloned().collect();
        pool_pick_indices(&mut rng, &ids, rules.premium_slots, pool_config, PoolKind::ItemRelic)
            .into_iter().map(|i| ids[i].clone()).collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let slots = if rogue_4 { &rules.rogue_4_slots } else { &rules.normal_slots };
    let mut premium = premium.into_iter();
    for (kind, price) in slots {
        if let Some(id) = (kind == "relic").then(|| premium.next()).flatten() {
            specs.push((id, rules.premium_price));
        } else {
            take_shop_item(&draw, kind, *price, &mut rng, &mut specs, pool_config);
        }
    }
    if theme_no == 3 {
        take_shop_item(&draw, "relic", rules.rogue_3_extra_relic_price, &mut rng, &mut specs, pool_config);
    }
    // 深埋迷境有独立区域键，即使由初霜湖泽进入也出售维护装置。
    if theme_no == 3 && (zone != 1 || investigation) {
        take_shop_item(&draw, "vision", rules.rogue_3_vision_price, &mut rng, &mut specs, pool_config);
    }
    if theme_no == 3 && half && !investigation {
        take_shop_item(&draw, "totem", rules.rogue_3_totem_price, &mut rng, &mut specs, pool_config);
    }
    if rogue_4 {
        if let Some((id, price)) = super::rogue_4_weights::shop_fragment(pkg, &mut rng) {
            specs.push((id.to_owned(), price));
        }
    }
    let bank_slots = if theme_no == 1 { &rules.rogue_1_bank_extra } else { &rules.bank_extra_other };
    let extra_slots = bank_slots.iter().filter(|id| has(id)).count();
    let bonus_slots = if matches!(theme_no, 3..=6) && !investigation {
        let learned = super::development::run_nodes(state,theme);
        native_growth::linked(pkg,theme,learned.as_ref(),&current["game"],Growth::ShopSlots,None).max(0) as usize
    } else { 0 };
    let rare_refresh = rogue_4 && refresh_generation > 0 && rogue_4_shop_upgrade(current, "temp_update_4");
    let sale_refresh = rogue_4 && refresh_generation > 0 && rogue_4_shop_upgrade(current, "temp_update_5");
    let target_goods = extra_slots + bonus_slots + match theme_no {
        3 if investigation => rules.rogue_3_investigation_target,
        3 if half => rules.rogue_3_reduced_price_target,
        3 => rules.rogue_3_target[0] + rng_below(&mut rng, rules.rogue_3_target[1] - rules.rogue_3_target[0] + 1),
        4 if id == "zone_1_shop" => rules.rogue_4_first_target,
        4 => rules.rogue_4_target,
        _ => specs.len(),
    };
    while specs.len() < target_goods {
        let count = specs.len();
        if rogue_4 {
            let mut rarity = super::rogue_4_weights::shop_relic_tier(pkg, &mut rng)?;
            if rare_refresh {
                rarity = rarity.max(super::rogue_4_weights::shop_relic_tier(pkg, &mut rng)?);
            }
            for tier in std::iter::once(rarity).chain(rules.rogue_4_repeat_tiers.iter().copied()) {
                let candidates = super::rogue_4_mechanics::relic_candidates(pkg, current, tier..=tier).unwrap_or_default();
                let available: Vec<_> = candidates.into_iter()
                    .filter(|id| !locked.contains(*id) && specs.iter().all(|(selected, _)| selected != id))
                    .map(str::to_owned)
                    .collect();
                if let Some(i) = pool_index(&mut rng, &available, pool_config, PoolKind::ItemRelic) {
                    specs.push((available[i].clone(), tier * rules.rarity_price_step));
                    break;
                }
            }
        } else {
            take_shop_item(&draw, "relic", rules.relic_price, &mut rng, &mut specs, pool_config);
        }
        if specs.len() == count {
            break;
        }
    }
    if theme_no == 5 {
        super::rogue_5_mechanics::upgrade_shop_relics(
            pkg, detail, current, &mut specs, &relic_pool, pool_config, &mut rng,
        );
    }
    if theme == "rogue_5" && (rules.rogue_5_shelf_zones[0]..=rules.rogue_5_shelf_zones[1]).contains(&zone) {
        if fixed_candle {
            let candidates: Vec<_> = discs.into_iter()
                .filter(|id| !locked.contains(id.as_str())
                    && !has_relic(current, id)
                    && detail.dict_record("Items", id).is_some())
                .collect();
            if let Some(i) = pool_index(&mut rng, &candidates, pool_config, PoolKind::ItemRelic) {
                let disc = (candidates[i].clone(), rules.relic_price);
                if let Some(slot) = specs.iter_mut().find(|(id, _)| id.starts_with("rogue_5_relic_")) {
                    *slot = disc;
                } else {
                    specs.push(disc);
                }
            }
        }
        if zone > 1 && node.is_object() && refresh_generation == 0
            && detail.dict_record("Items", super::rogue_5_mechanics::WHISTLE).is_some()
            && super::rogue_5_mechanics::offer_whistle(state, current)
        {
            specs.push((super::rogue_5_mechanics::WHISTLE.into(), rules.rogue_5_whistle_price));
        }
        if fixed_candle && detail.dict_record("Items", &rules.rogue_5_candle).is_some() && !has_relic(current, &rules.rogue_5_candle) {
            specs.push((rules.rogue_5_candle.clone(), rules.relic_price));
        }
        if let Some(coin) = super::rogue_5_copper::stock_coin(detail, now, &format!("shop-copper|{zone}|{event_index}|{refresh_generation}"), false) {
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
                    detail.dict_record("Items", &item_id).and_then(|row| row.i64("Rarity"))
                        .filter(|r| (2..=4).contains(r)).map_or(*cost, |r| rules.rarity_price_step * r)
                }
                2 | 3 if item_id.contains("_recruit_ticket_double_") => rules.double_ticket_price,
                4 if item_id == "rogue_4_recruit_ticket_temp_6" => rules.rogue_4_temp_ticket_price,
                _ => *cost,
            };
            let sale = sale_slot == Some(index);
            let ratio: f64 = if half { rules.sale_ratio } else { 1.0 };
            let price = if rogue_4 {
                rogue_4_price(pkg, detail, current, &item_id, base, half || sale)
            } else {
                (base as f64 * ratio).ceil() as i64
            };
            let display = price != base;
            let retain = if sale || (half && !matches!(theme_no, 3 | 4)) { json!(rules.sale_ratio) } else { json!(1) };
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
        super::rogue_5_mechanics::discount_shop(pkg, detail, current, &mut goods, &mut rng);
    }
    if theme_no == 2 {
        let mut slots: Vec<_> = (0..goods.len()).collect();
        for (reward, ratio) in &rules.rogue_2_bank_cost_multipliers {
            if has(reward) && !slots.is_empty() {
                let index = slots.swap_remove(rng_below(&mut rng, slots.len()));
                goods[index]["_retainDiscount"] = json!(ratio);
            }
        }
        sync_rogue_2_gold_prices(pkg, current, &mut goods);
    }
    // 首笔投资发生在解锁任何银行奖励之前，傀影首次开通另行判定。
    let mode = current["game"]["mode"].as_str();
    let open = theme_no != 1 && investment && mode != Some("MONTH_TEAM")
        && (!rogue_4 || mode == Some("NORMAL"));
    let can_put = open && state.get_i64_or_zero(&["rlv2", "outer", theme, "bank", "current"])
        < super::trader::bank_capacity(detail)?;
    let can_withdraw = open && super::trader::has_bank_effect(pkg, detail, "UNLOCK_WITHDRAW", &has);
    let can_battle = theme_no != 1 && super::trader::has_bank_effect(pkg, detail, "UNLOCK_SHOP_BATTLE", &has);
    let refresh_count = match theme_no {
        2 => 1,
        3 => native_growth::run(state, pkg, "rogue_3", Growth::MerchantRefresh).max(i64::from(investigation)),
        4 => i64::from(rogue_4_shop_upgrade(current, "node_update_6")),
        5 => super::rogue_5_mechanics::shop_refresh_limit(state, pkg, false),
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
    if rogue_4 {
        bank["withdrawLimit"] = json!(super::trader::rogue_4_withdraw_limit(pkg, detail, current)?);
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
        configure_rogue_3_shop(rules, state, detail, current, &mut shop, now, event_index, refresh_generation);
        if let Some(goods) = shop["goods"].as_array_mut() {
            apply_rogue_3_hammer(pkg, detail, current, goods);
        }
    }
    if theme_no == 5 {
        super::rogue_5_mechanics::project_refresh_cost(pkg, current, &mut shop, refresh_count, false);
    }
    if rogue_4 {
        let enabled = rogue_4_shop_upgrade(current, "node_update_7");
        shop["recycleCount"] = json!(if enabled { rules.rogue_4_recycles } else { 0 });
        sync_rogue_4_recycle(&mut shop, current, detail);
    }
    Ok(shop)
}

const ROGUE_2_DISCOUNT_RELIC: &str = "rogue_2_relic_grace_49";
const ROGUE_2_REFRESH_RELIC: &str = "rogue_2_relic_grace_68";

fn sync_rogue_2_gold_prices(pkg: &Package, current: &Value, goods: &mut [Value]) {
    let active = current["inventory"]["relic"].as_object().is_some_and(|relics| {
        relics.values().any(|relic| {
            relic["id"].as_str() == Some(ROGUE_2_DISCOUNT_RELIC)
                && relic["used"].as_bool() != Some(true)
        })
    });
    let multiplier: f64 = if active {
        relic_buffs(pkg, "rogue_2", ROGUE_2_DISCOUNT_RELIC)
            .into_iter().flatten()
            .filter(|buff| buff.key == "shop_discount" && buff.text("id").as_deref() == Some("rogue_2_gold"))
            .filter_map(|buff| buff.num("up"))
            .map(|up| (1.0 + up).max(0.0))
            .product()
    } else {
        1.0
    };
    for good in goods {
        if good["priceId"].as_str() != Some("rogue_2_gold") || good["count"].i64_or_zero() <= 0 {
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
pub(super) fn apply_rogue_2_roll(
    state: &mut PlayerState, pkg: &Package, current: &Value, previous: &Value,
    rebuilt: &mut Value, result: DiceShelf, now: i64, event: &str,
) {
    let Ok(rules) = local_shelf(pkg) else { return };
    let Some(goods) = rebuilt["goods"].as_array_mut() else { return };
    let mut rng = SeededRng::new(seed(now, "rogue_2", &format!("shop-roll|{event}")));
    let mut changed: Vec<_> = (0..goods.len()).collect();
    if let DiceShelf::Partial(changed_count) = result {
        let Some(old) = previous["goods"].as_array() else { return };
        let mut merged = old.clone();
        // 招募券变体转换后仍可能与旧货架重复。候选与货位分别抽取，避免短货架漏换。
        let mut slots: Vec<_> = (0..old.len()).collect();
        let mut picked = Vec::new();
        while picked.len() < changed_count && !changed.is_empty() && !slots.is_empty() {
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
    let unlocked = super::rogue_2_progress::run_development(state);
    let percent = native_growth::amount(pkg, "rogue_2", unlocked.as_ref(), Growth::MerchantRollPrice, None);
    let discount = (percent > 0).then_some(percent as f64 / 100.0);
    let mut offers = Vec::new();
    if result == DiceShelf::Premium {
        let mut candidates: Vec<_> = changed.iter().copied().filter(|&i| {
            goods[i]["origCost"].i64_or_zero() >= rules.premium_price
                && goods[i]["itemId"].as_str().is_some_and(|id| id.starts_with("rogue_2_relic_"))
        }).collect();
        for _ in 0..rules.premium_slots.min(candidates.len()) {
            offers.push(candidates.swap_remove(rng_below(&mut rng, candidates.len())));
        }
    }
    for i in changed {
        let ratio = if offers.contains(&i) {
            discount.unwrap_or(rules.rogue_2_base_roll_rate)
        } else if let Some(rate) = discount.filter(|_| super::buffs::View::new("rogue_2")
            .with_package(pkg).with_current(current).amount("shop", "rogue_2.extraDiscountChance")
            .is_some_and(|p| rng_chance(&mut rng, p))) {
            rate
        } else {
            continue;
        };
        let retained = goods[i]["_retainDiscount"].as_f64().unwrap_or(1.0);
        goods[i]["_retainDiscount"] = json!(retained * ratio);
    }
    sync_rogue_2_gold_prices(pkg, current, goods);
}

pub(super) fn offer_rogue_2_refresh_relic(
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    shop: &mut Value,
    result: DiceShelf,
    now: i64,
    event: &str,
    pool_config: Option<&RunPoolConfig>,
) {
    let Ok(rules) = local_shelf(pkg) else { return };
    if result != DiceShelf::Premium || roguelike_item_type(pkg, detail, ROGUE_2_REFRESH_RELIC).as_deref() != Some("RELIC")
        || has_relic(current, ROGUE_2_REFRESH_RELIC)
        || pool_config.and_then(|config| config.weight(PoolKind::ItemRelic, ROGUE_2_REFRESH_RELIC)) == Some(0)
    {
        return;
    }
    let Some(goods) = shop["goods"].as_array_mut() else { return };
    if goods.iter().any(|good| good["itemId"].as_str() == Some(ROGUE_2_REFRESH_RELIC)) {
        return;
    }
    // PRTS 已确认骰点门槛，缺少官服出现率和货位样本。
    let mut rng = SeededRng::new(seed(now, "rogue_2", &format!("merchant-refresh-relic|{event}")));
    if !rng_chance(&mut rng, rules.rogue_2_refresh_relic_chance) {
        return;
    }
    let offer = goods.iter_mut().filter(|good| {
        good["itemId"].as_str().is_some_and(|id| {
            roguelike_item_type(pkg, detail, id).as_deref() == Some("RELIC")
        })
    }).min_by_key(|good| good["origCost"].i64_or_zero());
    if let Some(offer) = offer {
        offer["itemId"] = json!(ROGUE_2_REFRESH_RELIC);
        offer["origCost"] = json!(rules.premium_price);
        sync_rogue_2_gold_prices(pkg, current, goods);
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

pub(super) fn is_rogue_6_merchant(node_type: i64) -> bool {
    matches!(node_type, EV_SHOP | EV_BATTLE_SHOP | ROGUE_6_SCRAP_SHOP)
}

const ROGUE_3_HAMMER: &str = "rogue_3_relic_legacy_58";

// 只在生成货架、当场购入铁锤时调用一次，保留坍缩和密文的价格效果。
fn apply_rogue_3_hammer(pkg: &Package, detail: &Record<'_>, current: &Value, goods: &mut [Value]) {
    if !has_relic(current, ROGUE_3_HAMMER) {
        return;
    }
    let effects = relic_buffs(pkg, "rogue_3", ROGUE_3_HAMMER).unwrap_or_default();
    for good in goods {
        if good["priceId"] != "rogue_3_gold" || good["count"].i64_or_zero() <= 0 {
            continue;
        }
        let Some(price) = good["priceCount"].as_i64().filter(|n| *n > 0) else { continue };
        let Some(rarity) = good["itemId"].as_str()
            .and_then(|id| detail.dict_record("Items", id))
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
fn rogue_5_shop_tickets(pkg: &Package, current: &Value, detail: &Record<'_>) -> Vec<String> {
    let mut tickets = std::collections::BTreeSet::new();
    for row in current["inventory"]["relic"].object_values() {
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
        if detail.dict_record("RecruitTickets", &ticket).is_some() {
            tickets.insert(ticket);
            continue;
        }
        for jobs in buffs.iter().filter(|buff| buff.key == "recruit_cost").filter_map(|buff| buff.text("profession")) {
            for job in jobs.split(',') {
                let ticket = format!("rogue_5_recruit_ticket_{}", job.trim().to_ascii_lowercase());
                if detail.dict_record("RecruitTickets", &ticket).is_some() {
                    tickets.insert(ticket);
                }
            }
        }
    }
    tickets.into_iter().collect()
}

fn configure_rogue_3_shop(
    rules: &ShelfRules,
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    shop: &mut Value,
    now: i64,
    event_index: i64,
    generation: i64,
) {
    let goods = some_or!(shop["goods"].as_array_mut(), return);
    let mut rng = SeededRng::new(seed(now, "rogue_3", &format!("invite|{event_index}|{generation}")));
    if super::rogue_3_chaos::invite_available(state, detail, current, now)
        && rng_chance(&mut rng, rules.rogue_3_invitation_chance)
    {
        if let Some(good) = goods.iter_mut().rev().find(|good| {
            good["itemId"].as_str().is_some_and(|id| id.starts_with("rogue_3_relic_"))
        }) {
            good["itemId"] = json!("rogue_3_relic_boss_4a");
            good["origCost"] = json!(rules.rogue_3_invitation_price);
            good["priceCount"] = json!(rules.rogue_3_invitation_price);
            good["displayPriceChg"] = json!(false);
        }
    }
    for good in goods {
        let base = some_or!(good["origCost"].as_i64(), continue);
        let previous = good["priceCount"].as_i64().unwrap_or(base);
        let price = super::rogue_3_chaos::shop_price(current, base, previous);
        good["priceCount"] = json!(price);
        good["displayPriceChg"] = json!(price != base);
    }
}

fn rogue_6_can_recycle(state: &mut PlayerState, pkg: &Package, node_type: i64) -> bool {
    node_type == ROGUE_6_SCRAP_SHOP
        || (is_rogue_6_merchant(node_type) && native_growth::run(state, pkg, "rogue_6", Growth::SellScrap) > 0)
}

fn rogue_6_relic_available(detail: &Record<'_>, current: &Value, id: &str) -> bool {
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

fn rogue_6_gold_quote(pkg: &Package, detail: &Record<'_>, current: &Value, good: &Value) -> Option<(i64, i64)> {
    let id = good["itemId"].as_str()?;
    // A previously materialized quote may be consumed as such; SellPrice
    // describes the scrap's resale value, never the merchant's asking price.
    let base = good["origCost"].as_i64().filter(|cost| *cost >= 0)?;
    let price = if rogue_6_loot_good(good) {
        0 // 商店战清零的货架；开打至领奖结束仍由 pending 门禁保护。
    } else {
        relics::shop_price(pkg, detail, current, id, base)
    };
    Some((base, price))
}

pub(super) fn sync_rogue_6_merchant_shelf(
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

/// 既有货架可沿用，原包的回收价不能代作新货架的进货表和购买价。
pub(super) fn require_rogue_6_merchant_stock(node_type: i64) -> RuleResult {
    if is_rogue_6_merchant(node_type) {
        return Err(RuleError::bad_request("当前原包没有行商进货表和购买标价，不能新建或刷新货架；不会覆盖已有货架"));
    }
    Ok(())
}

/// 客户端用 recycleGoods[].index 反查 scrap.inventory；回收报价是实例当前估价，
/// 不能从物品 ID 合并，也不能用内容包的初始估价覆盖已经变化的 value。
pub(super) fn sync_rogue_6_scrap_recycle(shop: &mut Value, current: &Value, detail: &Record<'_>) {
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
            let price = super::rogue_6_mechanics::scrap_sale_value(current, value);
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

pub(super) fn shop_content(event: &Value) -> Option<Value> {
    let key = shop_content_key(event)?;
    event
        .get("content")
        .and_then(|content| content.get(key))
        .cloned()
}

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
        good.field_str("index")
            .map(|index| shop_index(index) == Some(wanted))
            .unwrap_or(true)
    }) {
        return Some(wanted);
    }
    goods
        .iter()
        .position(|good| good.field_str("index") == Some(select))
}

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
        let property = some_or!(player.get_mut("property").and_then(Value::as_object_mut), return false);
        let gold = property.field_i64("gold").unwrap_or(0);
        if gold < price_count {
            return false;
        }
        property.insert("gold".into(), json!(gold - price_count));
        if theme == "rogue_2" {
            super::rogue_2_commission::gold_spent(player, price_count);
            super::rogue_2_archive::shop_spend(state, price_count);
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
        let current_hp = hp.field_i64("current").unwrap_or(0);
        // HP 商店不能把当前生命扣到 0；余额不足同样静默 no-op。
        if current_hp <= price_count {
            return false;
        }
        hp.insert("current".into(), json!(current_hp - price_count));
        if theme == "rogue_5" {
            run_counter_add(state, &["hpSpent"], price_count);
        } else if theme == "rogue_2" {
            super::rogue_2_archive::lose_hp(state, price_count);
        }
        return true;
    }

    let inv = some_or!(current.get_mut("inventory"), return false);
    let consumable = some_or!(inv.get_mut("consumable").and_then(Value::as_object_mut), return false);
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
) -> RuleResult<bool> {
    let half = shop["id"] == "zone_6_shop";
    let goods = some_or!(shop.get_mut("goods").and_then(Value::as_array_mut), return Ok(false));
    let position = if sky_shop {
        // 易与下发字符串货位（如 g_final），客户端原样回传。只认当前货架的唯一原值。
        let mut matches = goods.iter().enumerate().filter(|(_, good)| {
            !select.is_empty() && good.field_str("index") == Some(select)
        });
        matches.next().and_then(|(position, _)| matches.next().is_none().then_some(position))
    } else {
        good_position(goods, select)
    };
    let position = some_or!(position, return Ok(false));
    let good = &goods[position];
    let count = good.field_i64("count").unwrap_or(0);
    if count <= 0 {
        return Ok(false);
    }
    let item_id = good.field_str("itemId")
        .unwrap_or_default()
        .to_string();
    let price_id = good.field_str("priceId")
        .unwrap_or_default()
        .to_string();
    if item_id.is_empty() {
        return Ok(false);
    }
    let kind = roguelike_item_type(pkg, detail, &item_id).unwrap_or_else(|| "NONE".into());
    let price_count = if theme == "rogue_6" {
        if matches!(kind.as_str(), "RELIC" | "LEGACY") && !rogue_6_relic_available(detail, current, &item_id) {
            return Ok(false);
        }
        if price_id != shop_gold_id(detail, theme) {
            return Ok(false);
        }
        let (_, price) = rogue_6_gold_quote(pkg, detail, current, good)
            .or_bad_request("该货位没有已确定的基础报价，当前原包也没有购买标价")?;
        price
    } else if theme == super::rogue_4_mechanics::THEME && price_id == "rogue_4_gold"
        && good["_retainDiscount"].as_f64() != Some(0.0)
    {
        good["origCost"].as_i64().map_or_else(
            || good["priceCount"].i64_or_zero(),
            |base| rogue_4_price(pkg, detail, current, &item_id, base, half || good["_retainDiscount"] == 0.5),
        )
    } else {
        good.field_i64("priceCount").unwrap_or(0)
    };
    if !pay_shop_price(state, player, current, detail, theme, &price_id, price_count) {
        return Ok(false);
    }
    if theme == super::rogue_4_mechanics::THEME {
        super::rogue_4_relics::trade_rewards(state, pkg, detail, current, player, true, now)?;
    } else if theme == "rogue_3" {
        super::rogue_3_exchange::grant_trade_hope(pkg, current, player, "gift_on_buy");
    } else if theme == "rogue_5" {
        super::rogue_5_mechanics::trade_hope(pkg, current, player, "gift_on_buy");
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
        let index = add_recruit_ticket_entry(current, &item_id, now, super::recruit::TicketSource::Shop)?;
        ticket_indexes.push(index);
    } else if kind == "EXPLORE_TOOL" {
        add_explore_tool(current, &item_id, 1, now);
        count_exploration_item(state, theme, 1);
    } else if kind == "FRAGMENT" && theme == super::rogue_4_mechanics::THEME {
        super::rogue_4_mechanics::add_fragment(state, pkg, current, &item_id, now)?;
    } else {
        let item = json!({ "id": item_id, "type": "ITEM", "count": 1 });
        pushes.extend(RunRewards::new(pkg, theme, detail, now).item(state, player, current, &item)?);
        if theme == "rogue_5" && !sky_shop && item_id == super::rogue_5_mechanics::WHISTLE {
            crate::ext::ext_set(state, &["rlv2", "run", "whistleShop"], json!(event_index))?;
        }
    }
    if theme == super::rogue_4_mechanics::THEME {
        for good in goods.iter_mut().filter(|good| {
            good["priceId"] == "rogue_4_gold" && good["_retainDiscount"].as_f64() != Some(0.0)
        }) {
            if let (Some(id), Some(base)) = (good["itemId"].as_str(), good["origCost"].as_i64()) {
                let price = rogue_4_price(pkg, detail, current, id, base, half || good["_retainDiscount"] == 0.5);
                good["priceCount"] = json!(price);
                good["displayPriceChg"] = json!(price != base);
            }
        }
    } else if theme == "rogue_2" && item_id == ROGUE_2_DISCOUNT_RELIC {
        sync_rogue_2_gold_prices(pkg, current, goods);
    } else if theme == "rogue_3" && item_id == ROGUE_3_HAMMER {
        apply_rogue_3_hammer(pkg, detail, current, goods);
    }
    Ok(true)
}

fn rogue_4_price(
    pkg: &Package, detail: &Record<'_>, current: &Value, id: &str, base: i64, half: bool,
) -> i64 {
    let ratio = if half { 0.5 } else { 1.0 };
    (base as f64 * ratio * super::rogue_4_era::shop_multiplier(current)
        * super::rogue_4_relics::shop_multiplier(pkg, detail, current, id)).ceil() as i64
}

fn hire_shop_good(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    player: &mut Value,
    current: &mut Value,
    shop: &mut Value,
    select: &str,
) -> RuleResult<bool> {
    let remaining = shop["buyLimit"].i64_or_zero();
    if remaining <= 0 {
        return Ok(false);
    }
    let goods = some_or!(shop["goods"].as_array_mut(), return Ok(false));
    let position = some_or!(good_position(goods, select), return Ok(false));
    let good = &mut goods[position];
    let id = some_or!(good["itemId"].as_str(), return Ok(false));
    let cost = some_or!(good["priceCount"].as_i64().filter(|cost| *cost >= 0), return Ok(false));
    let gold = shop_gold_id(detail, "rogue_6");
    if good["count"].as_i64() != Some(1)
        || good["priceId"].as_str() != Some(&gold)
        || super::mercenary::in_troop(current, id, false)
    {
        return Ok(false);
    }
    let chars = current["troop"]["chars"].as_object().or_internal("对局编队缺失")?;
    let inst = super::recruit::next_troop_inst(state, chars)?;
    let mut character = super::mercenary::character(pkg, id, inst).or_internal("佣兵养成数据缺失")?;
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

fn rogue_4_shop_upgrade(current: &Value, id: &str) -> bool {
    current["game"]["mode"].as_str() == Some("NORMAL")
        && super::rogue_4_upgrade::unlocked(current, "BATTLE_SHOP", id)
}

fn rogue_4_recycle_price(weight: i64) -> i64 {
    if weight >= 4 { 2 } else { 1 }
}

fn sync_rogue_4_recycle(shop: &mut Value, current: &Value, detail: &Record<'_>) {
    let enabled = rogue_4_shop_upgrade(current, "node_update_7");
    let remaining = shop["recycleCount"].i64_or_zero().clamp(0, 5);
    let remaining = if enabled { remaining } else { 0 };
    shop["recycleCount"] = json!(remaining);

    let gold = shop_gold_id(detail, super::rogue_4_mechanics::THEME);
    let mut slots: Vec<_> = current["module"]["fragment"]["fragments"].as_object()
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
            let price = rogue_4_recycle_price(weight);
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

fn recycle_rogue_4_fragment(
    current: &mut Value,
    player: &mut Value,
    shop: &mut Value,
    index: &str,
) -> RuleResult {
    let remaining = shop["recycleCount"].i64_or_zero().clamp(0, 5);
    RuleError::reject_if(remaining == 0 || !rogue_4_shop_upgrade(current, "node_update_7"), "本商店当前不能回购思绪")?;
    let fragment = current
        .pointer_mut("/module/fragment/fragments")
        .and_then(Value::as_object_mut)
        .and_then(|fragments| fragments.get_mut(index))
        .filter(|fragment| fragment["used"].as_bool() != Some(true))
        .or_bad_request("没有这缕可回购的思绪")?;
    let weight = fragment["weight"].as_i64().or_bad_request("思绪负荷缺失")?;
    let gold = player["property"]["gold"].as_i64().or_bad_request("源石锭余额缺失")?;

    player["property"]["gold"] = json!(gold.saturating_add(rogue_4_recycle_price(weight)));
    fragment["used"] = json!(true);
    super::rogue_4_mechanics::update_weight(current);
    shop["recycleCount"] = json!(remaining - 1);
    Ok(())
}

fn recycle_rogue_6_scrap(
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

pub(super) fn rebuild_shop_for_event(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    theme: &str,
    detail: &Record<'_>,
    current: &Value,
    event_index: i64,
    round: ShopRound,
    pool_config: Option<&RunPoolConfig>,
) -> RuleResult<Option<Value>> {
    let Some(CursorNode { zone, node, .. }) = cursor_node(current) else {
        return Ok(None);
    };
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
        node,
        &reward_keys,
        now,
        event_index,
        round,
        pool_config,
    )?;
    shop["refreshCnt"] = json!(0);
    shop["showRefresh"] = json!(true);
    Ok(Some(shop))
}

/// 2.7.91 将 2.7.71 的 shopAction 拆为 buyGoods 和 leaveShop。
pub fn shop_action(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    buy: &[String],
    recycle: &[String],
    leave: bool,
) -> RuleResult<bool> {
    shop_action_with_pushes(state, pkg, now, buy, recycle, leave).map(|(changed, _)| changed)
}

pub fn shop_action_with_pushes(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    buy: &[String],
    recycle: &[String],
    leave: bool,
) -> RuleResult<(bool, Vec<Value>)> {
    // 一次结账可能修改收集、奖励和探索计数，所有动作成功后才发布。
    let mut candidate = state.fork();
    let outcome = apply_shop_action(&mut candidate, pkg, now, buy, recycle, leave)?;
    if outcome.0 {
        super::rogue_3_modes::refresh_investigation_tasks(&mut candidate, pkg)?;
        super::rogue_5_progress::update_challenge(&mut candidate, pkg)?;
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
) -> RuleResult<(bool, Vec<Value>)> {
    let theme = common::require_theme(state)?;
    let detail = common::theme_detail(pkg, &theme)?;
    let mut current = common::require_current(state)?;
    let mut player = common::player_from_current(&current)?;
    let pending = player.field_array("pending")
        .map(Vec::as_slice)
        .unwrap_or_default();
    if pending_has_battle(pending) {
        return Ok((false, Vec::new()));
    }
    let shop_position = some_or!(find_shop_event(pending).filter(|&pos| pos == 0), return Ok((false, Vec::new())));
    let rogue_6_node_type = if theme == "rogue_6" {
        let node_type = cursor_node(&current)
            .and_then(|cursor| cursor.node["type"].as_i64())
            .unwrap_or(0);
        if !(is_rogue_6_merchant(node_type) || node_type == super::mercenary::NODE
            || (node_type == super::event_kind::EMPTY_GLADE && pending[shop_position]["type"] == "BATTLE_SHOP"))
        {
            return Ok((false, Vec::new()));
        }
        node_type
    } else {
        0
    };
    let event_index = pending[shop_position].field_str("index")
        .unwrap_or_default()
        .to_string();
    RuleError::reject_if(event_index.is_empty(), "商店事件缺少 index")?;
    let mut shop = shop_content(&pending[shop_position]).or_bad_request("商店事件内容缺失")?;
    if theme == "rogue_2" {
        if let Some(goods) = shop["goods"].as_array_mut() {
            sync_rogue_2_gold_prices(pkg, &current, goods);
        }
    }
    let employ = rogue_6_node_type == super::mercenary::NODE;
    let loot = rogue_6_node_type == super::event_kind::EMPTY_GLADE;
    let closed = matches!(rogue_6_node_type, EV_SHOP | EV_BATTLE_SHOP) && shop["hasBoss"] == false;
    if (loot && shop["hasBoss"] != false)
        || (closed && (!leave || !buy.is_empty() || !recycle.is_empty()))
    {
        return Ok((false, Vec::new()));
    }
    let sky_shop = theme == "rogue_5"
        && cursor_node(&current).is_some_and(|CursorNode { zone_key: zone, index: node, .. }| {
            super::rogue_5_mechanics::is_sky_shop(&current, &zone, &node)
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
                super::rogue_1_battle::shop_purchase(
                    state, pkg, &detail, &mut current, &mut player, &mut shop, &event_index, now,
                )?;
            }
        } else if theme == super::rogue_4_mechanics::THEME {
            return Err(RuleError::bad_request("当前无法购买所选商品"));
        }
    }
    let can_recycle = theme != "rogue_6" || rogue_6_can_recycle(state, pkg, rogue_6_node_type);
    for recycle_index in recycle.iter().filter(|_| can_recycle) {
        let recycled = if theme == "rogue_6" {
            recycle_rogue_6_scrap(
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
        } else if theme == super::rogue_4_mechanics::THEME {
            recycle_rogue_4_fragment(&mut current, &mut player, &mut shop, recycle_index)?;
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
    if theme == super::rogue_4_mechanics::THEME {
        sync_rogue_4_recycle(&mut shop, &current, &detail);
    }
    // 先完成商品附带的招募，再从商店推进地图。
    let leave = leave && bought == buy.len() as i64 && sold == recycle.len() as i64
        && ticket_indexes.is_empty()
        && player["pending"].as_array().is_some_and(|events| find_shop_event(events) == Some(0));
    if theme == "rogue_6" && !employ && !loot && !closed {
        sync_rogue_6_merchant_shelf(pkg, &detail, &current, &mut shop);
        if can_recycle {
            sync_rogue_6_scrap_recycle(&mut shop, &current, &detail);
        }
    }

    if theme == "rogue_6" && !loot && !closed {
        if let Some(CursorNode { zone_key: zone, index: node, .. }) = cursor_node(&current) {
            project_rogue_6_shelf(&mut current, &zone, &node, &shop);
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
            super::rogue_5_mechanics::on_purchase(&current, &mut shop);
        }
        if let Some(CursorNode { zone_key: zone, index: node, .. }) = cursor_node(&current) {
            if super::rogue_5_mechanics::is_sky_shop(&current, &zone, &node) {
                super::rogue_5_mechanics::save_sky_shop(state, &zone, &node, &shop)?;
                super::rogue_5_mechanics::project_sky_shelf(&mut current, &zone, &node, &shop);
            }
        }
    }
    // 收藏品入手效果可能在 player.pending 前插招募，结账时不能用旧队列覆盖。
    let mut pending = player["pending"].as_array().cloned().unwrap_or_default();
    if let Some(event) = pending
        .iter_mut()
        .find(|event| event.field_str("index") == Some(event_index.as_str()))
    {
        replace_shop_content(event, shop);
    }
    if leave {
        if theme == "rogue_1" {
            super::rogue_1_battle::leave_shop(state, &mut current, &event_index)?;
        }
        pending.retain(|event| {
            event.field_str("index") != Some(event_index.as_str())
        });
    }
    player["state"] = json!(if pending.is_empty() { "WAIT_MOVE" } else { "PENDING" });
    player["pending"] = Value::Array(pending);

    let mut map_changed = false;
    if leave {
        let still_pending = player.field_array("pending").is_some_and(|pending| !pending.is_empty());
        if !still_pending && theme == "rogue_5" && !sky_shop
            && crate::ext::ext_get(state, &["rlv2", "run", "whistleShop"]).as_ref().and_then(Value::as_str)
                == Some(event_index.as_str())
        {
            super::portal::enter_sky(
                state, pkg, &detail, &mut current, &mut player, super::rogue_5_mechanics::WHISTLE, now,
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
            map_changed = advance_after_node_leave(
                state, pkg, now, &theme, &detail, &mut current, &mut player, &event_index,
            )?.apply_transition(&mut player, &mut pushes);
        }
    }

    if theme == "rogue_6" {
        if player.field_array("pending").is_some_and(|pending| !pending.is_empty()) {
            player["state"] = json!("PENDING");
        }
        map_changed |= super::rogue_6_mechanics::after_action(state, pkg, now, &mut current, &mut player, &mut pushes)?;
    }
    if current.get("buff") != buff_before.as_ref() {
        state.save_part("buff", &current["buff"])?;
    }
    current["player"] = player.clone();
    if theme == "rogue_3" && module_before.as_ref().map(super::exploration::vision_value)
        != current.get("module").map(super::exploration::vision_value)
    {
        super::exploration::refresh_cursor_fog(state, &mut current)?;
    }
    if matches!(theme.as_str(), super::rogue_4_mechanics::THEME | "rogue_2") && current.get("troop") != troop_before.as_ref() {
        state.save_part("troop", &current["troop"])?;
    }
    if theme == "rogue_2" && player["pending"].as_array().is_some_and(|events| !events.is_empty()) {
        player["state"] = json!("PENDING");
        current["player"] = player.clone();
    }
    scrap::removal_delta(state, &current)?;
    // 招募激活会重新读取 current；先保存同一笔交易里的零件箱与节点变更，避免被旧快照覆盖。
    if !ticket_indexes.is_empty() {
        state.save_part("player", &player)?;
        state.save_present(&current, &["inventory"])?;
        state.save_changed(&current, "module", &module_before)?;
        state.save_changed(&current, "map", &map_before)?;
        for ticket_index in ticket_indexes {
            active_recruit_ticket(state, pkg, now, &ticket_index)?;
        }
        current = common::require_current(state)?;
        player = common::player_from_current(&current)?;
        map_changed |= current.get("map") != map_before.as_ref();
    }

    state.save_part("player", player)?;
    if employ && bought > 0 {
        state.set_value(
            &["rlv2", "current", "troop", "chars"],
            current["troop"]["chars"].take(),
        )?;
    }
    state.save_changed(&current, "inventory", &inventory_before)?;
    state.save_changed(&current, "module", &module_before)?;
    if map_changed || current.get("map") != map_before.as_ref() {
        state.save_present(&current, &["map"])?;
    }
    if bought > 0 && !employ {
        run_counter_add(state, &["shopBuy"], bought);
    }
    if sold > 0 {
        run_counter_add(state, &["shopSell"], sold);
    }
    Ok((true, pushes))
}

pub fn buy_goods(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    select: &[String],
    leave: bool,
) -> RuleResult<bool> {
    shop_action(state, pkg, now, select, &[], leave)
}

pub fn leave_shop(state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64) -> RuleResult<bool> {
    shop_action(state, pkg, now, &[], &[], true)
}

pub(super) fn project_rogue_6_shelf(current: &mut Value, zone: &str, node: &str, shop: &Value) {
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

fn rogue_6_refresh_remaining(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    shop: &Value,
    node_type: i64,
) -> Option<i64> {
    let limit = super::mercenary::hiring_terms(pkg).ok()?.refresh_limit;
    let remaining = shop["refreshCnt"].as_i64().filter(|count| (1..=limit).contains(count))?;
    let pending = current.pointer("/player/pending")?.as_array()?;
    if pending_has_battle(pending) || find_shop_event(pending) != Some(0) {
        return None;
    }
    if matches!(node_type, EV_SHOP | EV_BATTLE_SHOP) && shop["hasBoss"] == false {
        return None;
    }
    if node_type == super::mercenary::NODE
        || (is_rogue_6_merchant(node_type) && native_growth::run(state, pkg, "rogue_6", Growth::MerchantRefresh) > 0)
    {
        Some(remaining)
    } else {
        None
    }
}

fn rogue_6_refresh_cost(pkg: &Package, current: &Value, node_type: i64, remaining: i64) -> RuleResult<i64> {
    let terms = super::mercenary::hiring_terms(pkg)?;
    let base = terms.refresh_step * (terms.refresh_limit - remaining + 1);
    Ok(super::mercenary::refresh_cost(pkg, current, node_type, base))
}

/// 刷新只更新本节点的货架，不能重开银行、回收或战斗。
pub(super) fn refresh_rogue_6_shelf(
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
    let remaining = some_or!(rogue_6_refresh_remaining(state, pkg, current, shop, node_type), return Ok(false));
    require_rogue_6_merchant_stock(node_type)?;
    if node_type != super::mercenary::NODE { return Ok(false); }
    let generation = super::mercenary::hiring_terms(pkg)?.refresh_limit - remaining + 1;
    let next_remaining = remaining - 1;
    let next_price = rogue_6_refresh_cost(pkg, current, node_type, next_remaining)?;
    shop["goods"] = json!(employ_goods(state, pkg, detail, current, now, seq, generation)?);
    shop["refreshCnt"] = json!(next_remaining);
    shop["refreshCost"] = json!(next_price);
    Ok(true)
}

/// `/rlv2/refreshShop`：r2 先扣骰子并生成 DICE（延迟换货），其余主题直接换货。
pub fn refresh_shop(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<bool> {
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

fn apply_refresh_shop(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<bool> {
    let theme = common::require_theme(state)?;
    let detail = common::theme_detail(pkg, &theme)?;
    let mut current = common::require_current(state)?;
    let mut player = common::player_from_current(&current)?;
    let mut pending = common::pending_events(&player);
    if pending_has_battle(&pending) {
        return Ok(false);
    }
    let shop_position = some_or!(find_shop_event(&pending).filter(|&pos| pos == 0), return Ok(false));
    let event_index_text = pending[shop_position].field_str("index")
        .unwrap_or_default()
        .to_string();
    let event_index = event_index_text
        .strip_prefix("e_")
        .and_then(|value| value.parse::<i64>().ok()).or_bad_request("商店事件缺少 index")?;
    let shop = shop_content(&pending[shop_position]).or_bad_request("商店事件内容缺失")?;
    if theme == "rogue_6" {
        let mut shop = shop;
        let Some(CursorNode { zone_key: zone, index: node, node: map_node, .. }) = cursor_node(&current) else {
            return Ok(false);
        };
        let node_type = map_node["type"].i64_or_zero();
        if node_type == super::mercenary::NODE { super::mercenary::hiring_terms(pkg)?; }
        let remaining = some_or!(rogue_6_refresh_remaining(state, pkg, &current, &shop, node_type), return Ok(false));
        require_rogue_6_merchant_stock(node_type)?;
        let cost = rogue_6_refresh_cost(pkg, &current, node_type, remaining)?;
        let gold = shop_gold_id(&detail, &theme);
        if !pay_shop_price(state, &mut player, &mut current, &detail, &theme, &gold, cost)
            || !refresh_rogue_6_shelf(state, pkg, &current, &detail, &mut shop, now, event_index)?
        {
            return Ok(false);
        }
        project_rogue_6_shelf(&mut current, &zone, &node, &shop);
        state.save_part("module", current["module"].take())?;
        replace_shop_content(&mut pending[shop_position], shop);
        player["pending"] = Value::Array(pending);
        state.save_part("player", player)?;
        return Ok(true);
    }
    let pool_config = active_pool_config(state, &theme)?;
    if theme == "rogue_5" {
        if let Some(CursorNode { zone_key: zone, index: node, .. }) = cursor_node(&current) {
            if super::rogue_5_mechanics::is_sky_shop(&current, &zone, &node) {
                let count = shop["refreshCnt"].i64_or_zero();
                let Some(cost) = super::rogue_5_mechanics::refresh_quote(state, pkg, &current, &shop, true) else {
                    return Ok(false);
                };
                if !pay_shop_price(
                    state, &mut player, &mut current, &detail, &theme, "rogue_5_divinationkit", cost,
                ) {
                    return Ok(false);
                }
                let shop = super::rogue_5_mechanics::sky_shop_stock(
                    state, pkg, &current, &detail, &zone, &node, now, false, count - 1,
                )?;
                super::rogue_5_mechanics::save_sky_shop(state, &zone, &node, &shop)?;
                super::rogue_5_mechanics::project_sky_shelf(&mut current, &zone, &node, &shop);
                replace_shop_content(&mut pending[shop_position], shop);
                player["pending"] = json!(pending);
                state.save_part("player", player)?;
                state.save_part("inventory", current["inventory"].take())?;
                state.save_part("module", current["module"].take())?;
                run_counter_add(state, &["shopRefresh"], 1);
                return Ok(true);
            }
        }
    }
    let refresh_cnt = shop.field_i64("refreshCnt").unwrap_or(0);
    if refresh_cnt <= 0
        || (theme == "rogue_3" && current["game"]["mode"] != "CHALLENGE" && native_growth::run(state, pkg, "rogue_3", Growth::MerchantRefresh) == 0)
        || (theme == super::rogue_4_mechanics::THEME && !rogue_4_shop_upgrade(&current, "node_update_6"))
    {
        return Ok(false);
    }
    let method = shop.field_str("refreshMethod")
        .unwrap_or("direct");
    let inventory_before = current.get("inventory").cloned();
    let module_before = current.get("module").cloned();

    if method == "dice" {
        let dice_group = merchant_dice(pkg)?;
        let dice_count = current
            .get("module")
            .and_then(|module| module.get("dice"))
            .and_then(|dice| dice.get("count"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if dice_count <= 0 {
            return Ok(false);
        }
        let mission_before = super::rogue_2_commission::resource(&player, &current);
        let module = current.get_mut("module").or_bad_request("骰子模块缺失")?;
        module["dice"]["count"] = json!(dice_count - 1);
        super::rogue_2_combat::on_spend_dice(pkg, &mut current, 1);
        super::rogue_2_modes::progress(pkg, &current, &mut player, "ITEM_COST", "DICE_POINT", 1);
        super::rogue_2_commission::resources(&mut player, &current, mission_before);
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
                &dice_group.group,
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
        state.save_part("player", player)?;
        state.save_changed(&current, "module", &module_before)?;
        super::common::run_counter_add(state, &["shopRefresh"], 1);
        return Ok(true);
    }

    let (cost, generation) = if theme == "rogue_5" {
        let cost = some_or!(super::rogue_5_mechanics::refresh_quote(state, pkg, &current, &shop, false), return Ok(false));
        (cost, super::rogue_5_mechanics::next_shop_generation(state))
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
    let Some(mut rebuilt) = rebuild_shop_for_event(
        state, pkg, now, &theme, &detail, &current, event_index, ShopRound::Direct(generation), pool_config.as_ref(),
    )? else {
        return Ok(false);
    };
    if !investment_suspended(&theme, &current) {
        rebuilt["bank"] = shop["bank"].clone();
    }
    if theme == "rogue_5" {
        rebuilt["refreshCnt"] = json!(refresh_cnt - 1);
        rebuilt["showRefresh"] = json!(refresh_cnt > 1);
        super::rogue_5_mechanics::project_refresh_cost(pkg, &current, &mut rebuilt, refresh_cnt - 1, false);
    }
    if theme == super::rogue_4_mechanics::THEME {
        rebuilt["recycleCount"] = shop["recycleCount"].clone();
        sync_rogue_4_recycle(&mut rebuilt, &current, &detail);
    }
    if let Some(event) = pending
        .iter_mut()
        .find(|event| event.field_str("index") == Some(event_index_text.as_str()))
    {
        replace_shop_content(event, rebuilt);
    }
    player["pending"] = Value::Array(pending);
    player["state"] = json!("PENDING");
    current["player"] = player.clone();
    state.save_part("player", player)?;
    state.save_changed(&current, "inventory", &inventory_before)?;
    super::common::run_counter_add(state, &["shopRefresh"], 1);
    Ok(true)
}

/// 官服商店战读取当前节点的关卡，缺少 stage 时不能自行选关。
pub fn shop_battle_start(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<bool> {
    let _ = pkg;
    let theme = common::require_theme(state)?;
    let mut current = some_or!(state.get(&["rlv2", "current"]), return Ok(false));
    let mut player = some_or!(current.get("player").cloned(), return Ok(false));
    if player.field_str("state") != Some("PENDING") {
        return Ok(false);
    }
    let mut pending = common::pending_events(&player);
    if pending_has_battle(&pending) || pending_has_copper(&pending) {
        return Ok(false);
    }
    let Some(shop_position) = pending
        .iter()
        .position(|event| event.field_str("type") == Some("BATTLE_SHOP"))
    else {
        return Ok(false);
    };
    if shop_position != 0 {
        return Ok(false);
    }
    let mut shop = some_or!(shop_content(&pending[shop_position]), return Ok(false));
    if shop.field_bool("canBattle") != Some(true)
        || shop["hasBoss"] == false
        || (theme == "rogue_3" && current["game"]["mode"] == "CHALLENGE")
        || investment_suspended(&theme, &current)
    {
        return Ok(false);
    }
    let goods = some_or!(shop.field_array("goods"), return Ok(false));
    let mut add_exclude_list = Vec::with_capacity(goods.len());
    for good in goods {
        let item_id = some_or!(good.field_str("itemId"), return Ok(false));
        add_exclude_list.push(item_id.to_string());
    }
    let Some(CursorNode { index: node_index, zone, x, y, node, .. }) = cursor_node(&current) else {
        return Ok(false);
    };
    let Some(stage) = node.field_str("stage")
        .filter(|stage| !stage.is_empty())
        .map(str::to_string)
    else {
        return Ok(false);
    };
    let node_type = node.field_i64("type").unwrap_or(0);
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
    state.save_part("player", player)?;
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
    let index = some_or!(pool_index(rng, &pool, pool_config, item_pool_kind(kind)), return);
    out.push((pool[index].clone(), price));
}
