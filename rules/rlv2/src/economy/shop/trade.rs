use super::*;

pub(crate) fn build_employ_shop(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    zone: i64,
    event: i64,
    previous: Option<Value>,
) -> RuleResult<Value> {
    let terms = crate::mercenary::hiring_terms(pkg)?;
    let mut shop = previous.unwrap_or_else(|| {
        json!({
        "id": format!("zone_{zone}_shop"),
        "bank": {"open": false, "canPut": false, "canWithdraw": false, "withdraw": 0, "cost": 0},
        "canBattle": false, "hasBoss": false, "recycleCount": 0,
        "refreshMethod": "direct", "showRefresh": true, "refreshCnt": terms.refresh_limit,
        "refreshCost": crate::mercenary::refresh_cost(pkg, current, crate::mercenary::NODE, terms.refresh_step),
        "hasBuyLimit": true, "buyLimit": terms.purchase_limit,
        })
    });
    // 每次进店换名单；同一地图节点的限购与付费刷新余额保持不变。
    shop["goods"] = json!(employ_goods(state, pkg, detail, current, event, 0)?);
    Ok(shop)
}

pub(super) fn employ_goods(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    event: i64,
    generation: i64,
) -> RuleResult<Vec<Value>> {
    let gold = shop_gold_id(detail, "rogue_6");
    let discounted = native_growth::run(state, pkg, "rogue_6", Growth::DiscountEmploy) > 0;
    crate::mercenary::goods(state, pkg, detail, current, &gold, event, generation, discounted)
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

struct ShelfCharge {
    quote: ResourceQuote,
    counters: Option<SpendKind>,
    amount: i64,
}

impl ShelfCharge {
    pub(super) fn record(&self,state:&mut PlayerState,player:&mut Value,theme:&str) {
        if self.amount == 0 { return; }
        if let Some(kind)=&self.counters {record_shop_payment(state,player,theme,kind,self.amount);}
    }
}

fn shelf_quote(detail:&Record<'_>,_theme:&str,id:&str,amount:i64)->RuleResult<ShelfCharge> {
    RuleError::reject_if(amount<0 || (amount>0 && id.is_empty()),"货位报价缺失或无效")?;
    if amount==0 {
        return Ok(ShelfCharge{quote:ResourceQuote::default(),counters:None,amount});
    }
    let kind=if NativeResource::Gold.id(detail)==Some(id) {
        SpendKind::Gold
    } else if NativeResource::Hp.id(detail)==Some(id) {
        SpendKind::Hp{keep_one:true}
    } else if NativeResource::Shield.id(detail)==Some(id) {
        SpendKind::Shield
    } else {
        SpendKind::Consumable(id.to_owned())
    };
    Ok(ShelfCharge{quote:ResourceQuote::single(kind.clone(),amount)?,counters:Some(kind),amount})
}

pub(super) fn pay_shop_price(
    state: &mut PlayerState, player: &mut Value, current: &mut Value,
    detail: &Record<'_>, theme: &str, id: &str, amount: i64,
) -> bool {
    let Ok(charge)=shelf_quote(detail,theme,id,amount) else { return false };
    if charge.quote.pay_parts(player,current).is_err() { return false; }
    charge.record(state,player,theme);
    true
}

pub(super) fn buy_shop_good(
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
    let Some(kind) = roguelike_item_type(detail, &item_id).filter(|&kind| kind != "NONE") else { return Ok(false); };
    if matches!(kind, "RELIC" | "LEGACY")
        && content::resolve_relic_family(pkg, current, &item_id).is_some()
        && content::has_relic_family(pkg, current, &item_id)
    {
        return Ok(false);
    }
    let merchant=policy::require(theme)?.shop;
    let Some(price_count)=(merchant.quote_offer)(pkg,detail,current,good,theme,kind,half)? else {return Ok(false)};
    let charge=shelf_quote(detail,theme,&price_id,price_count)?;
    if !charge.quote.can_pay_parts(player,current) { return Ok(false); }
    let is_ticket=kind=="RECRUIT_TICKET" || kind=="UPGRADE_TICKET"
        || (kind=="CUSTOM_TICKET" && recruit::custom_ticket_effect(detail, &item_id)==Some(recruit::TicketEffect::Candle));
    let source_grant=is_ticket || kind=="EXPLORE_TOOL";
    let grants = if source_grant { Vec::new() } else {
        vec![json!({"id":item_id,"type":"ITEM","count":1})]
    };
    let plan=TradePlan::new(charge.quote.clone(),grants);
    let reward=RunRewards::new(pkg,theme,detail,now);
    let gold_before = player["property"]["gold"].i64_or_zero();
    pushes.extend(plan.commit_with(&reward,state,player,current,|state,player,current|{
        charge.record(state,player,theme);
        if matches!(theme, "rogue_2" | "rogue_3") && matches!(charge.counters.as_ref(), Some(SpendKind::Gold)) {
            let gold_paid = gold_before.saturating_sub(player["property"]["gold"].i64_or_zero());
            crate::monthly::note_gold_spent(state, pkg, &current["game"], gold_paid)?;
        }
        if let Some(bonus)=merchant.trade_bonus {bonus(state,pkg,detail,current,player,now)?;}
        if is_ticket {
            // Keep the shop's deferred ticket source and activation/receipt.
            let index=add_recruit_ticket_entry(state, current,&item_id,now,crate::recruit::TicketSource::Shop)?;
            ticket_indexes.push(index);
        } else if kind=="EXPLORE_TOOL" {
            add_explore_tool(state, current,&item_id,1,now)?;
            count_exploration_item(state, 1);
        }
        Ok(Vec::new())
    })?);
    crate::ending_details::note_purchase(state, pkg, current, &item_id, 1, &price_id, price_count)?;
    if let Some(good)=goods.get_mut(position) { good["count"]=json!(count-1); }
    if !source_grant && !sky_shop && merchant.portal_item==Some(item_id.as_str()) {
        crate::ext::ext_set(state,&["rlv2","run","whistleShop"],json!(event_index))?;
    }
    if let Some(reprice)=merchant.reprice { reprice(pkg,detail,current,goods,&item_id,half); }
    Ok(true)
}

pub(super) fn research_offer_price(
    pkg: &Package, detail: &Record<'_>, current: &Value, id: &str, base: i64, half: bool,
) -> i64 {
    let ratio = if half { 0.5 } else { 1.0 };
    (base as f64 * ratio * crate::rogue_4_era::shop_multiplier(current)
        * crate::rogue_4_relics::shop_multiplier(pkg, detail, current, id)).ceil() as i64
}

pub(super) fn hire_shop_good(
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
        || crate::mercenary::in_troop(current, id, false)
    {
        return Ok(false);
    }
    let chars = current["troop"]["chars"].as_object().or_internal("对局编队缺失")?;
    let inst = crate::recruit::next_troop_inst(state, chars)?;
    let mut character = crate::mercenary::character(pkg, id, inst).or_internal("佣兵养成数据缺失")?;
    if !pay_shop_price(state, player, current, detail, "rogue_6", &gold, cost) {
        return Ok(false);
    }
    crate::training_effects::project_char(state, "rogue_6", id, &mut character);
    current["troop"]["chars"][inst.to_string()] = character;
    crate::ending_details::note_purchase(state, pkg, current, id, 1, &gold, cost)?;
    good["count"] = json!(0);
    run_counter_add(state, &["hiredChars"], 1);
    shop["buyLimit"] = json!(remaining - 1);
    Ok(true)
}

pub(super) fn research_shop_permit(current: &Value, id: &str) -> bool {
    current["game"]["mode"].as_str() == Some("NORMAL")
        && crate::rogue_4_upgrade::unlocked(current, "BATTLE_SHOP", id)
}

fn rogue_4_recycle_price(weight: i64) -> i64 {
    if weight >= 4 { 2 } else { 1 }
}

pub(super) fn sync_rogue_4_recycle(shop: &mut Value, current: &Value, detail: &Record<'_>) {
    let enabled = research_shop_permit(current, "node_update_7");
    let remaining = shop["recycleCount"].i64_or_zero().clamp(0, 5);
    let remaining = if enabled { remaining } else { 0 };
    shop["recycleCount"] = json!(remaining);

    let gold = shop_gold_id(detail, crate::rogue_4_mechanics::THEME);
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

pub(super) fn recycle_rogue_4_fragment(
    state: &mut PlayerState,
    current: &mut Value,
    player: &mut Value,
    shop: &mut Value,
    index: &str,
) -> RuleResult {
    let remaining = shop["recycleCount"].i64_or_zero().clamp(0, 5);
    RuleError::reject_if(remaining == 0 || !research_shop_permit(current, "node_update_7"), "本商店当前不能回购思绪")?;
    let fragment = current
        .pointer_mut("/module/fragment/fragments")
        .and_then(Value::as_object_mut)
        .and_then(|fragments| fragments.get_mut(index))
        .filter(|fragment| fragment["used"].as_bool() != Some(true))
        .or_bad_request("没有这缕可回购的思绪")?;
    let weight = fragment["weight"].as_i64().or_bad_request("思绪负荷缺失")?;
    player["property"]["gold"].as_i64().or_bad_request("源石锭余额缺失")?;
    crate::economy::credit_gold(
        state, player, crate::rogue_4_mechanics::THEME, rogue_4_recycle_price(weight), false,
    );
    fragment["used"] = json!(true);
    crate::rogue_4_mechanics::update_weight(current);
    shop["recycleCount"] = json!(remaining - 1);
    Ok(())
}
