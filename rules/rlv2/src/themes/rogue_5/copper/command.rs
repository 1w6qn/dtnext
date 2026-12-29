use super::bag::{copper_rules, gilded_variants, initial_bag, starting_gild};
use super::drawing::{record_exchanges, redraw_cost};
use super::nodes::{advance_layer, project_node_refresh};
use super::rewards::{apply_draw_rewards, apply_reward_buffs};
use super::*;

pub(crate) fn offer_coin(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    player: &mut Value,
    id: &str,
    now: i64,
) -> RuleResult {
    let module = some_or!(document(pkg, "Copper"), return Ok(()));
    let coins = records(&module, "CopperData");
    let replacement = copper_replacement(&module, id);
    let id = replacement.unwrap_or(id);
    let Some(row) = coins.get(id) else {
        if replacement.is_some() {
            return Err(RuleError::bad_request("原包通宝置换映射指向不存在的通宝；未扣除资产"));
        }
        return Ok(());
    };
    let seq = next_event_index(state)?;
    let mut rng = SeededRng::new(crate::random::keyed(
        state, current, "copper-gain", &format!("{id}|{seq}"),
    ));
    let difficulty = difficulty_effects::current(pkg,current);
    let rate = match (difficulty.gild_grade(), copper_rules(pkg)) {
        (Some(label), Some(profile)) => Some(profile["gildChance"].get(label).and_then(Value::as_f64)
            .or_internal("缺少当前难度的通宝鎏金概率")?),
        _ => None,
    };
    let mut proposed = id;
    let fixed = match current["game"]["predefined"].as_str() {
        Some(challenge @ ("rogue_5_challenge_05" | "rogue_5_challenge_06")) =>
            Some(starting_gild(pkg, challenge)?),
        _ => None,
    };
    if replacement.is_none() && row.str("GildTypeId").is_none_or(str::is_empty)
        && (fixed.is_some() || rate.is_some_and(|n| rng_chance(&mut rng,n)))
    {
        let detail = common::theme_detail(pkg, THEME)?;
        let variants = gilded_variants(&detail, &coins, id, fixed, now)?;
        RuleError::internal_if(variants.is_empty(), "通宝缺少已开放的品相")?;
        proposed = variants[rng_below(&mut rng, variants.len())];
    }
    let mut pending = PendingQueue::take(player);
    let after = pending.as_slice()
        .iter()
        .take_while(|event| event["type"].as_str() == Some("CHANGE_COPPER"))
        .count();
    pending.insert(
        after,
        pending_event(
            "CHANGE_COPPER",
            seq,
            json!({"changeCopper": {"newCopper": proposed}}),
        ),
    );
    pending.resume(player);
    Ok(())
}

pub(crate) fn gild_event(
    state: &mut PlayerState,
    pkg: &Package,
    description: &str,
    all: bool,
    origin: &Value,
    next_scene: &str,
) -> RuleResult<Value> {
    RuleError::internal_if(next_scene.is_empty(), "筹谋续幕缺失")?;
    let module = document(pkg, "Copper").or_internal("通宝内容缺失")?;
    let id = if all && description.contains("随机品相") {
        None
    } else {
        let (_, gild) = records(&module, "CopperGildTypeData")
            .into_iter()
            .find(|(_, row)| {
                row.str("GildName").is_some_and(|name| {
                    !name.is_empty() && description.contains(&format!("品相：{name}"))
                })
            }).or_internal("筹谋选项缺少品相")?;
        Some(gild.str("GildTypeId").or_internal("品相编号缺失")?)
    };
    let cost = [3, 6, 10]
        .into_iter()
        .find(|cost| description.contains(&format!("{cost}</>源石锭")))
        .unwrap_or(0);
    let seq = next_event_index(state)?;
    crate::ext::ext_set(
        state,
        &["rlv2", "run", "copperGild", &format!("e_{seq}")],
        json!({"all": all, "origin": origin, "nextScene": next_scene}),
    )?;
    Ok(pending_event(
        "GILD_COPPER",
        seq,
        json!({"gildCopper": {"type": id, "cost": cost, "priceId": GOLD}}),
    ))
}

