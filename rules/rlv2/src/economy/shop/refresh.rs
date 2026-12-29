use super::grid::{rogue_6_refresh_cost, rogue_6_refresh_remaining};
use super::trade::{pay_shop_price, sync_rogue_4_recycle};
use super::*;

fn play_merchant_dice(pkg:&Package,quote:&ResourceQuote,player:&mut Value,current:&mut Value)->RuleResult {
    let before=crate::rogue_2_commission::resource(player,current);
    quote.pay_parts(player,current)?;
    crate::rogue_2_battle::on_spend_dice(pkg,current,1);
    crate::rogue_2_modes::progress(pkg,current,player,"ITEM_COST","DICE_POINT",1);
    crate::rogue_2_commission::resources(player,current,before);
    Ok(())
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
        let text = row.require_str("ResultDesc")?;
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

pub(crate) fn saved_merchant_result(pkg: &Package, result: &Value) -> bool {
    let Ok(rule) = merchant_dice(pkg) else { return false };
    if result.field_str("diceRuleGroupId") != Some(rule.group.as_str()) {
        return false;
    }
    let Some(roll) = result.field_i64("diceRoll").filter(|&roll| roll > 0) else { return false };
    let Some((&upper, _)) = rule.bands.range(roll..).next() else { return false };
    result.field_str("diceEventId").filter(|id| !id.is_empty()).is_none_or(|id| {
        pkg.rogue_module(crate::runtime::profile::Topic::Rogue2.id()).and_then(|module| module.table("Dice"))
            .and_then(|dice| dice.dict_record("DiceEvents", id)).is_some_and(|row| {
                row.str("DiceGroupId") == Some(rule.group.as_str()) && row.i64("DicePointMax") == Some(upper)
            })
    })
}

pub(crate) fn merchant_roll(pkg: &Package, roll: i64) -> RuleResult<DiceShelf> {
    let dice = merchant_dice(pkg)?;
    (roll > 0).then(|| dice.bands.range(roll..).next()).flatten().map(|(_, outcome)| *outcome)
        .or_bad_request("商店骰点没有对应的原包档位")
}

pub(super) const ROGUE_2_DISCOUNT_RELIC: &str = "rogue_2_relic_grace_49";

const ROGUE_2_REFRESH_RELIC: &str = "rogue_2_relic_grace_68";

pub(super) fn sync_rogue_2_gold_prices(pkg: &Package, current: &Value, goods: &mut [Value]) {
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
pub(crate) fn apply_rogue_2_roll(
    state: &mut PlayerState, pkg: &Package, current: &Value, previous: &Value,
    rebuilt: &mut Value, result: DiceShelf, event: &str,
) {
    let Ok(rules) = local_shelf(pkg) else { return };
    let Some(goods) = rebuilt["goods"].as_array_mut() else { return };
    let mut rng = SeededRng::new(crate::random::keyed(state, current, "shop-roll", event));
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
    let unlocked = crate::rogue_2_progress::run_development(state);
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
        } else if let Some(rate) = discount.filter(|_| crate::buffs::View::new("rogue_2")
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

pub(crate) fn offer_rogue_2_refresh_relic(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    shop: &mut Value,
    result: DiceShelf,
    event: &str,
    pool_config: Option<&RunPoolConfig>,
) {
    let Ok(rules) = local_shelf(pkg) else { return };
    if result != DiceShelf::Premium || roguelike_item_type(detail, ROGUE_2_REFRESH_RELIC) != Some("RELIC")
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
    let mut rng = SeededRng::new(crate::random::keyed(state, current, "merchant-refresh-relic", event));
    if !rng_chance(&mut rng, rules.rogue_2_refresh_relic_chance) {
        return;
    }
    let offer = goods.iter_mut().filter(|good| {
        good["itemId"].as_str().is_some_and(|id| {
            roguelike_item_type(detail, id) == Some("RELIC")
        })
    }).min_by_key(|good| good["origCost"].i64_or_zero());
    if let Some(offer) = offer {
        offer["itemId"] = json!(ROGUE_2_REFRESH_RELIC);
        offer["origCost"] = json!(rules.premium_price);
        sync_rogue_2_gold_prices(pkg, current, goods);
    }
}

/// `/rlv2/refreshShop`：r2 先扣骰子并生成 DICE（延迟换货），其余主题直接换货。
pub fn refresh_shop(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<bool> {
    RunTxn::decide(state,|candidate|{
        let changed=apply_refresh_shop(candidate,pkg,now)?;
        Ok(if changed {Decision::Commit(true)} else {Decision::Unchanged(false)})
    })
}

fn apply_refresh_shop(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<bool> {
    let theme=common::require_theme(state)?;
    let merchant=policy::require(&theme)?.shop;
    let detail = common::theme_detail(pkg, &theme)?;
    let crate::runtime::ActionContext { state, mut current, mut player, .. } =
        crate::runtime::ActionContext::load(state)?;
    let mut pending = PendingQueue::take(&mut player);
    if pending_has_battle(pending.as_slice()) {
        return Ok(false);
    }
    let shop_position = some_or!(find_shop_event(pending.as_slice()).filter(|&pos| pos == 0), return Ok(false));
    let event_index_text = pending.as_slice()[shop_position].field_str("index")
        .unwrap_or_default()
        .to_string();
    let event_index = event_index_text
        .strip_prefix("e_")
        .and_then(|value| value.parse::<i64>().ok()).or_bad_request("商店事件缺少 index")?;
    let shop = shop_content(&pending.as_slice()[shop_position]).or_bad_request("商店事件内容缺失")?;
    if merchant.grid_merchant {
        let mut shop = shop;
        let Some(CursorNode { zone_key: zone, index: node, node: map_node, .. }) = cursor_node(&current) else {
            return Ok(false);
        };
        let node_type = map_node["type"].i64_or_zero();
        if node_type == crate::mercenary::NODE { crate::mercenary::hiring_terms(pkg)?; }
        let remaining = some_or!(rogue_6_refresh_remaining(state, pkg, &shop, node_type), return Ok(false));
        let cost = rogue_6_refresh_cost(pkg, &current, node_type, remaining)?;
        let cost_id = NativeResource::ShopRefresh.require(&detail)?;
        if !pay_shop_price(state, &mut player, &mut current, &detail, &theme, cost_id, cost)
            || !refresh_rogue_6_shelf(state, pkg, &current, &detail, &mut shop, now, event_index)?
        {
            return Ok(false);
        }
        project_rogue_6_shelf(&mut current, &zone, &node, &shop);
        run_counter_add(state, &["shopRefresh"], 1);
        state.save_part("module", current["module"].take())?;
        replace_shop_content(&mut pending.as_mut_slice()[shop_position], shop);
        pending.resume(&mut player);
        state.save_part("player", player)?;
        return Ok(true);
    }
    let pool_config = active_pool_config(state, &theme)?;
    if let Some(venue)=merchant.regional_market {
        if let Some(CursorNode {zone_key:zone,index:node,..})=cursor_node(&current){
            if (venue.is_here)(&current,&zone,&node) {
                let count = shop["refreshCnt"].i64_or_zero();
                let Some(cost) = (venue.quote_refresh)(state,pkg,&current,&shop,true) else {
                    return Ok(false);
                };
                if !pay_shop_price(
                    state, &mut player, &mut current, &detail, &theme, venue.refresh_currency, cost,
                ) {
                    return Ok(false);
                }
                let shop = (venue.stock)(
                    state, pkg, &current, &detail, &zone, &node, now, false, count - 1,
                )?;
                (venue.save)(state,&zone,&node,&shop)?;
                (venue.project)(&mut current,&zone,&node,&shop);
                replace_shop_content(&mut pending.as_mut_slice()[shop_position], shop);
                pending.resume(&mut player);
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
        || (merchant.individual_regions && current["game"]["mode"] != "CHALLENGE" && native_growth::run(state,pkg,&theme,Growth::MerchantRefresh) == 0)
        || (merchant.graded_collection && !research_shop_permit(&current, "node_update_6"))
    {
        return Ok(false);
    }
    let method = shop.field_str("refreshMethod")
        .unwrap_or("direct");
    let inventory_before = current.get("inventory").cloned();
    let module_before = current.get("module").cloned();

    if method == "dice" {
        if !merchant.dice_refresh { return Ok(false); }
        // The dice table describes how the shelf is changed, not what can
        // replace it. Reject before consuming a roll that cannot be confirmed.
        local_shelf(pkg)?;
        let dice_group = merchant_dice(pkg)?;
        let quote=ResourceQuote::single(SpendKind::Reroll,1)?;
        if !quote.can_pay_parts(&player,&current) { return Ok(false); }
        let before = current["module"]["dice"]["count"].i64_or_zero();
        play_merchant_dice(pkg,&quote,&mut player,&mut current)?;
        let paid = before.saturating_sub(current["module"]["dice"]["count"].i64_or_zero());
        crate::monthly::note_item_use(state, pkg, &current["game"], "DICE_POINT", paid)?;
        let seq = next_event_index(state)?;
        let dice_index = format!("e_{seq}");
        let dice_event = json!({
            "index": &dice_index,
            "type": "DICE",
            "content": dice_event_content(
                pkg,
                &theme,
                state,
                seq,
                &current,
                &detail,
                &dice_group.group,
                false,
                0,
                Vec::new(),
                pool_config.as_ref(),
            )?,
        });
        let mut shop = shop;
        shop["refreshCnt"] = json!(refresh_cnt - 1);
        replace_shop_content(&mut pending.as_mut_slice()[shop_position], shop);
        pending.insert(0, dice_event);
        pending.resume(&mut player);
            // 延迟换货标记只存在 dnExt，不污染客户端 current。
        crate::ext::ext_set(
            state,
            &["rlv2", "shopRefresh"],
            json!({ "event": event_index_text, "diceEvent": dice_index }),
        )?;
        state.save_part("player", player)?;
        state.save_changed(&current, "module", &module_before)?;
        crate::common::run_counter_add(state, &["shopRefresh"], 1);
        return Ok(true);
    }

    let (cost,generation)=if let Some(venue)=merchant.regional_market {
        let cost=some_or!((venue.quote_refresh)(state,pkg,&current,&shop,false),return Ok(false));
        (cost,(venue.next_generation)(state))
    } else {
        (1, 1)
    };
    if let Some(cost_id) = NativeResource::ShopRefresh.id(&detail) {
        if !pay_shop_price(state, &mut player, &mut current, &detail, &theme, cost_id, cost) {
            return Ok(false);
        }
    } else if merchant.regional_market.is_some() {
        return Err(RuleError::bad_request("原包缺少商店刷新币种；未刷新货架"));
    }
    let Some(mut rebuilt) = rebuild_shop_for_event(
        state, pkg, now, &theme, &detail, &current, event_index, ShopRound::Direct(generation), pool_config.as_ref(),
    )? else {
        return Ok(false);
    };
    if !investment_suspended(&theme, &current) {
        rebuilt["bank"] = shop["bank"].clone();
    }
    if let Some(venue)=merchant.regional_market {
        rebuilt["refreshCnt"] = json!(refresh_cnt - 1);
        rebuilt["showRefresh"] = json!(refresh_cnt > 1);
        (venue.project_refresh)(pkg,&current,&mut rebuilt,refresh_cnt-1,false);
    }
    if merchant.graded_collection {
        rebuilt["recycleCount"] = shop["recycleCount"].clone();
        sync_rogue_4_recycle(&mut rebuilt, &current, &detail);
    }
    if let Some(event) = pending.as_mut_slice()
        .iter_mut()
        .find(|event| event.field_str("index") == Some(event_index_text.as_str()))
    {
        replace_shop_content(event, rebuilt);
    }
    pending.resume(&mut player);
    state.save_part("player", player)?;
    state.save_changed(&current, "inventory", &inventory_before)?;
    crate::common::run_counter_add(state, &["shopRefresh"], 1);
    Ok(true)
}
