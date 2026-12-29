use super::grid::{rogue_6_can_recycle, rogue_6_refresh_cost};
use super::trade::sync_rogue_4_recycle;
use super::*;

// PRTS《想象实体图鉴》标注这些藏品仅在加深后刷新才有机会售卖。
fn graded_shop_relic(id: &str, rare_refresh: bool) -> bool {
    match id.strip_prefix("rogue_4_relic_") {
        Some("legacy_14" | "legacy_23" | "legacy_44" | "legacy_94" | "legacy_142"
            | "legacy_144" | "legacy_145" | "legacy_146" | "fight_2" | "fight_22") => rare_refresh,
        _ => true,
    }
}

pub(super) fn draw_tiered_relic(
    pkg:&Package,rules:&ShelfRules,rng:&mut SeededRng,specs:&mut Vec<(String,i64)>,
    locked:&std::collections::BTreeSet<&str>,rare_refresh:bool,pool_config:Option<&RunPoolConfig>,
)->RuleResult {
    let mut rarity=crate::rogue_4_weights::shop_relic_tier(pkg,rng)?;
    if rare_refresh {rarity=rarity.max(crate::rogue_4_weights::shop_relic_tier(pkg,rng)?);}
    for tier in std::iter::once(rarity).chain(rules.rogue_4_repeat_tiers.iter().copied()) {
        let candidates=crate::rogue_4_mechanics::relic_candidates(pkg,locked,tier..=tier)?;
        let available=candidates.into_iter().filter(|id|graded_shop_relic(id, rare_refresh)
            && specs.iter().all(|(selected,_)|selected!=id))
            .map(str::to_owned).collect::<Vec<_>>();
        if let Some(i)=pool_index(rng,&available,pool_config,PoolKind::ItemRelic) {
            specs.push((available[i].clone(),tier*rules.rarity_price_step));
            break;
        }
    }
    Ok(())
}

pub(super) fn present_copper_prices(pkg:&Package,detail:&Record<'_>,current:&Value,node:&Value,
    _rules:&ShelfRules,_has:&dyn Fn(&str)->bool,goods:&mut [Value],rng:&mut SeededRng,
) {
    if node.is_object() {
        crate::rogue_5_mechanics::discount_shop(pkg, detail, current, goods, rng);
    }
    quote_midday_merchant(pkg, detail, current, goods);
}

// The native second tier prices all ordinary merchant goods. The other
// tiers do not specify the rare shelf slots or the free-offer probability.
fn quote_midday_merchant(pkg: &Package, detail: &Record<'_>, current: &Value, goods: &mut [Value]) {
    let active = current["module"]["wrath"]["wraths"].array_items()
        .filter_map(Value::as_str).find_map(|id| {
            let row = crate::difficulty_effects::module_row(pkg, "rogue_5", "Wrath", "WrathData", id)?;
            (row.nonempty_str("Group") == Some("rogue_5_wrath_3")).then_some(row)
        });
    let Some(row) = active.filter(|row| {
        row.i64("Level") == Some(2) && row.bool("IsPacified") == Some(false)
    }) else { return; };
    let Some(percent) = row.nonempty_str("FunctionDesc")
        .and_then(|s| s.strip_prefix("诡意行商商品售价提升"))
        .and_then(|s| s.strip_suffix(['％', '%']))
        .and_then(|s| s.parse::<i64>().ok()).filter(|n| (1..=100).contains(n))
    else { return; };
    let Some(gold) = NativeResource::Gold.id(detail) else { return; };
    for good in goods.iter_mut().filter(|good| good["priceId"].as_str() == Some(gold)) {
        let Some(price) = good["priceCount"].as_i64().filter(|&price| price > 0) else { continue; };
        // Keep the shop's existing ceiling of a fractional posted price.
        let Some(next) = price.checked_mul(100 + percent).and_then(|n| n.checked_add(99)).map(|n| n / 100)
        else { continue; };
        good["priceCount"] = json!(next);
        good["displayPriceChg"] = json!(good["origCost"].as_i64() != Some(next));
    }
}

pub(super) fn present_investment_prices(pkg:&Package,_detail:&Record<'_>,current:&Value,_node:&Value,
    rules:&ShelfRules,has:&dyn Fn(&str)->bool,goods:&mut [Value],rng:&mut SeededRng,
) {
    let mut slots:Vec<_>=(0..goods.len()).collect();
    for (reward,ratio) in &rules.rogue_2_bank_cost_multipliers {
        if has(reward)&&!slots.is_empty() {
            let index=slots.swap_remove(rng_below(rng,slots.len()));
            goods[index]["_retainDiscount"]=json!(ratio);
        }
    }
    sync_rogue_2_gold_prices(pkg,current,goods);
}