fn prepare_redraw(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    module: &Record<'_>,
    coins: &BTreeMap<&str, Record<'_>>,
    current: &mut Value,
    freeze_indexes: &[String],
    now: i64,
) -> RuleResult<CopperDraw> {
    RuleError::reject_if(current["player"]["state"] != "WAIT_MOVE", "当前不能重投通宝")?;
    initial_bag(state, pkg, current, coins, now)?;
    use crate::economy::{NativeResource, ResourceQuote, SpendKind};
    let frozen: BTreeSet<_> = freeze_indexes.iter().map(String::as_str).collect();
    let copper = &current["module"]["copper"];
    let consts = module.table("ModuleConsts").or_internal("通宝常量缺失")?;
    let freeze_costs = consts.list("CopperDrawFreezeCostCount");
    let limit = freeze_costs.as_ref().map_or(0, |costs| costs.len());
    if frozen.len() != freeze_indexes.len()
        || frozen.len() > limit
        || frozen.iter().any(|index| !drawn(&copper["bag"][*index]))
        || (!frozen.is_empty() && copper["redrawFreeze"].as_bool() != Some(true))
    {
        return Err(RuleError::bad_request("留钱选择无效"));
    }
    let detail = pkg.rogue_detail(THEME).or_internal("界园主题缺失")?;
    let mut quote = ResourceQuote::default();
    let gold_cost = if frozen.is_empty() {
        0
    } else {
        let freeze_id = consts.nonempty_str("CopperDrawFreezeCostItemId").or_bad_request("原包缺少留钱币种")?;
        let price = freeze_costs.and_then(|costs| costs.i64(frozen.len() - 1))
            .or_bad_request("留钱数量无效")?;
        let is_gold = NativeResource::Gold.id(&detail) == Some(freeze_id);
        quote.add(if is_gold { SpendKind::Gold } else { SpendKind::Consumable(freeze_id.to_owned()) }, price)?;
        if is_gold { price } else { 0 }
    };
    let used = crate::ext::ext_get_i64(state, REDRAWS).unwrap_or(0).max(0);
    let cost = redraw_cost(pkg,current,used).or_bad_request("当前内容未提供本次重投的票券数")?;
    let next_cost = redraw_cost(pkg,current,used+1).or_bad_request("当前内容未提供重投后的票券报价")?;
    quote.add(SpendKind::Consumable(NativeResource::Divination.require(&detail)?.to_owned()), cost)?;
    RuleError::reject_if(!quote.can_pay_parts(&current["player"], current), "票券或源石锭不足")?;
    let seq = next_event_index(state)?;
    let zone = current["player"]["cursor"]["zone"].i64_or_zero().to_string();
    let sky = current["map"]["zones"][zone]["type"] == "SP";
    let roll = random::keyed(state, current, "copper-draw", &format!("redraw|{seq}|{used}"));
    let result = draw(
        pkg,
        module,
        coins,
        current,
        &frozen,
        sky,
        roll,
    )?;
    record_exchanges(state, pkg, coins, &result)?;
    let mut player = current["player"].take();
    quote.pay_parts(&mut player, current)?;
    current["player"] = player;
    if !frozen.is_empty() {
        crate::collection::freeze_copper(state, pkg, now, frozen.len() as i64)?;
    }
    if gold_cost > 0 {
        run_counter_add(state, &["goldSpent"], gold_cost);
    }
    crate::ext::ext_set(state, REDRAWS, json!(used + 1))?;
    run_counter_add(state, &["bandProgress", "redraws"], 1);
    current["module"]["copper"]["redrawCost"] = json!(next_cost);
    current["module"]["copper"]["redrawFreezeCnt"] = json!(frozen.len());
    let event = draw_event(seq, &result);
    let mut pending = PendingQueue::take(&mut current["player"]);
    pending.prepend(event);
    pending.install(&mut current["player"]);
    Ok(result)
}

fn settle_draw(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    coins: &BTreeMap<&str, Record<'_>>,
    current: &mut Value,
    event: &Value,
    now: i64,
) -> RuleResult {
    let draw = &event["content"]["drawCopper"];
    apply_draw_rewards(state, pkg, coins, current, draw, now)?;
    crate::rogue_5_battle::confirm_divine_draw(state, pkg, current, draw, now)?;
    run_counter_add(state, &["copperDraws"], 1);
    Ok(())
}

