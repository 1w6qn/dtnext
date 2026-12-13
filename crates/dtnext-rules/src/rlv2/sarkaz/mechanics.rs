use super::super::*;

pub(in crate::rlv2) const THEME: &str = "rogue_4";
pub(in crate::rlv2) const IDEA: &str = "rogue_4_fragment_I_1";
pub(in crate::rlv2) const EV_ALCHEMY: i64 = 131_072;
pub(in crate::rlv2) const INSPIRATION: i64 = 1;
pub(in crate::rlv2) const WISH: i64 = 2;
pub(in crate::rlv2) const IDEA_TYPE: i64 = 3;

const SLOT: &str = "/module/fragment/fragments";
const FRAGMENT: &[&str] = &["rlv2", "current", "module", "fragment"];
const TINMAN: &str = "char_4151_tinman";

pub(in crate::rlv2) fn table(pkg: &Package) -> Option<Record<'_>> {
    pkg.record(RLV2_TABLE, RLV2_MODULES, THEME)?
        .table("Fragment")
}

fn definition<'a>(pkg: &'a Package, id: &str) -> Option<Record<'a>> {
    dict_entry(table(pkg)?.list("FragmentData")?, id)
}

pub(in crate::rlv2) fn dict_entry<'a>(rows: dtnext_data::List<'a>, id: &str) -> Option<Record<'a>> {
    rows.find_by_str("Key", id)?
        .table("Value")
}

fn fragment_kind(pkg: &Package, id: &str) -> i64 {
    definition(pkg, id)
        .and_then(|row| row.i64("Type"))
        .unwrap_or(0)
}

pub(in crate::rlv2) fn random_fragment(
    pkg: &Package,
    kind: Option<i64>,
    rng: &mut SeededRng,
) -> Option<String> {
    let list = table(pkg)?.list("FragmentData")?;
    let pool: Vec<_> = (0..list.len())
        .filter_map(|index| list.table(index)?.table("Value"))
        .filter(|row| kind.is_none_or(|kind| row.i64("Type") == Some(kind)))
        .filter_map(|row| row.str("Id"))
        // 结局、特殊事件、失败副产物及固定解读产物有独立来源。
        .filter(|id| {
            !matches!(
                *id,
                "rogue_4_fragment_D_01"
                    | "rogue_4_fragment_D_02"
                    | "rogue_4_fragment_D_15"
                    | "rogue_4_fragment_D_20"
                    | "rogue_4_fragment_D_21"
                    | "rogue_4_fragment_D_22"
                    | "rogue_4_fragment_F_03"
                    | "rogue_4_fragment_F_06"
                    | "rogue_4_fragment_F_08"
                    | "rogue_4_fragment_F_11"
                    | "rogue_4_fragment_F_14"
                    | "rogue_4_fragment_F_17"
                    | "rogue_4_fragment_F_19"
                    | "rogue_4_fragment_F_22"
                    | "rogue_4_fragment_F_24"
                    | "rogue_4_fragment_F_27"
                    | "rogue_4_fragment_F_28"
            )
        })
        .collect();
    (!pool.is_empty()).then(|| pool[rng_below(rng, pool.len())].to_owned())
}

pub(in crate::rlv2) fn limit_bonus(current: &mut Value, amount: i64) {
    let fragment = &mut current["module"]["fragment"];
    let limit = fragment["limitWeight"].as_i64().unwrap_or(5);
    let limit = limit.saturating_add(amount).max(0);
    fragment["limitWeight"] = json!(limit);
    fragment["overWeight"] = json!(limit.saturating_mul(3) / 2);
}

pub(in crate::rlv2) fn total_weight(current: &Value) -> i64 {
    current
        .pointer(SLOT)
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|fragments| fragments.values())
        .filter(|fragment| fragment["used"].as_bool() != Some(true))
        .filter_map(|fragment| fragment["weight"].as_i64())
        .sum()
}

pub(in crate::rlv2) fn update_weight(current: &mut Value) {
    current["module"]["fragment"]["totalWeight"] = json!(total_weight(current));
}

fn weight_changes(pkg: &Package, current: &Value) -> [i64; 4] {
    let mut changes = [0, 0, 0, super::super::sarkaz_era::idea_weight_add(current)];
    for buff in buffs(pkg, current).filter(|buff| buff.key == "change_fragment_type_weight") {
        let kind = match buff.text("type").as_deref() {
            Some("INSPIRATION") => INSPIRATION,
            Some("WISH") => WISH,
            Some("IDEA") => IDEA_TYPE,
            _ => continue,
        };
        changes[kind as usize] += buff.num("change").unwrap_or(0.0) as i64;
    }
    changes
}

fn effective_weight(row: &Record<'_>, changes: &[i64; 4]) -> i64 {
    let kind = row.i64("Type").unwrap_or(0) as usize;
    (row.i64("Weight").unwrap_or(0) + changes.get(kind).copied().unwrap_or(0)).max(0)
}

pub(in crate::rlv2) fn refresh_fragment_weights(pkg: &Package, current: &mut Value) {
    let changes = weight_changes(pkg, current);
    if let Some(slots) = current.pointer_mut(SLOT).and_then(Value::as_object_mut) {
        for slot in slots.values_mut().filter(|slot| slot["used"].as_bool() != Some(true)) {
            if let Some(row) = slot["id"].as_str().and_then(|id| definition(pkg, id)) {
                slot["weight"] = json!(effective_weight(&row, &changes));
            }
        }
    }
    update_weight(current);
}

