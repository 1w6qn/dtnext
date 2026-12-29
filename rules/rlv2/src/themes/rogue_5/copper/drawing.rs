use super::bag::{copper_rules, exclusive_group, initial_bag};
use super::nodes::advance_layer;
use super::rewards::record_noninitial_coin;
use super::wrath::gain_floor_wrath;
use super::*;

pub(super) fn redraw_cost(pkg: &Package,current: &Value, used: i64) -> Option<i64> {
    if used == 0 { return Some(0); }
    let difficulty = difficulty_effects::current(pkg,current);
    let stage = usize::try_from(difficulty.count("copper.redrawSurcharge")).ok()?;
    let costs = copper_rules(pkg)?["redraw"].get(stage)?.as_array()?;
    let index = usize::try_from(used.checked_sub(1)?).ok()?.min(costs.len().checked_sub(1)?);
    costs.get(index)?.as_i64().filter(|cost|*cost>=0)
}

pub(super) fn draw_count(module: &Record<'_>, current: &Value) -> RuleResult<usize> {
    let consts = module.table("ModuleConsts").or_internal("通宝常量缺失")?;
    let inventory = &current["inventory"]["consumable"];
    let count = 3
        + inventory["rogue_5_draw_number"].i64_or_zero()
        + inventory["rogue_5_copper_draw_num"].i64_or_zero();
    Ok(count
        .max(consts.require_i64("CopperDrawMinNum")?)
        .min(consts.require_i64("CopperDrawMaxNum")?)
        .max(0) as usize)
}

pub(super) fn drawable(detail: &Record<'_>, item: &Value) -> bool {
    let Some(id) = item["id"].as_str() else { return false };
    // The exclusion belongs to the native coin copy, including exchange
    // aliases and gilded editions, not to a spelling of the original ID.
    !detail.dict_record("Items", id).and_then(|row| row.nonempty_str("Usage"))
        .is_some_and(|usage| usage.contains("不会被投出"))
}

fn exchange_coins(
    pkg: &Package,
    coins: &BTreeMap<&str, Record<'_>>,
    bag: &mut Map<String, Value>,
    pools: BTreeMap<String, String>,
    rng: &mut SeededRng,
    result: &mut CopperDraw,
) -> RuleResult {
    if pools.is_empty() { return Ok(()) }
    // 本次换出的通宝不占用唯一组，留钱和已选中的新通宝仍占用。
    let mut occupied = bag.iter()
        .filter(|(index, _)| !pools.contains_key(*index))
        .filter_map(|(_, item)| exclusive_group(coins.get(item["id"].as_str()?)?))
        .collect::<BTreeSet<_>>();
    for (index, pool) in pools {
        let item = &mut bag[&index];
        let old = item["id"].as_str().or_internal("钱盒缺少通宝编号")?;
        let next = coins.get_key_value(pool.as_str()).map(|(&id, _)| id)
            .or_else(|| random_coin(pkg, coins, &pool, &mut occupied, rng))
            .or_internal("通宝变化缺少可用候选")?;
        result.exchange_info.push(json!({"cost": old, "gain": next}));
        *item = coin_instance(pkg, &coins[next], next, item["ts"].i64_or_zero());
    }
    Ok(())
}