pub fn copper_command(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    command: &CopperCommand,
) -> RuleResult<CopperDraw> {
    RuleError::reject_if(current_theme(state).as_deref() != Some(THEME), "当前没有界园探索")?;
    let mut candidate = state.fork();
    let mut current = candidate.get(&["rlv2", "current"]).or_internal("界园状态缺失")?;
    let module = document(pkg, "Copper").or_internal("通宝内容缺失")?;
    let coins = records(&module, "CopperData");
    let mut result = CopperDraw::default();
    match command {
        CopperCommand::Redraw { freeze_indexes } => {
            let front = &current["player"]["pending"][0];
            RuleError::reject_if(divine::pending(&mut candidate, front), "事件投钱检定不能重投")?;
            if front["type"] == "DRAW_COPPER" {
                // 连投时先按旧钱盒结算上一次投钱，留钱不会在下一次重复触发。
                let event = remove_event(&mut current, "DRAW_COPPER")?;
                settle_draw(&mut candidate, pkg, &coins, &mut current, &event, now)?;
                current["player"]["state"] = json!("WAIT_MOVE");
            }
            result = prepare_redraw(
                &mut candidate,
                pkg,
                &module,
                &coins,
                &mut current,
                freeze_indexes,
                now,
            )?;
        }
        CopperCommand::ConfirmDraw => {
            let event = remove_event(&mut current, "DRAW_COPPER")?;
            if divine::confirm(&mut candidate, pkg, &mut current, &event, now)? {
                candidate.save_part("buff", &current["buff"])?;
            } else {
                settle_draw(&mut candidate, pkg, &coins, &mut current, &event, now)?;
            }
        }
        CopperCommand::Change { index } => {
            let event = remove_event(&mut current, "CHANGE_COPPER")?;
            if !index.is_empty() {
                let proposed = event["content"]["changeCopper"]["newCopper"].as_str().or_internal("新通宝缺失")?;
                let id = copper_replacement(&module, proposed).unwrap_or(proposed);
                replace_coin(&mut candidate, pkg, &mut current, now, &coins, index, id)?;
            }
        }
        CopperCommand::Gild { choice, leave } => {
            let event = remove_event(&mut current, "GILD_COPPER")?;
            let index = event["index"].str_or_empty();
            let path = &["rlv2", "run", "copperGild", index];
            let mut action = crate::ext::ext_get(&mut candidate, path).or_internal("筹谋场景记录缺失")?;
            crate::ext::ext_remove(&mut candidate, path)?;
            if *leave {
                // 取消选钱只返回原幕，真正离开节点时才处理层尾和最后一烛。
                let origin = action["origin"].take();
                RuleError::internal_if(origin["type"] != "SCENE", "筹谋原场景缺失")?;
                let mut pending = PendingQueue::take(&mut current["player"]);
                pending.prepend(origin);
                pending.resume(&mut current["player"]);
                candidate.save_part("player", current["player"].take())?;
                *state = candidate;
                return Ok(result);
            } else {
                let gild = &event["content"]["gildCopper"];
                let cost = gild["cost"].i64_or_zero().max(0);
                RuleError::reject_if(current["player"]["property"]["gold"].i64_or_zero() < cost, "源石锭不足")?;
                let id = gild["type"].as_str();
                let mut rng = SeededRng::new(random::keyed(&mut candidate, &current, "copper-gild", index));
                let detail = common::theme_detail(pkg, THEME)?;
                let bag = current["module"]["copper"]["bag"].as_object_mut().or_internal("通宝钱盒缺失")?;
                let change_all = action["all"].as_bool() == Some(true);
                let indexes = if change_all {
                    bag.keys().cloned().collect::<Vec<_>>()
                } else {
                    vec![choice
                        .as_deref().filter(|k| bag.contains_key(*k)).or_bad_request("请选择通宝")?
                        .to_owned()]
                };
                let mut changed = Vec::new();
                for index in indexes {
                    let item = &mut bag[&index];
                    let old = item["id"].as_str().or_internal("钱盒缺少通宝编号")?;
                    if !change_all {
                        let row = detail.dict_record("Items", old).or_internal("通宝缺少物品配置")?;
                        RuleError::reject_if(!row.require_bool("CanSacrifice")?, "该通宝不能单独附着品相")?;
                    }
                    let variants = gilded_variants(&detail, &coins, old, id, now)?;
                    if !variants.is_empty() {
                        let next = variants[rng_below(&mut rng, variants.len())];
                        item["id"] = json!(next);
                        item["isDrawn"] = json!(false);
                        changed.push(&coins[next]);
                    }
                }
                RuleError::reject_if(changed.is_empty(), "没有可以附着该品相的通宝")?;
                add_property_i64(&mut current["player"], "gold", -cost);
                if cost > 0 {
                    run_counter_add(&mut candidate, &["goldSpent"], cost);
                }
                for coin in changed {
                    coin_gained(&mut candidate, pkg, coin, &mut current, now, CoinReceipt::Used)?;
                }
                // 后续价格逐次提高，应用本次花费及品相效果后再判断可选性。
                let next_scene = action["nextScene"].as_str().or_internal("筹谋续幕缺失")?;
                let seq = next_event_index(&mut candidate)?;
                let continuation = crate::choice::chain_scene_event(crate::catalog::loaded(pkg)?.menus(),
                    &detail, &current, &current["player"], next_scene, seq,
                )?;
                let mut pending = PendingQueue::take(&mut current["player"]);
                pending.prepend(continuation);
                pending.resume(&mut current["player"]);
            }
        }
    }
    publish(&mut candidate, pkg, current, now, &coins)?;
    *state = candidate;
    Ok(result)
}