pub(in crate::rlv2) fn add_fragment(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    id: &str,
    now: i64,
) -> Result<String, RuleError> {
    let row = definition(pkg, id).ok_or_else(|| RuleError::bad_request("未知思绪"))?;
    let weight = effective_weight(&row, &weight_changes(pkg, current));
    let slots = current
        .pointer_mut(SLOT)
        .and_then(Value::as_object_mut)
        .ok_or_else(|| RuleError::bad_request("当前对局没有思绪背包"))?;
    let index = next_slot_index(slots.keys(), "f_", 1);
    slots.insert(index.clone(), json!({
        "index": index, "id": id, "used": false, "ts": now,
        "weight": weight, "value": row.i64("Value").unwrap_or(0), "ei": -1,
    }));
    update_weight(current);
    if current["game"]["mode"].as_str() == Some("NORMAL") {
        state.set_value(
            &["rlv2", "outer", THEME, "collect", "fragment", id],
            json!({"state":2,"progress":null}),
        )?;
    }
    Ok(index)
}

fn active(current: &Value, index: &str) -> Result<Value, RuleError> {
    current
        .pointer(SLOT)
        .and_then(|slots| slots.get(index))
        .filter(|fragment| fragment["used"].as_bool() != Some(true))
        .cloned()
        .ok_or_else(|| RuleError::bad_request("没有这缕可用思绪"))
}

fn consume(current: &mut Value, index: &str) {
    current["module"]["fragment"]["fragments"][index]["used"] = json!(true);
    update_weight(current);
}

pub(in crate::rlv2) fn consume_item(current: &mut Value, id: &str, amount: i64) -> Result<(), RuleError> {
    let mut choices: Vec<_> = current
        .pointer(SLOT)
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|slots| slots.iter())
        .filter(|(_, fragment)| {
            fragment["id"].as_str() == Some(id) && fragment["used"].as_bool() != Some(true)
        })
        .map(|(index, _)| index.clone())
        .collect();
    let amount = amount.max(0) as usize;
    if choices.len() < amount {
        return Err(RuleError::bad_request("构想不足"));
    }
    choices.sort_by_key(|index| index.strip_prefix("f_").and_then(|n| n.parse::<i64>().ok()));
    for index in choices.iter().take(amount) {
        consume(current, index);
    }
    Ok(())
}

pub(in crate::rlv2) fn current(state: &mut PlayerState) -> Result<Value, RuleError> {
    state
        .get(&["rlv2", "current"])
        .filter(|current| current["game"]["theme"].as_str() == Some(THEME))
        .ok_or_else(|| RuleError::bad_request("当前没有萨卡兹的无终奇语对局"))
}

fn check_pack_access(current: &Value) -> Result<(), RuleError> {
    if current["player"]["state"].as_str() == Some("WAIT_MOVE") {
        Ok(())
    } else {
        Err(RuleError::bad_request("当前无法调整思绪背包"))
    }
}

pub fn lose_fragment(
    state: &mut PlayerState,
    _pkg: &Package,
    _now: i64,
    index: &str,
) -> Result<Vec<Value>, RuleError> {
    let mut current = current(state)?;
    check_pack_access(&current)?;
    active(&current, index)?;
    consume(&mut current, index);
    state.set_value(FRAGMENT, current["module"]["fragment"].take())?;
    Ok(Vec::new())
}

pub(in crate::rlv2) fn buff_amount(pkg: &Package, current: &Value, key: &str, entry: &str) -> i64 {
    buffs(pkg, current)
        .filter(|buff| buff.key == key)
        .filter_map(|buff| buff.num(entry))
        .map(|amount| amount as i64)
        .sum()
}

pub(in crate::rlv2) fn buffs<'a>(pkg: &'a Package, current: &'a Value) -> impl Iterator<Item = RelicBuff> + 'a {
    current["inventory"]["relic"]
        .as_object()
        .into_iter()
        .flat_map(|relics| relics.values())
        .filter_map(|relic| relic["id"].as_str())
        .filter_map(|id| relic_buffs(pkg, THEME, id))
        .flatten()
}

pub fn use_inspiration(
    state: &mut PlayerState,
    pkg: &Package,
    _now: i64,
    index: &str,
) -> Result<Vec<Value>, RuleError> {
    let mut current = current(state)?;
    check_pack_access(&current)?;
    let slot = active(&current, index)?;
    let id = slot["id"].as_str().unwrap_or_default();
    if fragment_kind(pkg, id) != INSPIRATION
        || !current["module"]["fragment"]["currInspiration"].is_null()
    {
        return Err(RuleError::bad_request("当前无法使用这缕灵感"));
    }
    let ordinal =
        crate::ext::ext_get_i64(state, &["rlv2", "run", "sarkaz", "inspiration"]).unwrap_or(0);
    consume(&mut current, index);
    current["module"]["fragment"]["fragments"][index]["ei"] = json!(ordinal);
    current["module"]["fragment"]["currInspiration"] =
        json!({ "instId": index, "id": id, "ei": ordinal });
    let (limit, shield) = buffs(pkg, &current)
        .filter(|buff| buff.key == "inspiration_extra_reward")
        .fold((0, 0), |(limit, shield), buff| {
            let count = buff.num("count").unwrap_or(0.0) as i64;
            match buff.text("id").as_deref() {
                Some("rogue_4_max_weight") => (limit + count, shield),
                Some("rogue_4_shield") => (limit, shield + count),
                _ => (limit, shield),
            }
        });
    limit_bonus(&mut current, limit);
    if shield != 0 {
        add_property_i64(&mut current["player"], "shield", shield);
    }
    run_counter_add(state, &["sarkaz", "inspiration"], 1);
    super::super::sarkaz_relics::inspiration_used(pkg, &mut current);
    write_current(state, current)?;
    Ok(Vec::new())
}

/// 「在路上」只改首次招募希望；按本次招募来源的培养阶段选取天赋档位。
pub(in crate::rlv2) fn tinman_recruit_hope_delta(theme: &str, source: &Value) -> i64 {
    if theme != THEME || source["charId"].as_str() != Some(TINMAN) {
        return 0;
    }
    match source["evolvePhase"].as_i64().unwrap_or(0) {
        1 | 2 => -2,
        _ => -1,
    }
}

