use super::*;

fn can_alchemy(current: &Value) -> bool {
    current
        .pointer(SLOT)
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|slots| slots.values())
        .filter(|fragment| fragment["used"].as_bool() != Some(true))
        .take(2)
        .count()
        == 2
}

pub(crate) fn open_alchemy(current: &Value, index: i64) -> Value {
    pending_event("ALCHEMY", index, json!({
        "alchemy": {"canAlchemy": can_alchemy(current), "isEnd": false}
    }))
}

pub(crate) fn write_current(state: &mut PlayerState, mut current: Value) -> RuleResult {
    for section in [
        "player",
        "map",
        "troop",
        "inventory",
        "module",
        "record",
        "buff",
    ] {
        if state.get(&["rlv2", "current", section]).as_ref() != current.get(section) {
            state.set_value(&["rlv2", "current", section], current[section].take())?;
        }
    }
    Ok(())
}

pub(crate) fn selected_items(current: &Value, id: &str, kind: &str) -> bool {
    current["inventory"][kind]
        .as_object()
        .is_some_and(|items| items.values().any(|item| item["id"].as_str() == Some(id)))
}

pub(crate) fn reward_candidates(
    pkg: &Package,
    current: &Value,
    unavailable: &BTreeSet<&str>,
    tier: i64,
    count: usize,
    rng: &mut SeededRng,
) -> RuleResult<Vec<Value>> {
    let mut candidates = relic_candidates(pkg, unavailable, tier..=tier)?;
    let mut items = Vec::new();
    for _ in 0..count.min(candidates.len()) {
        let index = crate::rogue_4_challenge::choose_relic(pkg, current, &candidates, rng);
        items.push(json!({"id": candidates.remove(index), "count": 1}));
    }
    Ok(items)
}

pub(crate) fn ordinary_relic(id: &str) -> bool {
    // PRTS《想象实体图鉴》列有指定事件、分队、结局、诡谲断章或难度的专属来源。
    match id.strip_prefix("rogue_4_relic_") {
        Some("legacy_171" | "legacy_187" | "fight_23" | "fight_29" | "explore_2"
            | "explore_3" | "explore_5" | "explore_6" | "explore_7" | "explore_8") => false,
        Some(suffix) => !suffix.starts_with("final_")
            && !suffix.starts_with("encounter_") && !suffix.starts_with("curse_"),
        None => false,
    }
}

pub(crate) fn relic_candidates<'a>(
    pkg: &'a Package,
    unavailable: &BTreeSet<&str>,
    rarities: std::ops::RangeInclusive<i64>,
) -> RuleResult<Vec<&'a str>> {
    let detail = pkg.rogue_detail(THEME).or_bad_request("缺少萨卡兹主题数据")?;
    let rows = detail.list("Items").or_bad_request("缺少主题物品表")?;
    Ok(dtnext_data::record::key_values(Some(rows))
        .filter_map(|(id, item)| {
            (content::item_type_name(&item) == Some("RELIC")
                && item.i64("Rarity").is_some_and(|rarity| rarities.contains(&rarity))
                && !unavailable.contains(id)
                && ordinary_relic(id))
            .then_some(id)
        })
        .collect())
}

fn alchemy_tier(recipe: &Record<'_>) -> RuleResult<AlchemyPool> {
    match recipe.enum_name("PoolRarity", "enum__Torappu_AlchemyPoolRarityType") {
        Some("NORMAL") => Ok(AlchemyPool::Ordinary),
        Some("RARE") => Ok(AlchemyPool::Advanced),
        Some("SUPER_RARE") => Ok(AlchemyPool::Rare),
        _ => Err(RuleError::bad_request("原包解读配方没有有效的收藏品池档")),
    }
}