pub(super) fn replace_coin(
    state: &mut PlayerState, pkg: &crate::Context<'_>, current: &mut Value, now: i64,
    coins: &BTreeMap<&str, Record<'_>>, index: &str, id: &str,
) -> RuleResult {
    let item = current
        .pointer_mut("/module/copper/bag")
        .and_then(Value::as_object_mut)
        .and_then(|bag| bag.get_mut(index)).or_bad_request("通宝不存在")?;
    let coin = coins.get(id).or_internal("通宝内容缺失")?;
    let lost = std::mem::replace(item, coin_instance(pkg, coin, id, now));
    coin_lost(state, pkg, coins, current, &lost, now)?;
    for item in current["module"]["copper"]["bag"].as_object_mut().unwrap().values_mut() {
        let Some(row) = item["id"].as_str().and_then(|id| coins.get(id)) else { continue };
        for buff in coin_buffs(pkg, row) {
            if buff.key == "copper_unlock_layer" && buff.text("trig_layer").as_deref() == Some("COPPER_CHANGE") {
                advance_layer(item, &buff);
            }
        }
    }
    coin_gained(state, pkg, coin, current, now, CoinReceipt::Added)?;
    let change_rewards = held_buffs(pkg, current)
        .into_iter()
        .filter(|buff| buff.key == "copper_change_reward");
    apply_reward_buffs(state, pkg, current, change_rewards, 0, now)?;
    Ok(())
}

pub(super) fn publish(
    state: &mut PlayerState, pkg: &Package, mut current: Value, now: i64, coins: &BTreeMap<&str, Record<'_>>,
) -> RuleResult {
    PendingQueue::take(&mut current["player"]).resume(&mut current["player"]);
    let owned = lucky_counts(pkg, &current, None, false);
    if let Some(bag) = current["module"]["copper"]["bag"].as_object_mut() {
        for item in bag.values_mut() {
            let Some(coin) = item["id"].as_str().and_then(|id| coins.get(id)) else { continue };
            for buff in coin_buffs(pkg, coin) {
                if buff.key == "copper_unlock_layer" && buff.text("trig_layer").as_deref() == Some("COPPER_OWN") {
                    let count = buff.text("lucky_level").and_then(|kind| owned.get(kind.as_str()).copied()).unwrap_or(0);
                    let min = buff.num("min").unwrap_or_default() as i64;
                    let max = buff.num("max").unwrap_or_default() as i64;
                    item["layer"] = json!(count.max(min).min(max));
                }
            }
        }
    }
    crate::rogue_5_battle::update_copper_owned(pkg, &mut current);
    let map_before = current["map"].clone();
    project_node_refresh(pkg, &mut current);
    if current["map"] != map_before {
        state.save_part("map", current["map"].take())?;
    }
    state.save_part("player", current["player"].take())?;
    state.save_part("module", current["module"].take())?;
    state.save_part("inventory", current["inventory"].take())?;
    crate::rogue_5_progress::update_challenge(state, pkg)?;
    crate::endbook::note_current_scene(state, pkg, now)?;
    Ok(())
}

fn remove_event(current: &mut Value, kind: &str) -> RuleResult<Value> {
    let player = &mut current["player"];
    let mut pending = PendingQueue::take(player);
    let event = pending.pop_front(kind)?;
    pending.install(player);
    Ok(event)
}
