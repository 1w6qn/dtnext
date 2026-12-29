use super::grid::{recycle_rogue_6_scrap, rogue_6_can_recycle};
use super::trade::{buy_shop_good, hire_shop_good, recycle_rogue_4_fragment, sync_rogue_4_recycle};
use super::*;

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
    RunTxn::decide(state, |candidate| {
        let outcome=apply_shop_action(candidate,pkg,now,buy,recycle,leave)?;
        if !outcome.0 { return Ok(Decision::Unchanged(outcome)); }
        crate::runtime::profile::refresh_trade_missions(candidate,pkg)?;
        Ok(Decision::Commit(outcome))
    })
}

fn apply_shop_action(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    buy: &[String],
    recycle: &[String],
    leave: bool,
) -> RuleResult<(bool, Vec<Value>)> {
    let theme=common::require_theme(state)?;
    let merchant=policy::require(&theme)?.shop;
    let detail = common::theme_detail(pkg, &theme)?;
    let crate::runtime::ActionContext { state, mut current, mut player, .. } =
        crate::runtime::ActionContext::load(state)?;
    let pending = PendingQueue::view(&player);
    if pending_has_battle(pending) {
        return Ok((false, Vec::new()));
    }
    let shop_position = some_or!(find_shop_event(pending).filter(|&pos| pos == 0), return Ok((false, Vec::new())));
    let venue_type=if merchant.grid_merchant {
        let node_type = cursor_node(&current)
            .and_then(|cursor| cursor.node["type"].as_i64())
            .unwrap_or(0);
        if !(is_rogue_6_merchant(node_type) || node_type == crate::mercenary::NODE
            || (node_type == crate::event_kind::EMPTY_GLADE && pending[shop_position]["type"] == "BATTLE_SHOP"))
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
    RuleError::reject_if(event_index.is_empty() || pending.iter().filter(|e|e.field_str("index")==Some(&event_index)).count()!=1, "商店事件缺少唯一 index")?;
    let mut shop = shop_content(&pending[shop_position]).or_bad_request("商店事件内容缺失")?;
    if merchant.dice_refresh {
        if let Some(goods) = shop["goods"].as_array_mut() {
            sync_rogue_2_gold_prices(pkg, &current, goods);
        }
    }
    let employ = venue_type == crate::mercenary::NODE;
    let loot = venue_type == crate::event_kind::EMPTY_GLADE;
    let closed = matches!(venue_type, EV_SHOP | EV_BATTLE_SHOP) && shop["hasBoss"] == false;
    if (loot && shop["hasBoss"] != false)
        || (closed && (!leave || !buy.is_empty() || !recycle.is_empty()))
    {
        return Ok((false, Vec::new()));
    }
    let sky_shop=merchant.sky_visit(&current);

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
            if let Some(receipt)=merchant.loyalty_purchase {
                receipt(
                    state, pkg, &detail, &mut current, &mut player, &mut shop, &event_index, now,
                )?;
            }
        } else if merchant.graded_collection {
            return Err(RuleError::bad_request("当前无法购买所选商品"));
        }
    }
    let can_recycle = !merchant.grid_merchant || rogue_6_can_recycle(state, pkg, venue_type);
    for recycle_index in recycle.iter().filter(|_| can_recycle) {
        let recycled = if merchant.grid_merchant {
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
        } else if merchant.graded_collection {
            recycle_rogue_4_fragment(state, &mut current, &mut player, &mut shop, recycle_index)?;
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
    if merchant.graded_collection {
        sync_rogue_4_recycle(&mut shop, &current, &detail);
    }
    // 先完成商品附带的招募，再从商店推进地图。
    let leave = leave && bought == buy.len() as i64 && sold == recycle.len() as i64
        && ticket_indexes.is_empty()
        && player["pending"].as_array().is_some_and(|events| find_shop_event(events) == Some(0));
    if merchant.grid_merchant && !employ && !loot && !closed {
        sync_rogue_6_merchant_shelf(pkg, &detail, &current, &mut shop);
        if can_recycle {
            sync_rogue_6_scrap_recycle(pkg, &mut shop, &current, &detail);
        }
    }

    if merchant.grid_merchant && !loot && !closed {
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
    if let Some(venue)=merchant.regional_market {
        // 打劫后坎诺特已经离场，拾取剩余商品不能重新开启普通商店。
        if bought > 0 && (sky_shop || shop["hasBoss"] == true) {
            (venue.on_purchase)(&current,&mut shop);
        }
        if let Some(CursorNode { zone_key: zone, index: node, .. }) = cursor_node(&current) {
            if (venue.is_here)(&current,&zone,&node) {
                (venue.save)(state,&zone,&node,&shop)?;
                (venue.project)(&mut current,&zone,&node,&shop);
            }
        }
    }
    // 收藏品入手效果可能在 player.pending 前插招募，结账时不能用旧队列覆盖。
    let mut pending = PendingQueue::take(&mut player);
    let event=pending.event_mut(&event_index).or_internal("交易后商店事件不存在")?;
    replace_shop_content(event,shop);
    if leave {
        if let Some(close)=merchant.close_visit {close(state,&mut current,&event_index)?;}
        pending.consume(&event_index).or_internal("离店事件不存在")?;
    }
    let queue_empty = pending.is_empty();
    pending.resume(&mut player);

    let mut map_changed = false;
    if leave && queue_empty {
        let portal_item = merchant.portal_item.filter(|_| {
            !sky_shop && crate::ext::ext_get(state, &["rlv2", "run", "whistleShop"])
                .as_ref().and_then(Value::as_str) == Some(event_index.as_str())
        });
        let advance = if let Some(item) = portal_item {
            crate::portal::enter_sky(state, pkg, &detail, &mut current, &mut player, item)?;
            crate::ext::ext_remove(state, &["rlv2", "run", "whistleShop"])?;
            crate::choice::advance_after_sky_entry(
                state, pkg, now, &detail, &mut current, &mut player, &event_index,
            )?
        } else {
            advance_after_node_leave(
                state, pkg, now, &theme, &detail, &mut current, &mut player, &event_index,
            )?
        };
        map_changed = advance.apply_transition(&mut player, &mut pushes);
    }

    if let Some(finish)=merchant.finish_venue {
        if player.field_array("pending").is_some_and(|pending| !pending.is_empty()) {
            player["state"] = json!("PENDING");
        }
        map_changed |= finish(state, pkg, now, &mut current, &mut player, &mut pushes)?;
    }
    if current.get("buff") != buff_before.as_ref() {
        state.save_part("buff", &current["buff"])?;
    }
    if merchant.individual_regions && module_before.as_ref().map(crate::exploration::vision_value)
        != current.get("module").map(crate::exploration::vision_value)
    {
        crate::runtime::with_player(&mut current, &mut player, |run| crate::exploration::refresh_cursor_fog(state, pkg, run))?;
    }
    state.save_changed(&current,"troop",&troop_before)?;
    if merchant.dice_refresh && player["pending"].as_array().is_some_and(|events| !events.is_empty()) {
        player["state"] = json!("PENDING");
    }
    scrap::removal_delta(state, &current)?;
    // Activate the bought ticket in the same candidate; a missing native ticket
    // definition cannot leave the price or shelf committed.
    for ticket_index in ticket_indexes {
        RuleError::internal_if(
            !crate::runtime::with_player(&mut current, &mut player, |run| {
                crate::recruit::activate_recruit_ticket_in_current(state, pkg, &ticket_index, run)
            })?,
            "所购招募券无法生成原包候选；未完成购买",
        )?;
    }

    state.save_part("player", player)?;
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

/// 官服商店战读取当前节点的关卡，缺少 stage 时不能自行选关。
pub fn shop_battle_start(state:&mut PlayerState,_pkg:&Package,now:i64)->RuleResult<bool>{
    RunTxn::decide(state,|candidate|{
        let changed=apply_shop_battle_start(candidate,now)?;
        Ok(if changed {Decision::Commit(true)} else {Decision::Unchanged(false)})
    })
}

fn apply_shop_battle_start(state:&mut PlayerState,now:i64)->RuleResult<bool>{
    let theme = common::require_theme(state)?;
    let mut current = some_or!(state.get(&["rlv2", "current"]), return Ok(false));
    let mut player = current["player"].take();
    current["player"]["cursor"] = player["cursor"].clone();
    if player.field_str("state") != Some("PENDING") {
        return Ok(false);
    }
    let mut pending = PendingQueue::take(&mut player);
    if pending_has_battle(pending.as_slice()) || pending_has_copper(pending.as_slice()) {
        return Ok(false);
    }
    let Some(shop_position) = pending.as_slice()
        .iter()
        .position(|event| event.field_str("type") == Some("BATTLE_SHOP"))
    else {
        return Ok(false);
    };
    if shop_position != 0 {
        return Ok(false);
    }
    let mut shop = some_or!(shop_content(&pending.as_slice()[shop_position]), return Ok(false));
    if shop.field_bool("canBattle") != Some(true)
        || shop["hasBoss"] == false
        || (policy::require(&theme)?.shop.individual_regions && current["game"]["mode"] == "CHALLENGE")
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
    let battle_id = battle_id_for(state, &current, &theme, zone, x, y)?;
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
    replace_shop_content(&mut pending.as_mut_slice()[shop_position], shop);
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
    pending.resume(&mut player);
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