fn alchemy_items(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    slots: [&Value; 2],
    rng: &mut SeededRng,
) -> RuleResult<(Vec<Value>, bool, bool)> {
    let table = table(pkg).or_bad_request("缺少思绪数据")?;
    let detail = pkg.rogue_detail(THEME).or_bad_request("缺少萨卡兹主题数据")?;
    let [first, second] = slots.map(|slot| slot["id"].as_str().or_internal("思绪编号缺失"));
    let ids = [first?, second?];
    if let Some(formulas) = table.list("AlchemyFormulaData") {
        for row in formulas.records().filter_map(|entry| entry.table("Value")) {
            let ingredients = some_or!(row.list("FragmentIds"), continue);
            let pair = [ingredients.str(0), ingredients.str(1)];
            let actual = ids.map(Some);
            if ingredients.len() == 2 && (pair == actual || pair == [actual[1], actual[0]]) {
                let id = row.nonempty_str("RewardId").or_internal("固定解读配方缺少奖励编号")?;
                let count = row.i64("RewardCount").filter(|n| *n > 0)
                    .or_internal("固定解读配方奖励数量无效")?;
                let kind = row.i64("RewardItemType").or_internal("固定解读配方缺少原包类别")?;
                RuleError::reject_if(detail.dict_record("Items", id).and_then(|item| item.i64("Type")) != Some(kind),
                    "固定解读配方与当前原包物品类型不匹配；未扣除思绪")?;
                let id = crate::content::effective_relic_id(pkg, current, id);
                return Ok((vec![json!({"id":id,"count":count})], false, false));
            }
        }
    }
    let types = [fragment_kind(pkg, ids[0])?, fragment_kind(pkg, ids[1])?];
    let value: i64 = slots.iter().filter_map(|slot| slot["value"].as_i64()).sum();
    let rank = if value >= 6 {
        3
    } else if value >= 4 {
        2
    } else {
        1
    };
    let threshold = [0, 0, 8, 18][rank as usize];
    let recipes = table.list("AlchemyData").or_bad_request("缺少解读配方")?;
    let mut selected = None;
    for entry in recipes.records() {
        let row = entry.table("Value").or_internal("解读配方缺失")?;
        if row.require_i64("FragmentSquareSum")? != threshold { continue; }
        let kinds = row.list("FragmentTypeList").or_internal("解读配方缺少思绪类型")?;
        let pair = [kinds.i64(0).or_internal("解读配方首项类型无效")?, kinds.i64(1).or_internal("解读配方次项类型无效")?];
        if pair == types || pair == [types[1], types[0]] {
            selected = Some(row);
            break;
        }
    }
    let row = selected.or_bad_request("这两缕思绪无法解读")?;
    let recipe = if let Some(id) = row.nonempty_str("OverrideRecipeId").filter(|_| {
        dtnext_data::record::strings(row.list("OverrideConditionBandIds"))
            .any(|id| selected_items(current, id, "relic"))
    }) {
        dict_entry(recipes, id).or_bad_request("原包缺少已激活的解读替代配方")?
    } else {
        row
    };
    let relic = f64::from(recipe.require_f32("RelicProp")?);
    let shield = f64::from(recipe.require_f32("ShieldProp")?);
    let hope = f64::from(recipe.require_f32("PopulationProp")?);
    let total = relic + shield + hope;
    RuleError::reject_if(
        [relic, shield, hope].into_iter().any(|p| !(0.0..=1.0).contains(&p))
            || (total - 1.0).abs() > 1e-6,
        "原包解读三类概率无效；未扣除思绪",
    )?;
    use crate::rogue_4_weights;
    let relic_plan = if relic > 0.0 {
        let pool = alchemy_tier(&recipe)?;
        let wants_two = recipe.list("FragmentTypeList")
            .is_some_and(|kinds| kinds.i64(0) == Some(WISH) && kinds.i64(1) == Some(WISH));
        let count = if wants_two { 2 } else { 1 };
        let unavailable = unavailable(state, &detail, current, THEME);
        let eligible = relic_candidates(pkg, &unavailable, 2..=4)?;
        let normal = rogue_4_weights::alchemy_candidates(pkg, &eligible, pool, count)?;
        let special = if crate::rogue_4_upgrade::unlocked(current, "ALCHEMY", "node_update_11") {
            Some(rogue_4_weights::alchemy_candidates(pkg, &eligible, AlchemyPool::Ssr, 2)?)
        } else {
            None
        };
        Some((pool, count, normal, special))
    } else {
        None
    };
    let stabilized = crate::rogue_4_upgrade::unlocked(current, "ALCHEMY", "node_update_13");
    let era_fail = crate::rogue_4_era::philosophy(current).map_or(0, |phase| [5, 10, 15][phase]);
    let failure = if stabilized { 2 } else { 5 } + era_fail;
    if rng_below(rng, 100) < failure {
        return Ok((vec![json!({"id":"rogue_4_fragment_D_15","count":1})], false, true));
    }
    // The native fields specify the class as a single categorical outcome, not
    // independent probabilities. Normalise only the f32 storage rounding.
    let roll = rng.next_f64() * total;
    if roll < relic {
        let (pool, regular_count, normal, special) = relic_plan
            .or_bad_request("本次解读抽到原包缺少的收藏品池；未扣除思绪")?;
        let improved = crate::rogue_4_upgrade::unlocked(current, "ALCHEMY", "node_update_15");
        let (mut candidates, count, pool) = match special {
            Some(candidates) if rng_below(rng, 100) < if improved { 25 } else { 10 } => (candidates, 2, AlchemyPool::Ssr),
            _ => (normal, regular_count, pool),
        };
        let mut items = Vec::with_capacity(count);
        for _ in 0..count {
            let index = rogue_4_weights::alchemy_relic_index(pkg, current, &candidates, pool, rng)?;
            let id = crate::content::effective_relic_id(pkg, current, candidates.remove(index));
            items.push(json!({"id":id,"count":1}));
        }
        return Ok((items, pool == AlchemyPool::Ssr, false));
    }
    use crate::economy::NativeResource;
    let (resource, count) = if roll < relic + shield {
        (NativeResource::Shield, rank * crate::rogue_4_challenge::alchemy_shield_multiplier(current))
    } else {
        (NativeResource::Hope, rank)
    };
    let id = resource.require(&detail)?;
    Ok((vec![json!({"id":id,"count":count})], false, false))
}

