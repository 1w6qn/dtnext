use dtnext_rules_core::prelude::*;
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
    pkg.rogue_module(THEME)?
        .table("Fragment")
}

fn definition<'a>(pkg: &'a Package, id: &str) -> Option<Record<'a>> {
    dict_entry(table(pkg)?.list("FragmentData")?, id)
}

pub(in crate::rlv2) fn dict_entry<'a>(rows: dtnext_data::List<'a>, id: &str) -> Option<Record<'a>> {
    rows.find_by_str("Key", id)?
        .table("Value")
}

fn fragment_kind(pkg: &Package, id: &str) -> RuleResult<i64> {
    definition(pkg, id).and_then(|row| row.enum_value("Type")).or_internal("思绪类型配置无效")
}

pub(in crate::rlv2) fn random_fragment(
    pkg: &Package,
    kind: Option<i64>,
    rng: &mut SeededRng,
) -> Option<String> {
    let list = table(pkg)?.list("FragmentData")?;
    let pool: Vec<_> = list.records()
        .filter_map(|row| row.table("Value"))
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

fn weight_changes(pkg: &Package, current: &Value) -> RuleResult<[i64; 4]> {
    let mut changes = [0, 0, 0, super::super::rogue_4_era::idea_weight_add(pkg, current)];
    for buff in buffs(pkg, current).filter(|buff| buff.key == "change_fragment_type_weight") {
        let kind = match buff.text("type").as_deref() {
            Some("INSPIRATION") => INSPIRATION,
            Some("WISH") => WISH,
            Some("IDEA") => IDEA_TYPE,
            _ => continue,
        };
        changes[kind as usize] += buff.num("change").or_internal("思绪重量变化量缺失")? as i64;
    }
    Ok(changes)
}

fn effective_weight(row: &Record<'_>, changes: &[i64; 4]) -> RuleResult<i64> {
    let kind = row.enum_value("Type").or_internal("思绪类型配置无效")? as usize;
    let change = changes.get(kind).or_internal("未知思绪类型")?;
    Ok((row.require_i64("Weight")? + change).max(0))
}

pub(in crate::rlv2) fn refresh_fragment_weights(pkg: &Package, current: &mut Value) -> RuleResult {
    let changes = weight_changes(pkg, current)?;
    if let Some(slots) = current.pointer_mut(SLOT).and_then(Value::as_object_mut) {
        for slot in slots.values_mut().filter(|slot| slot["used"].as_bool() != Some(true)) {
            let row = slot["id"].as_str().and_then(|id| definition(pkg, id)).or_internal("缺少思绪定义")?;
            slot["weight"] = json!(effective_weight(&row, &changes)?);
        }
    }
    update_weight(current);
    Ok(())
}

pub(in crate::rlv2) fn add_fragment(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    id: &str,
    now: i64,
) -> RuleResult<String> {
    let row = definition(pkg, id).or_bad_request("未知思绪")?;
    let weight = effective_weight(&row, &weight_changes(pkg, current)?)?;
    let slots = current
        .pointer_mut(SLOT).and_then(Value::as_object_mut).or_bad_request("当前对局没有思绪背包")?;
    let index = next_slot_index(slots.keys(), "f_", 1);
    slots.insert(index.clone(), json!({
        "index": index, "id": id, "used": false, "ts": now,
        "weight": weight, "value": row.require_i64("Value")?, "ei": -1,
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

fn active<'a>(current: &'a Value, index: &str) -> RuleResult<&'a Value> {
    current
        .pointer(SLOT)
        .and_then(|slots| slots.get(index))
        .filter(|fragment| fragment["used"].as_bool() != Some(true)).or_bad_request("没有这缕可用思绪")
}

fn consume<'a>(current: &mut Value, indices: impl IntoIterator<Item = &'a str>) {
    let fragments = &mut current["module"]["fragment"]["fragments"];
    for index in indices {
        fragments[index]["used"] = json!(true);
    }
    update_weight(current);
}

pub(in crate::rlv2) fn consume_item(current: &mut Value, id: &str, amount: i64) -> RuleResult {
    if amount <= 0 {
        return Ok(());
    }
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
    let amount = amount as usize;
    RuleError::reject_if(choices.len() < amount, "构想不足")?;
    choices.sort_by_key(|index| index.strip_prefix("f_").and_then(|n| n.parse::<i64>().ok()));
    consume(current, choices.iter().take(amount).map(String::as_str));
    Ok(())
}

pub(in crate::rlv2) fn current(state: &mut PlayerState) -> RuleResult<Value> {
    state
        .get(&["rlv2", "current"])
        .filter(|current| current["game"]["theme"].as_str() == Some(THEME))
        .or_bad_request("当前没有萨卡兹的无终奇语对局")
}

fn check_pack_access(current: &Value) -> RuleResult {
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
) -> RuleResult<Vec<Value>> {
    let mut current = current(state)?;
    check_pack_access(&current)?;
    active(&current, index)?;
    consume(&mut current, [index]);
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
    super::super::content::inventory_buffs(pkg, current, THEME, true)
}

pub fn use_inspiration(
    state: &mut PlayerState,
    pkg: &Package,
    _now: i64,
    index: &str,
) -> RuleResult<Vec<Value>> {
    let mut current = current(state)?;
    check_pack_access(&current)?;
    let slot = active(&current, index)?;
    let id = slot["id"].as_str().or_internal("思绪编号缺失")?;
    if fragment_kind(pkg, id)? != INSPIRATION
        || !current["module"]["fragment"]["currInspiration"].is_null()
    {
        return Err(RuleError::bad_request("当前无法使用这缕灵感"));
    }
    let ordinal =
        crate::ext::ext_get_i64(state, &["rlv2", "run", "sarkaz", "inspiration"]).unwrap_or(0);
    let inspiration = json!({ "instId": index, "id": id, "ei": ordinal });
    consume(&mut current, [index]);
    current["module"]["fragment"]["fragments"][index]["ei"] = json!(ordinal);
    current["module"]["fragment"]["currInspiration"] = inspiration;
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
    super::super::rogue_4_relics::inspiration_used(pkg, &mut current);
    write_current(state, current)?;
    Ok(Vec::new())
}

/// 「在路上」只改首次招募希望；按本次招募来源的培养阶段选取天赋档位。
pub(in crate::rlv2) fn tinman_recruit_hope_delta(theme: &str, source: &Value) -> i64 {
    if theme != THEME || source["charId"].as_str() != Some(TINMAN) {
        return 0;
    }
    match source["evolvePhase"].i64_or_zero() {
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

pub(in crate::rlv2) fn update_troop_weights(state: &mut PlayerState, pkg: &Package, current: &mut Value) -> RuleResult {
    let learned = crate::ext::ext_get(state, DEVELOPMENTS);
    let carry_raises = crate::rlv2::development::effects::carry_raises(pkg, learned.as_ref(), &current["game"]);
    let weight_buffs: Vec<_> = buffs(pkg, current)
        .filter(|buff| buff.key == "char_weight_rarity")
        .collect();
    let mut weights = Map::new();
    let tinman_talent = current["game"]["theme"].as_str() == Some(THEME);
    if let Some(chars) = current["troop"]["chars"].as_object() {
        for (index, char) in chars {
            let id = some_or!(char["charId"].as_str(), continue);
            let tier = pkg
                .record(dtnext_rules_core::character::CHARACTER_TABLE, dtnext_rules_core::character::CHARS_CONTAINER, id)
                .and_then(|row| dtnext_rules_core::character::character_rarity(&row))
                .filter(|tier| (0..=5).contains(tier)).or_internal("干员稀有度配置无效")? as usize;
            let phase = char["evolvePhase"].i64_or_zero();
            let mut weight = if phase == 2 {
                [2, 2, 2, 4, 5, 6][tier]
            } else {
                [2, 2, 2, 2, 3, 4][tier]
            };
            if tinman_talent && id == TINMAN {
                weight += tinman_carry_bonus(phase, char["potentialRank"].i64_or_zero());
            }
            weight += weight_buffs
                .iter()
                .filter(|buff| buff.entries.first().and_then(|entry| entry.1) == Some(tier as f64))
                .filter_map(|buff| buff.entries.get(1).and_then(|entry| entry.1))
                .map(|amount| amount as i64)
                .sum::<i64>();
            weights.insert(index.clone(), json!(weight.saturating_add(carry_raises[tier])));
        }
    }
    let fragment = &mut current["module"]["fragment"];
    let carried = &fragment["troopCarry"];
    let weights = Value::Object(weights);
    let delta = carry_weight(carried, &weights) - carry_weight(carried, &fragment["troopWeights"]);
    fragment["troopWeights"] = weights;
    limit_bonus(current, delta);
    Ok(())
}

fn carry_weight(carried: &Value, weights: &Value) -> i64 {
    carried.array_items()
        .filter_map(Value::as_str)
        .filter_map(|id| weights[id].as_i64())
        .sum()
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

pub(in crate::rlv2) fn check_move(current: &Value) -> RuleResult {
    if weight_state(current) == 2 {
        Err(RuleError::bad_request("思维负荷超过阻滞点"))
    } else {
        Ok(())
    }
}

pub(in crate::rlv2) fn move_cost(current: &mut Value) {
    if weight_state(current) == 1
        && current["player"]["property"]["hp"]["current"].i64_or_zero()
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
) -> RuleResult<Vec<Value>> {
    let mut current = current(state)?;
    check_pack_access(&current)?;
    update_troop_weights(state, pkg, &mut current)?;
    let slots = table(pkg)
        .and_then(|table| table.table("ModuleConsts"))
        .and_then(|row| row.i64("CharWeightSlot"))
        .or_internal("缺少思绪携带槽位配置")?;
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
    let carried = json!(troop_carry);
    let delta = carry_weight(&carried, weights) - carry_weight(&fragment["troopCarry"], weights);
    current["module"]["fragment"]["troopCarry"] = carried;
    limit_bonus(&mut current, delta);
    let after = weight_state(&current);
    state.set_value(FRAGMENT, current["module"]["fragment"].take())?;
    Ok(if after > before {
        vec![push::empty("rlv2WeightWorse")]
    } else {
        Vec::new()
    })
}

pub(in crate::rlv2) fn refresh_troop(state: &mut PlayerState, pkg: &Package) -> RuleResult {
    if let Ok(mut current) = current(state) {
        update_troop_weights(state, pkg, &mut current)?;
        state.set_value(FRAGMENT, current["module"]["fragment"].take())?;
    }
    Ok(())
}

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

pub(in crate::rlv2) fn open_alchemy(current: &Value, index: i64) -> Value {
    pending_event("ALCHEMY", index, json!({
        "alchemy": {"canAlchemy": can_alchemy(current), "isEnd": false}
    }))
}

pub(in crate::rlv2) fn write_current(state: &mut PlayerState, mut current: Value) -> RuleResult {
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
) -> RuleResult<Value> {
    let seq = next_event_index(state)?;
    let event = pending_event("SACRIFICE", seq, json!({
        "sacrifice":{"type":0,"priceId":"","cost":0}
    }));
    crate::ext::ext_set(state, EXCHANGE, json!({
        "index": event["index"], "cursor": current["player"]["cursor"], "origin": origin,
    }))?;
    Ok(event)
}

pub(in crate::rlv2) fn resolve_exchange(
    state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64, choice: Option<&str>, leave: bool,
) -> RuleResult<Vec<Value>> {
    let mut current = current(state)?;
    let head = &current["player"]["pending"][0];
    let context = crate::ext::ext_get(state, EXCHANGE).filter(|context| {
        head["type"].as_str() == Some("SACRIFICE") && context["index"] == head["index"]
            && context["cursor"] == current["player"]["cursor"]
    }).or_bad_request("当前没有待确认的失与得交换")?;
    let next = if let Some(instance) = choice.filter(|id| !leave && !id.is_empty()) {
        let id = current["inventory"]["relic"][instance]["id"].as_str()
            .or_bad_request("待交换收藏品不存在")?;
        let detail = pkg.rogue_detail(THEME).or_internal("缺少萨卡兹主题数据")?;
        let tier = detail.dict_record("Items", id)
            .filter(|row| row.bool("CanSacrifice") == Some(true) && row.i64("Type") == Some(9))
            .and_then(|row| row.i64("Rarity")).filter(|tier| (2..=4).contains(tier))
            .or_bad_request("该收藏品不可交换")?;
        let mut rng = SeededRng::new(seed(now, THEME, &format!("exchange|{instance}|{}", head["index"])));
        let reward = reward_candidates(pkg, &current, tier, 1, &mut rng)?
            .into_iter().next().or_bad_request("当前没有可交换的同档收藏品")?;
        let option = format!("choice_ro4_sacrifice1_{}", tier + 2);
        let scene = format!("scene_ro4_sacrifice1_{}", tier);
        let seq = next_event_index(state)?;
        let id = id.to_owned();
        state.remove_value_with_delta(&["rlv2","current","inventory","relic",instance])?;
        current["inventory"]["relic"]
            .as_object_mut()
            .expect("validated relic")
            .remove(instance);
        let mut player = current["player"].take();
        super::super::rogue_4_relics::trade_rewards(
            state, pkg, &detail, &mut current, &mut player, false, now,
        )?;
        super::super::rogue_4_relics::project_layers(pkg, &detail, &mut current, &player);
        super::super::settle::mark_traded_relic(state, pkg, &current, &id)?;
        current["player"] = player;
        refresh_fragment_weights(pkg, &mut current)?;
        update_troop_weights(state, pkg, &mut current)?;
        super::super::rogue_4_refresh::refresh_projection(state, pkg, &mut current);
        pending_event("SCENE", seq, json!({"scene":{
            "id":scene,"choices":{(&option):1},
            "choiceAdditional":{(&option):{"rewards":[{"id":reward["id"],"type":"ITEM","count":1}]}},
            "independent":false,
        }}))
    } else {
        context["origin"].clone()
    };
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
) -> RuleResult<Vec<Value>> {
    let mut candidates = relic_candidates(pkg, current, tier..=tier)?;
    let mut items = Vec::new();
    for _ in 0..count.min(candidates.len()) {
        let index = super::super::rogue_4_challenge::choose_relic(pkg, current, &candidates, rng);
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
) -> RuleResult<Vec<&'a str>> {
    let detail = pkg.rogue_detail(THEME).or_bad_request("缺少萨卡兹主题数据")?;
    let rows = detail.list("Items").or_bad_request("缺少主题物品表")?;
    Ok(dtnext_data::record::key_values(Some(rows))
        .filter_map(|(id, item)| {
            (item.i64("Type") == Some(9)
                && item.i64("Rarity").is_some_and(|rarity| rarities.contains(&rarity))
                && !id.starts_with("rogue_4_relic_final_")
                && !id.starts_with("rogue_4_relic_encounter_")
                && super::super::content::base_relic_id(pkg, THEME, id) == id
                && !super::super::content::has_relic_family(pkg, current, id)
                && relic_upgrade(id).is_none_or(|(ty, upgrade)| {
                    super::super::rogue_4_upgrade::unlocked(current, ty, upgrade)
                }))
            .then_some(id)
        })
        .collect())
}

fn alchemy_tier(pkg: &Package, recipe: &Record<'_>) -> RuleResult<(&'static str, i64)> {
    let tier = recipe.enum_name("PoolRarity", "enum__Torappu_AlchemyPoolRarityType")
        .or_bad_request("原包解读配方的池档无效")?;
    // Pool classes and item rarity are different native enums.
    let name = match tier {
        "NORMAL" => "NORMAL",
        "RARE" => "RARE",
        "SUPER_RARE" => "SUPER_RARE",
        _ => return Err(RuleError::bad_request("原包解读配方没有有效的收藏品池档")),
    };
    let rarity = pkg.enum_value("enum__Torappu_RoguelikeGameItemRarity", name)
        .or_bad_request("原包缺少收藏品稀有度枚举")?;
    Ok((name, rarity))
}

fn alchemy_items(
    pkg: &Package,
    current: &Value,
    slots: [&Value; 2],
    rng: &mut SeededRng,
    stable_seed: u64,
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
                let id = super::super::content::effective_relic_id(pkg, current, id);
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
    use super::super::rogue_4_weights;
    let has_relic_policy = pkg.allows_custom_rlv2_rules() || current["game"]["mode"] == "CHALLENGE";
    if relic == total && !has_relic_policy {
        return Err(RuleError::bad_request("当前原包没有本档解读的收藏品池；未扣除思绪"));
    }
    let relic_plan = if relic > 0.0 && has_relic_policy {
        let (pool, rarity) = alchemy_tier(pkg, &recipe)?;
        let wants_two = recipe.list("FragmentTypeList")
            .is_some_and(|kinds| kinds.i64(0) == Some(WISH) && kinds.i64(1) == Some(WISH));
        let count = if wants_two { 2 } else { 1 };
        let normal = relic_candidates(pkg, current, rarity..=rarity)?;
        rogue_4_weights::require_alchemy_relics(pkg, current, &normal, pool, false, count)?;
        let special = if super::super::rogue_4_upgrade::unlocked(current, "ALCHEMY", "node_update_11") {
            let rarity = pkg.enum_value("enum__Torappu_RoguelikeGameItemRarity", "SUPER_RARE")
                .or_bad_request("原包缺少贵重收藏品稀有度")?;
            let candidates = relic_candidates(pkg, current, rarity..=rarity)?;
            rogue_4_weights::require_alchemy_relics(pkg, current, &candidates, pool, true, 2)?;
            Some(candidates)
        } else {
            None
        };
        Some((pool, count, normal, special))
    } else {
        None
    };
    // The original package can still settle the known outcomes of a mixed
    // recipe. An unavailable result is pinned to this run, event and unordered
    // pair of fragment instances, so retrying cannot reroll an unknown result.
    let mut stable_rng = SeededRng::new(stable_seed);
    let rng = if relic > 0.0 && !has_relic_policy { &mut stable_rng } else { rng };
    let stabilized = super::super::rogue_4_upgrade::unlocked(current, "ALCHEMY", "node_update_13");
    let era_fail = super::super::rogue_4_era::philosophy(current).map_or(0, |phase| [5, 10, 15][phase]);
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
        let improved = super::super::rogue_4_upgrade::unlocked(current, "ALCHEMY", "node_update_15");
        let (mut candidates, count, ssr) = match special {
            Some(candidates) if rng_below(rng, 100) < if improved { 25 } else { 10 } => (candidates, 2, true),
            _ => (normal, regular_count, false),
        };
        let mut items = Vec::with_capacity(count);
        for _ in 0..count {
            let index = rogue_4_weights::alchemy_relic_index(pkg, current, &candidates, pool, ssr, rng)?;
            let id = super::super::content::effective_relic_id(pkg, current, candidates.remove(index));
            items.push(json!({"id":id,"count":1}));
        }
        return Ok((items, ssr, false));
    }
    use super::super::economy::NativeResource;
    let (resource, count) = if roll < relic + shield {
        (NativeResource::Shield, rank * super::super::rogue_4_challenge::alchemy_shield_multiplier(current))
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
        let event = player["pending"]
            .as_array_mut()
            .expect("validated pending")
            .remove(0);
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
    RuleError::reject_if(first == second, "请选择两缕不同的思绪实例")?;
    let slots = [active(&current, first)?, active(&current, second)?];
    let event = next_event_index(state)?;
    let mut rng = SeededRng::new(seed(
        now,
        THEME,
        &format!("alchemy|{event}|{first}|{second}"),
    ));
    let mut pair = [first.as_str(), second.as_str()];
    pair.sort_unstable();
    let source_event = current["player"]["pending"][0]["index"].str_or_empty();
    let stable_seed = seed(
        current["game"]["start"].i64_or_zero(),
        THEME,
        &format!("alchemy-partial|{source_event}|{}|{}", pair[0], pair[1]),
    );
    let (items, ssr, failed) = alchemy_items(pkg, &current, slots, &mut rng, stable_seed)?;
    consume(&mut current, [first.as_str(), second.as_str()]);
    let extra = pkg.rogue_detail(THEME)
        .and_then(|detail| super::super::economy::NativeResource::Gold.id(&detail))
        .map_or(0, |gold| {
            buffs(pkg, &current)
                .filter(|buff| buff.key == "alchemy_extra_reward" && buff.label_value("id") == Some(gold))
                .filter_map(|buff| buff.num("count").map(|count| count as i64))
                .sum()
        });
    add_property_i64(&mut current["player"], "gold", extra);
    run_counter_add(state, &["sarkaz", "alchemy"], 1);
    run_counter_add(state, &["sarkaz", "goldGained"], extra);
    let pending = current["player"]["pending"]
        .as_array_mut()
        .expect("validated pending");
    pending.insert(
        0,
        pending_event("ALCHEMY_REWARD", event, json!({
            "alchemyReward": {"items":items, "isSSR":ssr, "isFail":failed}
        })),
    );
    write_current(state, current)?;
    if extra > 0 {
        super::super::rogue_4_challenge::update(state, pkg)?;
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
    let pending = player["pending"].as_array_mut().expect("validated pending");
    pending.remove(0);
    let pushes = RunRewards::new(pkg, THEME, &detail, now).item(state, &mut player, &mut current, &item)?;
    if let Some(next) = player["pending"]
        .as_array_mut()
        .and_then(|pending| pending.first_mut())
        .filter(|next| next["type"] == "ALCHEMY")
    {
        next["content"]["alchemy"]["canAlchemy"] = json!(can_alchemy(&current));
    }
    current["player"] = player;
    write_current(state, current)?;
    Ok(pushes)
}

const DEVELOPMENTS: &[&str] = &["rlv2", "run", "sarkaz", "developments"];

pub(in crate::rlv2) fn narrator(
    pkg: &Package,
    detail: &Record<'_>,
    predefined: Option<&str>,
    mode: &str,
    now: i64,
) -> RuleResult<Option<Value>> {
    if mode != "MONTH_TEAM" {
        return Ok(None);
    }
    let id = predefined.unwrap_or_default();
    let member = super::super::monthly::monthly_member(pkg, detail, THEME, id, now)
        .or_bad_request("讲述者尚未开放")?;
    super::super::monthly::build_character(pkg, THEME, member).map(Some)
}

pub(in crate::rlv2) fn finish_narrator(
    state: &mut PlayerState,
    pkg: &Package,
    mut current: Value,
) -> RuleResult {
    let path = ["rlv2", "run", "mappedCharacter"];
    let character = crate::ext::ext_get(state, &path).or_bad_request("没有待加入的讲述者")?;
    current["player"]["pending"]
        .as_array_mut().filter(|pending| !pending.is_empty()).or_bad_request("没有待确认的讲述者")?
        .remove(0);
    current["troop"]["chars"]["1"] = character;
    update_troop_weights(state, pkg, &mut current)?;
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
) -> RuleResult {
    super::super::rogue_4_upgrade::initialise(state, pkg, current, now)?;
    let mode = current["game"]["mode"].str_or_empty();
    if mode != "NORMAL" {
        return Ok(());
    }
    let active = unlocked.cloned().unwrap_or_else(|| json!({}));
    // The snapshot records ownership. Minimum grade is evaluated by the
    // package-linked growth selector at each appropriate phase.
    let gold = crate::rlv2::development::effects::linked(pkg,THEME,Some(&active),
        &current["game"],crate::rlv2::development::effects::Effect::OpeningGold,None);
    add_property_i64(&mut current["player"], "gold", gold);
    let value =
        |key| super::super::development::theme_display_total(pkg, THEME, Some(&active), key);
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
    super::super::development::rogue_4_battle_runes(pkg, unlocked.as_ref())
}

pub(in crate::rlv2) fn on_floor(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    player: &mut Value,
    floor: i64,
    now: i64,
) -> RuleResult {
    let detail = pkg.rogue_detail(THEME).or_internal("缺少萨卡兹主题数据")?;
    super::super::rogue_4_relics::floor_rewards(state, pkg, &detail, current, player, floor, now)
}

pub(in crate::rlv2) fn on_node(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    detail: &Record<'_>,
    current: &mut Value,
    node_type: i64,
    now: i64,
    event: i64,
) -> RuleResult {
    let mut player = current["player"].take();
    super::super::rogue_4_relics::node_rewards(
        state, pkg, detail, current, &mut player, node_type, now, event,
    )?;
    super::super::rogue_4_challenge::after_node(state, pkg, current, &mut player, node_type, now)?;
    current["player"] = player;
    Ok(())
}

pub(in crate::rlv2) fn finish_battle(pkg: &Package, current: &mut Value, old_level: i64, new_level: i64) -> RuleResult {
    if old_level >= new_level { return Ok(()); }
    let levels = table(pkg).and_then(|module| module.list("FragmentLevelData")).or_internal("缺少思绪等级表")?;
    for row in levels.records() {
        let level = row.require_i64("Key")?;
        if level > old_level && level <= new_level {
            let value = row.table("Value").or_internal("缺少思绪等级配置")?;
            limit_bonus(current, value.require_i64("WeightUp")?);
        }
    }
    Ok(())
}

pub(in crate::rlv2) fn battle_exp_bonus(state: &mut PlayerState, pkg: &Package, current: &Value, node_type: i64) -> i64 {
    let unlocked = crate::ext::ext_get(state, DEVELOPMENTS);
    use crate::rlv2::buffs::{EffectQuery, Phase, Stack, View};
    let growth = View::for_run(pkg, current).with_unlocked(unlocked.as_ref()).paid_growth(Phase::AfterBattle);
    let history: i64 = growth.percentages(
        EffectQuery::new("up_reward", "up", Stack::Sum).with_label("id", "rogue_4_exp"),
    ).sum();
    let inspiration = super::super::rogue_4_relics::inspiration_reward_percent(pkg, current, node_type, "rogue_4_exp")
        .unwrap_or(0);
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
    extra_fragments: i64,
) -> RuleResult<Vec<Value>> {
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
    let drops = super::super::rogue_4_weights::battle_drops(pkg, node_type, draw, &mut rng)?;
    for _ in 0..drops.fragment_count {
        let fragment = super::super::rogue_4_weights::battle_fragment(pkg, current, &mut rng)
            .or_bad_request("萨卡兹奖励组在当前主题找不到可发的思绪，未结算")?;
        grant(&fragment, 1);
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
        let mut eligible = relic_candidates(pkg, current, tier..=tier)?;
        eligible.retain(|id| !items.iter().any(|item: &Value| item["id"] == *id));
        if !eligible.is_empty() {
            let index = super::super::rogue_4_weights::battle_relic_index(pkg, current, &eligible, &mut rng)?;
            items.push(json!({"id":eligible[index],"count":1,"sub":items.len()}));
        }
    }
    if !items.is_empty() {
        rewards.push(json!({"index":rewards.len(),"done":0,"items":items}));
    }
    if !draw {
        rewards = super::super::rogue_4_relics::battle_drops(pkg, current, battle_id, node_type, outcome, perfect, rewards, now)?;
        for _ in 0..extra_fragments {
            let Some(id) = super::super::rogue_4_weights::battle_fragment(pkg, current, &mut rng) else { break; };
            rewards.push(json!({"index":rewards.len(),"done":0,"items":[{"id":id,"count":1,"sub":0}]}));
        }
    }
    Ok(rewards)
}