fn tinman_carry_bonus(phase: i64, potential_rank: i64) -> i64 {
    // 潜能三只增强已解锁的负荷临界点增量，精零没有这一条。
    match phase {
        1 => 3 + i64::from(potential_rank >= 2),
        2 => 9 + i64::from(potential_rank >= 2),
        _ => 0,
    }
}

pub(in crate::rlv2) fn update_troop_weights(pkg: &Package, current: &mut Value) {
    let weight_buffs: Vec<_> = buffs(pkg, current)
        .filter(|buff| buff.key == "char_weight_rarity")
        .collect();
    let mut weights = Map::new();
    let tinman_talent = current["game"]["theme"].as_str() == Some(THEME);
    if let Some(chars) = current["troop"]["chars"].as_object() {
        for (index, char) in chars {
            let Some(id) = char["charId"].as_str() else {
                continue;
            };
            let tier = pkg
                .record(crate::char_ops::CHARACTER_TABLE, crate::char_ops::CHARS_CONTAINER, id)
                .and_then(|row| row.i64("Rarity"))
                .unwrap_or(0)
                .clamp(0, 5) as usize;
            let phase = char["evolvePhase"].as_i64().unwrap_or(0);
            let mut weight = if phase == 2 {
                [2, 2, 2, 4, 5, 6][tier]
            } else {
                [2, 2, 2, 2, 3, 4][tier]
            };
            if tinman_talent && id == TINMAN {
                weight += tinman_carry_bonus(phase, char["potentialRank"].as_i64().unwrap_or(0));
            }
            weight += weight_buffs
                .iter()
                .filter(|buff| buff.entries.first().and_then(|entry| entry.1) == Some(tier as f64))
                .filter_map(|buff| buff.entries.get(1).and_then(|entry| entry.1))
                .map(|amount| amount as i64)
                .sum::<i64>();
            weights.insert(index.clone(), json!(weight));
        }
    }
    let fragment = &mut current["module"]["fragment"];
    let carried = fragment["troopCarry"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let contribution = |weights: &Value| -> i64 {
        carried
            .iter()
            .filter_map(Value::as_str)
            .filter_map(|id| weights[id].as_i64())
            .sum()
    };
    let weights = Value::Object(weights);
    let delta = contribution(&weights) - contribution(&fragment["troopWeights"]);
    fragment["troopWeights"] = weights;
    limit_bonus(current, delta);
}

fn weight_state(current: &Value) -> u8 {
    let fragment = &current["module"]["fragment"];
    let total = total_weight(current);
    let limit = fragment["limitWeight"].as_i64().unwrap_or(5);
    if total > limit.saturating_mul(3) / 2 {
        2
    } else {
        u8::from(total > limit)
    }
}

pub(in crate::rlv2) fn check_move(current: &Value) -> Result<(), RuleError> {
    if weight_state(current) == 2 {
        Err(RuleError::bad_request("思维负荷超过阻滞点"))
    } else {
        Ok(())
    }
}

pub(in crate::rlv2) fn move_cost(current: &mut Value) {
    if weight_state(current) == 1
        && current["player"]["property"]["hp"]["current"]
            .as_i64()
            .unwrap_or(0)
            > 1
    {
        add_hp(&mut current["player"], "current", -1);
    }
}

pub fn set_troop_carry(
    state: &mut PlayerState,
    pkg: &Package,
    _now: i64,
    troop_carry: &[String],
) -> Result<Vec<Value>, RuleError> {
    let mut current = current(state)?;
    check_pack_access(&current)?;
    update_troop_weights(pkg, &mut current);
    let slots = table(pkg)
        .and_then(|table| table.table("ModuleConsts"))
        .and_then(|row| row.i64("CharWeightSlot"))
        .unwrap_or(3);
    let mut unique = std::collections::BTreeSet::new();
    let fragment = &current["module"]["fragment"];
    if troop_carry.len() > slots.max(0) as usize
        || troop_carry.iter().any(|id| {
            !unique.insert(id)
                || fragment["troopWeights"][id].as_i64().is_none()
                || current["troop"]["expedition"]
                    .as_array()
                    .is_some_and(|expedition| {
                        expedition
                            .iter()
                            .any(|entry| entry.as_str() == Some(id.as_str()))
                    })
        })
    {
        return Err(RuleError::bad_request("负荷干员名单无效"));
    }
    let before = weight_state(&current);
    let weights = &fragment["troopWeights"];
    let previous: i64 = fragment["troopCarry"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter_map(|id| weights[id].as_i64())
        .sum();
    let next: i64 = troop_carry
        .iter()
        .filter_map(|id| weights[id].as_i64())
        .sum();
    current["module"]["fragment"]["troopCarry"] = json!(troop_carry);
    limit_bonus(&mut current, next - previous);
    let after = weight_state(&current);
    state.set_value(FRAGMENT, current["module"]["fragment"].take())?;
    Ok(if after > before {
        vec![push::empty("rlv2WeightWorse")]
    } else {
        Vec::new()
    })
}

pub(in crate::rlv2) fn refresh_troop(state: &mut PlayerState, pkg: &Package) -> Result<(), RuleError> {
    if let Ok(mut current) = current(state) {
        update_troop_weights(pkg, &mut current);
        state.set_value(FRAGMENT, current["module"]["fragment"].take())?;
    }
    Ok(())
}

pub(in crate::rlv2) fn open_alchemy(current: &Value, index: i64) -> Value {
    let can_alchemy = current
        .pointer(SLOT)
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|slots| slots.values())
        .filter(|fragment| fragment["used"].as_bool() != Some(true))
        .take(2)
        .count()
        == 2;
    json!({
        "index": format!("e_{index}"), "type": "ALCHEMY",
        "content": {"alchemy": {"canAlchemy": can_alchemy, "isEnd": false}},
    })
}

pub(in crate::rlv2) fn write_current(state: &mut PlayerState, mut current: Value) -> Result<(), RuleError> {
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

pub(in crate::rlv2) fn selected_items(current: &Value, id: &str, kind: &str) -> bool {
    current["inventory"][kind]
        .as_object()
        .is_some_and(|items| items.values().any(|item| item["id"].as_str() == Some(id)))
}

const EXCHANGE: &[&str] = &["rlv2", "run", "sarkaz", "exchange"];

pub(in crate::rlv2) fn enqueue_exchange(
    state: &mut PlayerState, current: &Value, origin: &Value,
) -> Result<Value, RuleError> {
    let seq = next_event_index(state)?;
    let index = format!("e_{seq}");
    crate::ext::ext_set(state, EXCHANGE, json!({
        "index": index, "cursor": current["player"]["cursor"], "origin": origin,
    }))?;
    Ok(json!({"index":index,"type":"SACRIFICE",
        "content":{"sacrifice":{"type":0,"priceId":"","cost":0}}}))
}

const EXCHANGE_SCORE: &[&str] = &["rlv2", "run", "sarkaz", "exchangeScore"];

fn tracks_exchange_score(current: &Value) -> bool {
    current["game"]["theme"].as_str() == Some(THEME)
        && current["game"]["mode"].as_str() == Some("NORMAL")
}

pub(in crate::rlv2) fn start_exchange_score(
    state: &mut PlayerState, pkg: &Package, current: &Value,
) -> Result<(), RuleError> {
    if tracks_exchange_score(current) {
        crate::ext::ext_set(state, EXCHANGE_SCORE, json!({
            "package": pkg.content_hash, "lost": {},
        }))?;
    }
    Ok(())
}

fn exchange_score(
    state: &mut PlayerState, pkg: &Package, current: &Value,
) -> Option<Value> {
    if !tracks_exchange_score(current) {
        return None;
    }
    crate::ext::ext_get(state, EXCHANGE_SCORE).filter(|score| {
        score["package"].as_str() == Some(pkg.content_hash.as_str())
            && score["lost"].is_object()
    })
}

fn mark_traded_secret_relic(
    state: &mut PlayerState, pkg: &Package, current: &Value, detail: &Record<'_>, id: &str,
) -> Result<(), RuleError> {
    let Some(mut score) = exchange_score(state, pkg, current) else { return Ok(()); };
    let secret = super::super::scrap::row(detail, "Items", id)
        .and_then(|item| item.i64("SubType"))
        .and_then(|kind| pkg.enum_name("enum__Torappu_RoguelikeGameItemSubType", kind))
        == Some("SECRET");
    // Called only after a verified sacrifice removed a RELIC the authored
    // package lets the player exchange. Record distinct relic ids, not slots.
    if secret && score["lost"].get(id).is_none() {
        score["lost"][id] = Value::Bool(true);
        crate::ext::ext_set(state, EXCHANGE_SCORE, score)?;
    }
    Ok(())
}

pub(in crate::rlv2) fn lost_secret_relic_score_count(
    state: &mut PlayerState, pkg: &Package, current: &Value,
) -> i64 {
    let Some(score) = exchange_score(state, pkg, current) else { return 0; };
    let held = current["inventory"]["relic"].as_object();
    score["lost"].as_object().into_iter().flatten()
        .filter(|(id, flag)| flag.as_bool() == Some(true) && !held.is_some_and(|entries| {
            entries.values().any(|item| item["id"].as_str() == Some(id.as_str()))
        }))
        .count() as i64
}

pub(in crate::rlv2) fn resolve_exchange(
    state: &mut PlayerState, pkg: &Package, now: i64, choice: Option<&str>, leave: bool,
) -> Result<Vec<Value>, RuleError> {
    let mut current = current(state)?;
    let head = &current["player"]["pending"][0];
    let context = crate::ext::ext_get(state, EXCHANGE).filter(|context| {
        head["type"].as_str() == Some("SACRIFICE") && context["index"] == head["index"]
            && context["cursor"] == current["player"]["cursor"]
    }).ok_or_else(|| RuleError::bad_request("当前没有待确认的失与得交换"))?;
    let mut consumed = None;
    let next = if leave || choice.is_none_or(str::is_empty) {
        context["origin"].clone()
    } else {
        let instance = choice.unwrap_or_default();
        let id = current["inventory"]["relic"][instance]["id"].as_str()
            .ok_or_else(|| RuleError::bad_request("待交换收藏品不存在"))?;
        let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME)
            .ok_or_else(|| RuleError::internal("缺少萨卡兹主题数据"))?;
        let tier = super::super::scrap::row(&detail, "Items", id)
            .filter(|row| row.bool("CanSacrifice") == Some(true) && row.i64("Type") == Some(9))
            .and_then(|row| row.i64("Rarity")).filter(|tier| (2..=4).contains(tier))
            .ok_or_else(|| RuleError::bad_request("该收藏品不可交换"))?;
        let mut rng = SeededRng::new(seed(now, THEME, &format!("exchange|{instance}|{}", head["index"])));
        let reward = reward_candidates(pkg, &current, tier, 1, &mut rng)?
            .into_iter().next().ok_or_else(|| RuleError::bad_request("当前没有可交换的同档收藏品"))?;
        let option = format!("choice_ro4_sacrifice1_{}", tier + 2);
        let scene = format!("scene_ro4_sacrifice1_{}", tier);
        let seq = next_event_index(state)?;
        consumed = Some((instance, id.to_owned()));
        json!({
            "index":format!("e_{seq}"),"type":"SCENE","content":{"scene":{
                "id":scene,"choices":{(&option):1},
                "choiceAdditional":{(&option):{"rewards":[{"id":reward["id"],"type":"ITEM","count":1}]}},
                "independent":false,
            }},
        })
    };
    if let Some((instance, id)) = consumed {
        state.remove_value_with_delta(&["rlv2","current","inventory","relic",instance])?;
        current["inventory"]["relic"]
            .as_object_mut()
            .expect("validated relic")
            .remove(instance);
        let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME)
            .ok_or_else(|| RuleError::internal("缺少萨卡兹主题数据"))?;
        let mut player = current["player"].take();
        super::super::sarkaz_relics::trade_rewards(
            state, pkg, &detail, &mut current, &mut player, false, now,
        )?;
        super::super::sarkaz_relics::project_layers(pkg, &detail, &mut current, &player);
        mark_traded_secret_relic(state, pkg, &current, &detail, &id)?;
        current["player"] = player;
        refresh_fragment_weights(pkg, &mut current);
        update_troop_weights(pkg, &mut current);
        super::super::sarkaz_refresh::refresh_projection(state, pkg, &mut current);
    }
    crate::ext::ext_remove(state, EXCHANGE)?;
    current["player"]["pending"][0] = next;
    write_current(state, current)?;
    Ok(Vec::new())
}