pub fn alchemy(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    leave: bool,
    indices: &[String],
) -> RuleResult<Vec<Value>> {
    state.try_update(|candidate| alchemy_inner(candidate, pkg, now, leave, indices))
}

fn alchemy_inner(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    leave: bool,
    indices: &[String],
) -> RuleResult<Vec<Value>> {
    let mut current = current(state)?;
    RuleError::reject_if(current["player"]["pending"][0]["type"].as_str() != Some("ALCHEMY"), "当前没有去伪存真事件")?;
    if leave {
        crate::ext::ext_remove(state, &["rlv2", "run", "sarkaz", "philosophyBlocked"])?;
        let detail = pkg.rogue_detail(THEME).or_bad_request("缺少萨卡兹主题数据")?;
        let mut player = current["player"].clone();
        let mut pending = PendingQueue::take(&mut player);
        let event = pending.remove_at(0);
        pending.install(&mut player);
        let event_index = event["index"].str_or_empty();
        let advance = advance_after_node_leave(
            state,
            pkg,
            now,
            THEME,
            &detail,
            &mut current,
            &mut player,
            event_index,
        )?;
        player["state"] = json!(advance.next_state);
        let mut pending = PendingQueue::take(&mut player);
        pending.extend(advance.events);
        pending.install(&mut player);
        current["player"] = player;
        write_current(state, current)?;
        return Ok(advance.pushes);
    }
    if crate::ext::ext_get(state, &["rlv2", "run", "sarkaz", "philosophyBlocked"])
        .is_some_and(|index| index == current["player"]["pending"][0]["index"])
    {
        return Err(RuleError::bad_request("迷失于哲学年代，无法在此处解读"));
    }
    let [first, second] = indices else {
        return Err(RuleError::bad_request("解读需要两缕思绪"));
    };
    RuleError::reject_if(first == second, "请选择两缕不同的思绪实例")?;
    let slots = [active(&current, first)?, active(&current, second)?];
    let event = next_event_index(state)?;
    let mut pair = [first.as_str(), second.as_str()];
    pair.sort_unstable();
    let source_event = current["player"]["pending"][0]["index"].str_or_empty();
    let mut rng = SeededRng::new(crate::random::keyed(
        state, &current, "alchemy", &format!("{source_event}|{event}|{}|{}", pair[0], pair[1]),
    ));
    let (items, ssr, failed) = alchemy_items(state, pkg, &current, slots, &mut rng)?;
    consume(&mut current, [first.as_str(), second.as_str()]);
    let extra = pkg.rogue_detail(THEME)
        .and_then(|detail| crate::economy::NativeResource::Gold.id(&detail))
        .map_or(0, |gold| {
            buffs(pkg, &current)
                .filter(|buff| buff.key == "alchemy_extra_reward" && buff.label_value("id") == Some(gold))
                .filter_map(|buff| buff.num("count").map(|count| count as i64))
                .sum()
        });
    add_property_i64(&mut current["player"], "gold", extra);
    run_counter_add(state, &["sarkaz", "alchemy"], 1);
    run_counter_add(state, &["sarkaz", "goldGained"], extra);
    let mut pending = PendingQueue::take(&mut current["player"]);
    pending.prepend(pending_event("ALCHEMY_REWARD", event, json!({
        "alchemyReward": {"items":items, "isSSR":ssr, "isFail":failed}
    })));
    pending.publish(&mut current["player"]);
    write_current(state, current)?;
    if extra > 0 {
        crate::rogue_4_challenge::update(state, pkg)?;
    }
    Ok(Vec::new())
}

pub fn alchemy_reward(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    index: i64,
) -> RuleResult<Vec<Value>> {
    let mut current = current(state)?;
    RuleError::reject_if(current["player"]["pending"][0]["type"].as_str() != Some("ALCHEMY_REWARD"), "当前没有待领取的解读结果")?;
    let item = usize::try_from(index)
        .ok()
        .and_then(|index| {
            current["player"]["pending"][0]["content"]["alchemyReward"]["items"].get(index)
        }).cloned().or_bad_request("解读奖励序号无效")?;
    let detail = pkg.rogue_detail(THEME).or_bad_request("缺少萨卡兹主题数据")?;
    let mut player = current["player"].take();
    let mut pending = PendingQueue::take(&mut player);
    pending.remove_at(0);
    pending.install(&mut player);
    let pushes = RunRewards::new(pkg, THEME, &detail, now).item(state, &mut player, &mut current, &item)?;
    let mut pending = PendingQueue::take(&mut player);
    if let Some(next) = pending.get_mut(0).filter(|next| next["type"] == "ALCHEMY") {
        next["content"]["alchemy"]["canAlchemy"] = json!(can_alchemy(&current));
    }
    pending.install(&mut player);
    current["player"] = player;
    write_current(state, current)?;
    Ok(pushes)
}