pub(super) fn finish_travel_stock(view:StockView<'_,'_>,shop:&mut Value) -> RuleResult {
    configure_rogue_3_shop(view.rules,view.state,view.detail,view.current,shop,view.now,view.event_index,view.refresh_generation);
    if let Some(goods)=shop["goods"].as_array_mut(){apply_rogue_3_hammer(view.pkg,view.detail,view.current,goods);}
    Ok(())
}

pub(super) fn finish_copper_stock(view:StockView<'_,'_>,shop:&mut Value) -> RuleResult {
    crate::rogue_5_mechanics::project_refresh_cost(view.pkg,view.current,shop,view.refresh_count,false);
    Ok(())
}

pub(super) fn finish_graded_stock(view:StockView<'_,'_>,shop:&mut Value) -> RuleResult {
    let enabled=research_shop_permit(view.current,"node_update_7");
    shop["recycleCount"]=json!(if enabled{view.rules.rogue_4_recycles}else{0});
    sync_rogue_4_recycle(shop,view.current,view.detail);
    Ok(())
}

pub(super) fn supplement_grid_stock(
    stock: ExtraStock<'_, '_>,
    specs: &mut Vec<(String, i64)>,
    _: &std::collections::BTreeSet<&str>,
    rng: &mut SeededRng,
) {
    let id = rogue_6_effects::SANDBOX_BETA;
    if !(1000..=1002).contains(&stock.zone) || stock.node["type"] == ROGUE_6_SCRAP_SHOP
        || has_relic(stock.current, id)
        || !rogue_6_story::base_routes_unlocked(stock.state, stock.current)
    {
        return;
    }
    // PRTS 只给出前三层和 1 锭售价。未公布上架率，暂按陈列和不陈列等权。
    if rng_below(rng, 2) == 0 {
        specs.push((id.to_owned(), 1));
    }
}

pub(super) fn finish_grid_stock(view: StockView<'_, '_>, shop: &mut Value) -> RuleResult {
    let StockView { state, pkg, detail, current, node_type, refresh_count, .. } = view;
    if refresh_count > 0 {
        shop["refreshCost"] = json!(rogue_6_refresh_cost(pkg, current, node_type, refresh_count)?);
    }
    sync_rogue_6_merchant_shelf(pkg, detail, current, shop);
    if rogue_6_can_recycle(state, pkg, node_type) {
        shop["recycleGoods"] = json!([]);
        sync_rogue_6_scrap_recycle(pkg, shop, current, detail);
    }
    Ok(())
}

pub(super) fn supplement_copper_stock(stock:ExtraStock<'_,'_>,specs:&mut Vec<(String,i64)>,locked:&std::collections::BTreeSet<&str>,rng:&mut SeededRng){
    let ExtraStock{state,pkg,detail,current,node,rules,relic_pool,pool_config,zone,event_index,refresh_generation,fixed_candle,discs}=stock;
    crate::rogue_5_mechanics::upgrade_shop_relics(
        pkg, detail, current, specs, relic_pool, pool_config, rng,
    );
    if (rules.rogue_5_shelf_zones[0]..=rules.rogue_5_shelf_zones[1]).contains(&zone) {
        if fixed_candle {
            let candidates: Vec<_> = discs.into_iter()
                .filter(|id| !locked.contains(id.as_str())
                    && detail.dict_record("Items", id).is_some())
                .collect();
            if let Some(i) = pool_index(rng, &candidates, pool_config, PoolKind::ItemRelic) {
                let disc = (candidates[i].clone(), rules.relic_price);
                if let Some(slot) = specs.iter_mut().find(|(id, _)| id.starts_with("rogue_5_relic_")) {
                    *slot = disc;
                } else {
                    specs.push(disc);
                }
            }
        }
        if zone > 1 && node.is_object() && refresh_generation == 0
            && detail.dict_record("Items", crate::rogue_5_mechanics::WHISTLE).is_some()
            && crate::rogue_5_mechanics::offer_whistle(state, current)
        {
            specs.push((crate::rogue_5_mechanics::WHISTLE.into(), rules.rogue_5_whistle_price));
        }
        if fixed_candle && detail.dict_record("Items", &rules.rogue_5_candle).is_some() && !has_relic(current, &rules.rogue_5_candle) {
            specs.push((rules.rogue_5_candle.clone(), rules.relic_price));
        }
        let roll = crate::random::keyed(state, current, "shop-copper", &format!("{zone}|{event_index}|{refresh_generation}"));
        if let Some(coin) = crate::rogue_5_copper::stock_coin(pkg, current, roll, false) {
            specs.push(coin);
        }
    }
}