pub(in crate::rlv2) fn reward_candidates(
    pkg: &Package,
    current: &Value,
    tier: i64,
    count: usize,
    rng: &mut SeededRng,
) -> Result<Vec<Value>, RuleError> {
    let mut candidates = relic_candidates(pkg, current, tier..=tier)?;
    let mut items = Vec::new();
    for _ in 0..count.min(candidates.len()) {
        let index = super::super::sarkaz_challenge::choose_relic(pkg, current, &candidates, rng);
        items.push(json!({"id": candidates.remove(index), "count": 1}));
    }
    Ok(items)
}

pub(in crate::rlv2) fn relic_upgrade(id: &str) -> Option<(&'static str, &'static str)> {
    match id {
        "rogue_4_relic_res_8" => Some(("BATTLE_SHOP", "node_update_9")),
        "rogue_4_relic_res_9" => Some(("ALCHEMY", "node_update_12")),
        "rogue_4_relic_res_16" => Some(("ALCHEMY", "node_update_14")),
        _ => None,
    }
}

pub(in crate::rlv2) fn relic_candidates<'a>(
    pkg: &'a Package,
    current: &Value,
    rarities: std::ops::RangeInclusive<i64>,
) -> Result<Vec<&'a str>, RuleError> {
    let detail = pkg
        .record(RLV2_TABLE, RLV2_DETAILS, THEME)
        .ok_or_else(|| RuleError::bad_request("缺少萨卡兹主题数据"))?;
    let rows = detail
        .list("Items")
        .ok_or_else(|| RuleError::bad_request("缺少主题物品表"))?;
    Ok((0..rows.len())
        .filter_map(|index| {
            let row = rows.table(index)?;
            let id = row.str("Key")?;
            let item = row.table("Value")?;
            (item.i64("Type") == Some(9)
                && item.i64("Rarity").is_some_and(|rarity| rarities.contains(&rarity))
                && !id.starts_with("rogue_4_relic_final_")
                && !id.starts_with("rogue_4_relic_encounter_")
                && !selected_items(current, id, "relic")
                && relic_upgrade(id).is_none_or(|(ty, upgrade)| {
                    super::super::sarkaz_upgrade::unlocked(current, ty, upgrade)
                }))
            .then_some(id)
        })
        .collect())
}