pub(super) fn draw(
    pkg: &Package,
    module: &Record<'_>,
    coins: &BTreeMap<&str, Record<'_>>,
    current: &mut Value,
    frozen: &BTreeSet<&str>,
    sky: bool,
    random_seed: u64,
) -> RuleResult<CopperDraw> {
    let count = draw_count(module, current)?;
    let detail = pkg.rogue_detail(THEME).or_internal("界园主题缺失")?;
    let extra_prob = held_buffs(pkg, current).into_iter()
        .filter(|buff| buff.key == "copper_pop_out_prob_base")
        .filter_map(|buff| buff.num("prob")).sum::<f64>();
    let bag = current["module"]["copper"]["bag"].as_object_mut().or_internal("通宝钱盒缺失")?;
    let mut rng = SeededRng::new(random_seed);
    let mut result = CopperDraw::default();
    // 留钱既未回盒也没有重新投出。先读取整批触发条件，再替换实例，避免依赖槽位遍历顺序。
    let returning_pool = bag.iter()
        .filter(|(index, item)| drawn(item) && !frozen.contains(index.as_str()))
        .filter_map(|(_, item)| coins.get(item["id"].as_str()?))
        .flat_map(|coin| coin_buffs(pkg, coin))
        .find(|buff| buff.key == "copper_exchange_cond"
            && buff.text("trig_type").as_deref() == Some("PUT_BACK")
            && buff.num("is_drawn") == Some(1.0))
        .and_then(|buff| buff.text("id"));
    let mut exchanges = BTreeMap::new();
    for (index, item) in bag.iter_mut() {
        let freeze = frozen.contains(index.as_str());
        if freeze {
            result.hit_reason.insert(index.clone(), 2);
            result.copper.push(index.clone());
        } else if drawn(item) {
            let coin = item["id"].as_str().and_then(|id| coins.get(id)).or_internal("钱盒记录了未知通宝")?;
            let buffs = coin_buffs(pkg, coin);
            if buffs.iter().any(|buff| buff.key == "copper_clear_count_down") {
                item["countDown"] = json!(0);
            }
            let exchange = returning_pool.clone().or_else(|| {
                buffs.iter()
                    .find(|buff| buff.key == "copper_exchange"
                        && buff.text("trig_type").as_deref() == Some("PUT_BACK"))
                    .and_then(|buff| buff.text("id"))
            });
            if let Some(pool) = exchange {
                exchanges.insert(index.clone(), pool);
            }
        }
        item["isDrawn"] = json!(freeze);
    }
    exchange_coins(pkg, coins, bag, exchanges, &mut rng, &mut result)?;
    let slots = bag
        .iter()
        .filter(|(index, item)| !frozen.contains(index.as_str()) && drawable(&detail, item))
        .map(|(index, _)| index.clone())
        .collect::<Vec<_>>();
    let draw_count = count.saturating_sub(frozen.len());
    for index in pick_n(rng.next_f64().to_bits(), &slots, draw_count) {
        result.hit_reason.insert(index.clone(), 0);
        result.copper.push(index);
    }
    for index in slots {
        if result.hit_reason.contains_key(&index) {
            continue;
        }
        let id = bag[&index]["id"].str_or_empty();
        let extra = coins
            .get(id)
            .into_iter()
            .flat_map(|coin| coin_buffs(pkg, coin))
            .filter(|buff| buff.key == "copper_pop_out_prob")
            .any(|buff| rng_chance(&mut rng, buff.num("prob").unwrap_or(0.0)));
        if extra || (extra_prob > 0. && rng_chance(&mut rng, extra_prob)) {
            result.hit_reason.insert(index.clone(), 1);
            result.copper.push(index);
        }
    }
    let mut undrawn_pool = None;
    for index in &result.copper {
        let item = &mut bag[index];
        if !drawn(item) {
            item["isDrawn"] = json!(true);
            let Some(coin) = item["id"].as_str().and_then(|id| coins.get(id)) else { continue };
            for buff in coin_buffs(pkg, coin) {
                if buff.text("trig_type").as_deref() != Some("TAKE_OUT") {
                    continue;
                }
                match buff.key.as_str() {
                    "copper_exchange_cond" if buff.num("is_drawn") == Some(0.0) => {
                        undrawn_pool = buff.text("id");
                    }
                    "copper_unlock_layer" if buff.text("trig_layer").is_none_or(|s| s == "TAKE_OUT") => {
                        advance_layer(item, &buff);
                    }
                    "copper_gain_count_down" if !sky => {
                        item["countDown"] = json!(buff.num("count").unwrap_or(1.) as i64);
                    }
                    _ => {}
                }
            }
        }
    }
    if let Some(pool) = undrawn_pool {
        let exchanges = bag.iter().filter(|(_, item)| !drawn(item))
            .map(|(index, _)| (index.clone(), pool.clone())).collect();
        exchange_coins(pkg, coins, bag, exchanges, &mut rng, &mut result)?;
    }
    let all_lucky = |lucky| {
        result.copper.len() >= 3
            && result.copper.iter().all(|index| {
                bag[index]["id"].as_str().and_then(|id| coins.get(id))
                    .is_some_and(|coin| has_lucky_level(pkg, coin, lucky))
            })
    };
    let result_kind = if all_lucky("HIGH") {
        "GOOD"
    } else if all_lucky("LOW") {
        "BAD"
    } else {
        "NORMAL"
    };
    result.divine_event_id = records(module, "CopperDivineData")
        .into_iter()
        .find(|(_, row)| {
            row.str("GroupId") == Some(DIVINE_GROUP)
                && row
                    .i64("ResultType")
                    .and_then(|v| pkg.enum_name("enum__Torappu_RoguelikeCopperDivineResultType", v))
                    == Some(result_kind)
        })
        .map(|(id, _)| id.to_owned())
        .unwrap_or_default();
    Ok(result)
}

pub(super) fn draw_event(seq: i64, result: &CopperDraw) -> Value {
    pending_event("DRAW_COPPER", seq, json!({"drawCopper": result}))
}

pub(super) fn record_exchanges(
    state: &mut PlayerState, pkg: &Package, coins: &BTreeMap<&str, Record<'_>>, result: &CopperDraw,
) -> RuleResult {
    for exchange in &result.exchange_info {
        let coin = exchange["gain"].as_str().and_then(|id| coins.get(id))
            .or_internal("变化后的通宝缺少配置")?;
        record_coin(state, coin)?;
        record_noninitial_coin(state, pkg, coin);
    }
    Ok(())
}

pub(crate) fn enter_floor(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    now: i64,
    floor: i64,
) -> RuleResult<Value> {
    let module = document(pkg, "Copper").or_internal("通宝内容缺失")?;
    let coins = records(&module, "CopperData");
    initial_bag(state, pkg, current, &coins, now)?;
    crate::ext::ext_set(state, REDRAWS, json!(0))?;
    current["module"]["copper"]["redrawCost"] = json!(0);
    current["module"]["copper"]["redrawFreezeCnt"] = json!(0);
    let freeze = native_growth::run(state, pkg, THEME, Growth::KeepCopper) > 0;
    current["module"]["copper"]["redrawFreeze"] = json!(freeze);
    gain_floor_wrath(state, pkg, current, floor)?;
    draw_for_transition(state, pkg, current, now, &format!("floor|{floor}"))
}

pub(crate) fn draw_for_transition(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    now: i64,
    transition: &str,
) -> RuleResult<Value> {
    let module = document(pkg, "Copper").or_internal("通宝内容缺失")?;
    let coins = records(&module, "CopperData");
    initial_bag(state, pkg, current, &coins, now)?;
    current["module"]["copper"]["redrawFreezeCnt"] = json!(0);
    let seq = next_event_index(state)?;
    let roll = random::keyed(state, current, "copper-draw", &format!("{transition}|{seq}"));
    let result = draw(
        pkg,
        &module,
        &coins,
        current,
        &BTreeSet::new(),
        transition == "sky-enter",
        roll,
    )?;
    record_exchanges(state, pkg, &coins, &result)?;
    Ok(draw_event(seq, &result))
}