pub(super) const ROGUE_3_HAMMER: &str = "rogue_3_relic_legacy_58";

// 只在生成货架、当场购入铁锤时调用一次，保留坍缩和密文的价格效果。
pub(super) fn apply_rogue_3_hammer(pkg: &Package, detail: &Record<'_>, current: &Value, goods: &mut [Value]) {
    if !has_relic(current, ROGUE_3_HAMMER) {
        return;
    }
    let effects = relic_buffs(pkg, "rogue_3", ROGUE_3_HAMMER).unwrap_or_default();
    for good in goods {
        if good["priceId"] != "rogue_3_gold" || good["count"].i64_or_zero() <= 0 {
            continue;
        }
        let Some(price) = good["priceCount"].as_i64().filter(|n| *n > 0) else { continue };
        let Some(target) = DiscountTarget::good(detail, good) else { continue };
        if let Some(up) = effects.iter().find(|buff| target.matches(buff)).and_then(|buff| buff.num("up")) {
            let discounted = ((1.0 + up) * price as f64).ceil() as i64;
            good["priceCount"] = json!(discounted.max(1));
            good["displayPriceChg"] = json!(good["priceCount"] != good["origCost"]);
        }
    }
}

/// Resolve a declared source slot, never infer slots from saved goods or price.
pub(super) fn band_shop_tickets(
    pkg: &Package, current: &Value, detail: &Record<'_>, theme: &str, source_slot: &str,
    priced_temporary_ticket: Option<&str>, legacy_profession_preference: bool,
) -> Vec<String> {
    let mut tickets = std::collections::BTreeSet::new();
    for (slot, buffs) in content::active_relic_buffs(pkg, current, theme) {
        let mut destinations = buffs.iter()
            .filter(|buff| buff.key == "change_shop_slot_pool")
            .filter_map(|buff| {
                let mapping = buff.text("mapping")?;
                let (source, destination) = mapping.split_once(':')?;
                (source == source_slot).then(|| destination.to_owned())
            });
        let Some(destination) = destinations.next() else { continue };
        if destinations.any(|target| target != destination) { continue; }
        if destination == "pool_recruit_temp_01" {
            // Membership is shown by this same band's declared startup ticket
            // and its purchase text. Only a theme already quoting it may post it.
            if let Some(id) = priced_temporary_ticket.filter(|id| {
                let supported = detail.dict_record("RecruitTickets", id).is_some()
                    && roguelike_item_type(detail, id) == Some("RECRUIT_TICKET")
                    && buffs.iter().any(|buff| buff.key == "initial_recruit_reward"
                        && buff.text("id").as_deref() == Some(*id) && buff.num("count") == Some(1.0));
                if !supported { return false; }
                let Some(name) = detail.dict_record("Items", id)
                    .and_then(|item| item.nonempty_str("Name")) else { return false };
                current["inventory"]["relic"][slot].field_str("id")
                    .and_then(|band| detail.dict_record("Items", band))
                    .and_then(|item| item.str("Usage"))
                    .is_some_and(|usage| usage.contains(&format!("可以购买到{name}")))
            }) {
                tickets.insert(id.to_owned());
            }
            continue;
        }
        let Some(group) = destination.strip_prefix("pool_recruit_double_")
            .filter(|group| !group.is_empty() && group.bytes().all(|c| c.is_ascii_digit()))
        else { continue };
        let ticket = format!("{theme}_recruit_ticket_double_{group}");
        if detail.dict_record("RecruitTickets", &ticket)
            .and_then(|ticket| ticket.list("ProfessionList")).is_some_and(|jobs| jobs.len() == 2)
            && roguelike_item_type(detail, &ticket) == Some("RECRUIT_TICKET")
        {
            tickets.insert(ticket);
        } else if legacy_profession_preference {
            // The four missing doubles were previously represented as a local
            // profession preference in Jieyuan only, not as native double pools.
            for jobs in buffs.iter().filter(|buff| buff.key == "recruit_cost")
                .filter_map(|buff| buff.text("profession"))
            {
                for job in jobs.split(',') {
                    let ticket = format!("{theme}_recruit_ticket_{}", job.trim().to_ascii_lowercase());
                    if detail.dict_record("RecruitTickets", &ticket).is_some() {
                        tickets.insert(ticket);
                    }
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
    let mut rng = SeededRng::new(crate::random::keyed(state, current, "invite", &format!("{event_index}|{generation}")));
    if crate::rogue_3_chaos::invite_available(state, detail, current, now)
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
        let price = crate::rogue_3_chaos::shop_price(current, base, previous);
        good["priceCount"] = json!(price);
        good["displayPriceChg"] = json!(price != base);
    }
}