fn alchemy_items(
    pkg: &Package,
    current: &Value,
    slots: &[Value; 2],
    rng: &mut SeededRng,
) -> Result<(Vec<Value>, bool, bool), RuleError> {
    let table = table(pkg).ok_or_else(|| RuleError::bad_request("缺少思绪数据"))?;
    let ids = slots
        .each_ref()
        .map(|slot| slot["id"].as_str().unwrap_or_default());
    if let Some(formulas) = table.list("AlchemyFormulaData") {
        for row in (0..formulas.len()).filter_map(|index| formulas.table(index)?.table("Value")) {
            let Some(ingredients) = row.list("FragmentIds") else {
                continue;
            };
            let pair = [ingredients.str(0), ingredients.str(1)];
            let actual = ids.map(Some);
            if pair == actual || pair == [actual[1], actual[0]] {
                return Ok((
                    vec![
                        json!({"id":row.str("RewardId").unwrap_or_default(),"count":row.i64("RewardCount").unwrap_or(1)}),
                    ],
                    false,
                    false,
                ));
            }
        }
    }
    let types = ids.map(|id| fragment_kind(pkg, id));
    let value: i64 = slots.iter().filter_map(|slot| slot["value"].as_i64()).sum();
    let rank = if value >= 6 {
        3
    } else if value >= 4 {
        2
    } else {
        1
    };
    let threshold = [0, 0, 8, 18][rank as usize];
    let recipes = table
        .list("AlchemyData")
        .ok_or_else(|| RuleError::bad_request("缺少解读配方"))?;
    let row = (0..recipes.len())
        .filter_map(|index| recipes.table(index)?.table("Value"))
        .find(|row| {
            let Some(kinds) = row.list("FragmentTypeList") else {
                return false;
            };
            let pair = [kinds.i64(0).unwrap_or(0), kinds.i64(1).unwrap_or(0)];
            row.i64("FragmentSquareSum").unwrap_or(0) == threshold
                && (pair == types || pair == [types[1], types[0]])
        })
        .ok_or_else(|| RuleError::bad_request("这两缕思绪无法解读"))?;
    let recipe = row
        .str("OverrideRecipeId")
        .filter(|id| !id.is_empty())
        .filter(|_| {
            dtnext_data::record::strings(row.list("OverrideConditionBandIds"))
                .any(|id| selected_items(current, id, "relic"))
        })
        .and_then(|id| dict_entry(recipes, id))
        .unwrap_or(row);
    let rarity = recipe.i64("PoolRarity").unwrap_or(0).clamp(2, 4);
    let stabilized = super::super::sarkaz_upgrade::unlocked(current, "ALCHEMY", "node_update_13");
    let era_fail = super::super::sarkaz_era::philosophy(current).map_or(0, |phase| [5, 10, 15][phase]);
    let failure = if stabilized { 2 } else { 5 } + era_fail;
    if rng_below(rng, 100) < failure {
        return Ok((vec![json!({"id":"rogue_4_fragment_D_15","count":1})], false, true));
    }
    let roll = rng_below(rng, 10000) as f32 / 10000.0;
    let relic = recipe.f32("RelicProp").unwrap_or(0.0);
    let shield = recipe.f32("ShieldProp").unwrap_or(0.0);
    if roll < relic {
        let boosted = super::super::sarkaz_upgrade::unlocked(current, "ALCHEMY", "node_update_11");
        let improved = super::super::sarkaz_upgrade::unlocked(current, "ALCHEMY", "node_update_15");
        let ssr = boosted && rng_below(rng, 100) < if improved { 25 } else { 10 };
        let wishes = recipe.list("FragmentTypeList")
            .is_some_and(|kinds| kinds.i64(0) == Some(WISH) && kinds.i64(1) == Some(WISH));
        let count = if wishes || ssr { 2 } else { 1 };
        let mut items = Vec::new();
        for _ in 0..count {
            let requested = if rarity == 4 && !ssr {
                super::super::sarkaz_weights::alchemy_rare_tier(rng)
            } else if ssr {
                4
            } else {
                rarity
            };
            let mut candidates = relic_candidates(pkg, current, requested..=requested)?;
            let not_offered = |id: &&str| !items.iter().any(|item: &Value| item["id"] == *id);
            candidates.retain(not_offered);
            if candidates.is_empty() && rarity == 4 && !ssr {
                candidates = relic_candidates(pkg, current, 3..=4)?;
                candidates.retain(not_offered);
            }
            if candidates.is_empty() {
                break;
            }
            let index = super::super::sarkaz_weights::alchemy_relic_index(
                pkg, current, &candidates, rarity, ssr, rng,
            );
            items.push(json!({"id":candidates.remove(index),"count":1}));
        }
        if !items.is_empty() {
            return Ok((items, ssr, false));
        }
    }
    let id = if roll < relic + shield && roll >= relic {
        "rogue_4_shield"
    } else {
        "rogue_4_population"
    };
    let count = if id == "rogue_4_shield" {
        rank * super::super::sarkaz_challenge::alchemy_shield_multiplier(current)
    } else {
        rank
    };
    Ok((vec![json!({"id":id,"count":count})], false, false))
}

pub fn alchemy(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    leave: bool,
    indices: &[String],
) -> Result<Vec<Value>, RuleError> {
    let mut current = current(state)?;
    if current["player"]["pending"][0]["type"].as_str() != Some("ALCHEMY") {
        return Err(RuleError::bad_request("当前没有去伪存真事件"));
    }
    if leave {
        crate::ext::ext_remove(state, &["rlv2", "run", "sarkaz", "philosophyBlocked"])?;
        let detail = pkg
            .record(RLV2_TABLE, RLV2_DETAILS, THEME)
            .ok_or_else(|| RuleError::bad_request("缺少萨卡兹主题数据"))?;
        let mut player = current["player"].clone();
        let event = player["pending"]
            .as_array_mut()
            .expect("validated pending")
            .remove(0);
        let event_index = event["index"].as_str().unwrap_or_default();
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
        player["pending"]
            .as_array_mut()
            .expect("validated pending")
            .extend(advance.events);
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
    if first == second {
        return Err(RuleError::bad_request("请选择两缕不同的思绪实例"));
    }
    let slots = [active(&current, first)?, active(&current, second)?];
    let event = next_event_index(state)?;
    let mut rng = SeededRng::new(seed(
        now,
        THEME,
        &format!("alchemy|{event}|{first}|{second}"),
    ));
    let (items, ssr, failed) = alchemy_items(pkg, &current, &slots, &mut rng)?;
    consume(&mut current, first);
    consume(&mut current, second);
    let extra = buff_amount(pkg, &current, "alchemy_extra_reward", "count");
    add_property_i64(&mut current["player"], "gold", extra);
    run_counter_add(state, &["sarkaz", "alchemy"], 1);
    run_counter_add(state, &["sarkaz", "goldGained"], extra);
    let pending = current["player"]["pending"]
        .as_array_mut()
        .expect("validated pending");
    pending.insert(
        0,
        json!({
            "index": format!("e_{event}"), "type": "ALCHEMY_REWARD",
            "content": {"alchemyReward": {"items":items, "isSSR":ssr, "isFail":failed}},
        }),
    );
    write_current(state, current)?;
    if extra > 0 {
        super::super::sarkaz_challenge::update(state, pkg)?;
    }
    Ok(Vec::new())
}

pub fn alchemy_reward(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    index: i64,
) -> Result<Vec<Value>, RuleError> {
    let mut current = current(state)?;
    if current["player"]["pending"][0]["type"].as_str() != Some("ALCHEMY_REWARD") {
        return Err(RuleError::bad_request("当前没有待领取的解读结果"));
    }
    let item = usize::try_from(index)
        .ok()
        .and_then(|index| {
            current["player"]["pending"][0]["content"]["alchemyReward"]["items"].get(index)
        })
        .cloned()
        .ok_or_else(|| RuleError::bad_request("解读奖励序号无效"))?;
    let detail = pkg
        .record(RLV2_TABLE, RLV2_DETAILS, THEME)
        .ok_or_else(|| RuleError::bad_request("缺少萨卡兹主题数据"))?;
    let mut player = current["player"].take();
    let pending = player["pending"].as_array_mut().expect("validated pending");
    pending.remove(0);
    let pushes = grant_reward_item(
        state,
        pkg,
        THEME,
        &detail,
        &mut player,
        &mut current,
        &item,
        now,
    )?;
    let can_alchemy = open_alchemy(&current, 0)["content"]["alchemy"]["canAlchemy"].clone();
    if let Some(next) = player["pending"]
        .as_array_mut()
        .and_then(|pending| pending.first_mut())
    {
        if next["type"].as_str() == Some("ALCHEMY") {
            next["content"]["alchemy"]["canAlchemy"] = can_alchemy;
        }
    }
    current["player"] = player;
    write_current(state, current)?;
    Ok(pushes)
}

const DEVELOPMENTS: &[&str] = &["rlv2", "run", "sarkaz", "developments"];

pub(in crate::rlv2) fn development_unlocked(state: &mut PlayerState, id: &str) -> bool {
    buff_unlocked(crate::ext::ext_get(state, DEVELOPMENTS).as_ref(), id)
}

pub(in crate::rlv2) fn narrator(
    pkg: &Package,
    detail: &Record<'_>,
    predefined: Option<&str>,
    mode: &str,
    now: i64,
) -> Result<Option<Value>, RuleError> {
    if mode != "MONTH_TEAM" {
        return Ok(None);
    }
    let id = predefined.unwrap_or_default();
    let char_id = super::super::monthly::narrator(pkg, detail, id, now)
        .ok_or_else(|| RuleError::bad_request("讲述者尚未开放"))?;
    let mut character = super::super::blackstream_opening::monthly_character(pkg, char_id)?;
    if let Some(template) = detail
        .list("MonthSquad")
        .and_then(|rows| dict_entry(rows, id))
        .and_then(|row| row.list("TeamChars")?.table(0)?.str("TeamTmplId"))
        .filter(|id| !id.is_empty())
    {
        character["currentTmpl"] = json!(template);
    }
    Ok(Some(character))
}

pub(in crate::rlv2) fn finish_narrator(
    state: &mut PlayerState,
    pkg: &Package,
    mut current: Value,
) -> Result<(), RuleError> {
    let path = ["rlv2", "run", "mappedCharacter"];
    let character = crate::ext::ext_get(state, &path)
        .ok_or_else(|| RuleError::bad_request("没有待加入的讲述者"))?;
    current["player"]["pending"]
        .as_array_mut()
        .filter(|pending| !pending.is_empty())
        .ok_or_else(|| RuleError::bad_request("没有待确认的讲述者"))?
        .remove(0);
    current["troop"]["chars"]["1"] = character;
    update_troop_weights(pkg, &mut current);
    write_current(state, current)?;
    crate::ext::ext_remove(state, &path)?;
    Ok(())
}

pub(in crate::rlv2) fn initialise(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    unlocked: Option<&Value>,
    now: i64,
) -> Result<(), RuleError> {
    super::super::sarkaz_upgrade::initialise(state, pkg, current, now)?;
    let mode = current["game"]["mode"].as_str().unwrap_or_default();
    if mode != "NORMAL" {
        return Ok(());
    }
    let mut active = unlocked.cloned().unwrap_or_else(|| json!({}));
    let grade = current["game"]["modeGrade"].as_i64().unwrap_or(0);
    if let Some(details) = super::super::development::sarkaz_development(pkg) {
        for index in 1..=3 {
            let id = format!("rogue_4_difficulty_{index}");
            let min = details
                .list("DevelopmentsDifficultyNodeInfos")
                .and_then(|rows| dict_entry(rows, &id))
                .and_then(|row| row.i64("EnableGrade"));
            if !min.is_some_and(|min| grade >= min) {
                if let Some(nodes) = active.as_object_mut() {
                    nodes.remove(&id);
                }
            }
        }
    }
    let value =
        |key| super::super::development::theme_display_values(pkg, THEME, Some(&active), key).sum::<i64>();
    for (stat, key) in [
        ("gold", "display_gold"),
        ("shield", "display_pro"),
        ("capacity", "display_squad_capacity"),
    ] {
        add_property_i64(&mut current["player"], stat, value(key));
    }
    limit_bonus(current, value("display_bur"));
    for _ in 0..value("display_bat_conceive").max(0) {
        add_fragment(state, pkg, current, IDEA, now)?;
    }
    crate::ext::ext_set(state, DEVELOPMENTS, active)?;
    Ok(())
}

pub(in crate::rlv2) fn development_runes(state: &mut PlayerState, pkg: &Package) -> Vec<Value> {
    let unlocked = crate::ext::ext_get(state, DEVELOPMENTS);
    super::super::development::sarkaz_battle_runes(pkg, unlocked.as_ref())
}

pub(in crate::rlv2) fn on_floor(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    player: &mut Value,
    floor: i64,
    now: i64,
) -> Result<(), RuleError> {
    let detail = pkg
        .record(RLV2_TABLE, RLV2_DETAILS, THEME)
        .ok_or_else(|| RuleError::internal("缺少萨卡兹主题数据"))?;
    super::super::sarkaz_relics::floor_rewards(state, pkg, &detail, current, player, floor, now)
}

pub(in crate::rlv2) fn on_node(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    node_type: i64,
    now: i64,
    event: i64,
) -> Result<(), RuleError> {
    let mut player = current["player"].take();
    super::super::sarkaz_relics::node_rewards(
        state, pkg, detail, current, &mut player, node_type, now, event,
    )?;
    super::super::sarkaz_challenge::after_node(state, pkg, current, &mut player, node_type, now)?;
    current["player"] = player;
    Ok(())
}

pub(in crate::rlv2) fn finish_battle(pkg: &Package, current: &mut Value, old_level: i64, new_level: i64) {
    current["module"]["fragment"]["currInspiration"] = Value::Null;
    if let Some(levels) = table(pkg).and_then(|module| module.list("FragmentLevelData")) {
        for row in levels.records() {
            if row
                .i64("Key")
                .is_some_and(|level| level > old_level && level <= new_level)
            {
                limit_bonus(
                    current,
                    row.table("Value")
                        .and_then(|row| row.i64("WeightUp"))
                        .unwrap_or(0),
                );
            }
        }
    }
}

pub(in crate::rlv2) fn battle_exp_bonus(state: &mut PlayerState, pkg: &Package, current: &Value) -> i64 {
    let unlocked = crate::ext::ext_get(state, DEVELOPMENTS);
    let history: i64 = super::super::development::theme_display_values(
        pkg, THEME, unlocked.as_ref(), "display_exp",
    ).sum();
    // FragmentData.Value 是价值，经验百分比只在对应物品的 Usage 中给出。
    let inspiration = match current["module"]["fragment"]["currInspiration"]["id"].as_str() {
        Some("rogue_4_fragment_F_15") => 25,
        Some("rogue_4_fragment_F_16") => 50,
        _ => 0,
    };
    history + inspiration
}

// PRTS「无终奇语」r457243。隐藏区域按关卡所属层，挑战关按内容扩展Ⅰ独立结算。
pub(in crate::rlv2) fn battle_exp(stage: &str) -> i64 {
    match stage {
        "ro4_n_2_6" => 16,
        "ro4_e_2_6" => 20,
        "ro4_n_3_7" => 18,
        "ro4_e_3_7" => 28,
        "ro4_n_4_8" | "ro4_n_4_9" => 20,
        "ro4_e_4_8" | "ro4_e_4_9" => 33,
        "ro4_n_5_8" => 25,
        "ro4_e_5_8" => 39,
        "ro4_b_1" | "ro4_b_2" | "ro4_b_3" => 32,
        "ro4_b_1_b" | "ro4_b_1_c" | "ro4_b_2_b" | "ro4_b_2_c" | "ro4_b_3_b" | "ro4_b_3_c" => 36,
        "ro4_b_4" | "ro4_b_4_b" | "ro4_b_4_c" | "ro4_b_4_d"
        | "ro4_b_5" | "ro4_b_5_b" | "ro4_b_5_c" | "ro4_b_5_d" => 50,
        "ro4_b_6" | "ro4_b_7" => 70,
        "ro4_b_8" | "ro4_b_9" => 0,
        "ro4_t_1" => 5,
        "ro4_t_2" | "ro4_ev_1" => 10,
        "ro4_t_3" | "ro4_ev_2" => 15,
        "ro4_t_4" | "ro4_t_5" | "ro4_e_t_2" | "ro4_e_t_3" | "ro4_e_t_5" | "ro4_e_t_6" => 25,
        "ro4_e_t_4" => 36,
        "ro4_t_6" => 18,
        "ro4_t_7" => 33,
        "ro4_t_8" | "ro4_e_t_8" => 20,
        "ro4_duel_1" => 13,
        "ro4_duel_2" => 16,
        "ro4_duel_3" => 22,
        // 表中 5 已计入「片瓣」，其减半效果由 up_reward 统一计算。
        "ro4_duel_b" => 10,
        _ => match stage.rsplit_once('_').map(|(group, _)| group) {
            Some("ro4_n_1") => 10,
            Some("ro4_n_2" | "ro4_e_1") => 12,
            Some("ro4_n_3") => 13,
            Some("ro4_n_4") => 15,
            Some("ro4_n_5" | "ro4_n_6" | "ro4_n_7") => 20,
            Some("ro4_e_2") => 18,
            Some("ro4_e_3") => 25,
            Some("ro4_e_4") => 30,
            Some("ro4_e_5" | "ro4_e_6" | "ro4_e_7") => 36,
            _ => 0,
        },
    }
}

pub(in crate::rlv2) fn battle_rewards(
    pkg: &Package,
    current: &Value,
    now: i64,
    battle_id: &str,
    node_type: i64,
    outcome: &super::super::battle::BattleOutcome,
    draw: bool,
    perfect: bool,
) -> Vec<Value> {
    let mut rewards = Vec::new();
    let mut grant = |id: &str, count| {
        rewards.push(json!({
            "index": rewards.len(), "done": 0, "items":[{"id":id,"count":count,"sub":0}]
        }))
    };
    let mut rng = SeededRng::new(seed(now, THEME, battle_id));
    let elite = node_type & 6 != 0;
    let duel = node_type == 262_144;
    if duel && !draw {
        grant("rogue_4_gold", 3);
    } else if !duel {
        grant("rogue_4_gold", if elite { 3 } else { 1 });
    }
    let drops = super::super::sarkaz_weights::battle_drops(node_type, draw, &mut rng);
    for _ in 0..drops.fragment_count {
        if let Some(fragment) = super::super::sarkaz_weights::battle_fragment(pkg, current, &mut rng) {
            grant(&fragment, 1);
        }
    }
    if drops.idea {
        grant(IDEA, 1);
    }
    let mut tiers = drops.relic_tiers;
    if !draw && tiers.is_empty()
        && buffs(pkg, current).any(|buff| buff.key == "drop_extra_pool"
            && buff.text("id").as_deref() == Some("idealism"))
        && rng_below(&mut rng, 4) == 0
    {
        tiers.push(2);
    }
    let mut items = Vec::new();
    for tier in tiers {
        if let Ok(mut eligible) = relic_candidates(pkg, current, tier..=tier) {
            eligible.retain(|id| !items.iter().any(|item: &Value| item["id"] == *id));
            if !eligible.is_empty() {
                let index = super::super::sarkaz_weights::battle_relic_index(pkg, current, &eligible, &mut rng);
                items.push(json!({"id":eligible[index],"count":1,"sub":items.len()}));
            }
        }
    }
    if !items.is_empty() {
        rewards.push(json!({"index":rewards.len(),"done":0,"items":items}));
    }
    if draw {
        rewards
    } else {
        super::super::sarkaz_relics::battle_drops(pkg, current, battle_id, outcome, perfect, rewards, now)
    }
}
