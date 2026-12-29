use dtnext_rules_core::prelude::*;
use crate::*;
use crate::difficulty_effects;
use crate::buffs::{EffectQuery, Phase, Stack, View};
use crate::rogue_2_progress::{THEME, run_development};

pub(crate) fn opening(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let difficulty = difficulty_effects::current(pkg, current);
    let mut pushes = Vec::new();
    let before = current["module"]["san"]["sanity"].as_i64();
    if let Some(before) = before.filter(|_| difficulty.enabled("sanity")) {
        let after = (before + difficulty.count("sanity")).max(0);
        current["module"]["san"]["sanity"] = json!(after);
        pushes.push(push::message("rlv2SanRangeChg", json!({"sanAfter":after,"sanBefore":before})));
    }
    let Some(relic) = difficulty.opening_relic() else { return Ok(pushes) };
    gain_exploration_relic(state, pkg, current, THEME, relic, now)?;
    pushes.push(push::random_relic(relic));
    Ok(pushes)
}

pub(crate) fn enter_floor(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    zone: i64,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let detail=pkg.rogue_detail(THEME);
    let zone_id=format!("zone_{zone}");
    let floor_buffs = View::new(THEME).with_package(pkg).with_current(current).active(Phase::EnterFloor);
    let draws = floor_buffs.numbers(EffectQuery::new("zone_into_random_relic", "count", Stack::Sum)
        .with_label("zone", &zone_id).with_label("sub_type", "CURSE"))
        .map(|n| n as i64).sum();
    let gifts = curse_rewards(state, pkg, current, detail.as_ref(), draws, zone, now)?;
    crate::rogue_2_progress::note_zone(state, current, zone)?;
    let mut module = current["module"].take();
    grant_floor_dice(pkg, current, &mut module);
    current["module"] = module;
    let mut mutation = false;
    if held_buffs(pkg, current).any(|buff| buff.key == "zone_into_mutation") {
        if let Some(detail) = detail.as_ref() {
            crate::dice::grant_immediate_mutation(state, pkg, detail, current, &format!("relic-mutation|{zone}"))?;
            mutation = true;
        }
    }
    if mutation {
        state.save_part("troop", &current["troop"])?;
        crate::archive::collections::note_symbols(state, current)?;
    }
    let mut pushes=Vec::new();
    for relic in gifts {
        gain_exploration_relic(state,pkg,current,THEME,&relic,now)?;
        let relic_effects = View::new(THEME).with_package(pkg).definition(Phase::EnterFloor, &relic);
        let count = relic_effects.numbers(EffectQuery::new("immediate_mutation", "count", Stack::Sum))
            .map(|n| n as i64).sum::<i64>();
        if let Some(detail)=detail.as_ref().filter(|_|count>0) {
            for i in 0..count {
                let salt=if i==0 {relic.clone()} else {format!("{relic}|{i}")};
                crate::dice::grant_immediate_mutation(state,pkg,detail,current,&salt)?;
            }
            state.save_part("troop",&current["troop"])?;
            crate::archive::collections::note_symbols(state,current)?;
        }
        pushes.push(push::random_relic(&relic));
    }
    Ok(pushes)
}

fn curse_rewards(
    state: &mut PlayerState, pkg: &Package, current: &Value, detail: Option<&Record<'_>>, count: i64, zone: i64, now: i64,
) -> RuleResult<Vec<String>> {
    if count <= 0 {
        return Ok(Vec::new());
    }
    let detail = detail.or_bad_request("原包缺少水月与深蓝之树的主题资料")?;
    let seed = random::keyed(state, current, "pure-curse-gift", &zone.to_string());
    if !pkg.allows_custom_rlv2_rules() {
        let rows = rogue_2_archive::archive_rows(detail, "Relic")
            .or_bad_request("原包缺少水月与深蓝之树的收藏品图鉴")?;
        let mut candidates = Vec::new();
        for (id, row) in dtnext_data::record::key_values(Some(rows)) {
            if detail.dict_record("Items", id)
                .and_then(|item| item.enum_name("SubType", "enum__Torappu_RoguelikeGameItemSubType")) != Some("CURSE")
                || rogue_2_story::quest_relic(detail, id)
                || !common::enrollment_open(detail, row.str("EnrollId"), now)
                || has_relic(current, id)
            {
                continue;
            }
            detail.dict_record("Relics", id).or_bad_request("原包缺少遭诅古物效果")?;
            candidates.push(id.to_owned());
        }
        return Ok(pick_n(seed, &candidates, count as usize));
    }
    let missing = || RuleError::bad_request("自定义遭诅古物池的候选或权重无效");
    let pool=difficulty_effects::curse_pool(pkg)?;
    if pool.is_empty() {return Err(missing());}
    let mut candidates=Vec::new();
    for slot in pool {
        let id=slot.id.as_str();
        let weight=u64::from(slot.weight);
        if detail.dict_record("Relics",id).is_none()
            || detail.dict_record("Items",id)
                .and_then(|item|item.enum_name("SubType","enum__Torappu_RoguelikeGameItemSubType"))!=Some("CURSE") {return Err(missing());}
        if let Some(enroll)=&slot.enroll {
            let gate=detail.dict_record("Enrolls",enroll)
                .and_then(|r|r.i64("EnrollTime")).ok_or_else(missing)?;
            if now<gate {continue;}
        }
        if !has_relic(current,id) {candidates.push((id,weight));}
    }
    let mut result=Vec::new();
    let mut rng = SeededRng::new(seed);
    while (result.len() as i64)<count && !candidates.is_empty() {
        let total=candidates.iter().try_fold(0u64,|n,(_,w)|n.checked_add(*w)).ok_or_else(missing)?;
        let roll = (rng.next_f64() * total as f64) as u64;
        let index = dtnext_rules_core::random::weighted_at(roll, candidates.iter().map(|&(_, w)| w).enumerate())
            .ok_or_else(missing)?;
        result.push(candidates.remove(index).0.to_owned());
    }
    Ok(result)
}

pub(crate) fn grant_floor_dice(pkg: &Package, current: &Value, module: &mut Value) {
    let effects = View::new(THEME).with_package(pkg).with_current(current).bands(Phase::EnterFloor, true);
    let dice: i64 = effects.numbers(EffectQuery::new("zone_into_reward", "count", Stack::Sum)
        .with_label("id", "rogue_2_dice"))
        .map(|n| n as i64)
        .sum();
    if dice > 0 {
        let before = module["dice"]["count"].i64_or_zero();
        module["dice"]["count"] = json!(before.saturating_add(dice));
    }
}

pub(crate) fn battle_runes(state: &mut PlayerState, pkg: &Package, zone: i64) -> Vec<Value> {
    let current = state.get(&["rlv2", "current"]).unwrap_or(Value::Null);
    let effects = difficulty_effects::current(pkg, &current);
    let unlocked = run_development(state);
    let mut runes = Vec::new();
    if let Some(card) = battle_dice_card(pkg, &current) {
        let count = battle_dice_limit(pkg, &current);
        runes.push(json!({"key":"misc_insert_token_card","blackboard":[
            {"key":"token_key","valueStr":card},number("level",1.0),number("skill",0.0),number("cnt",count as f64)
        ]}));
    }
    // Owned status intentionally includes used slots here: old Caerula saves
    // keep passive battle properties in those slots. Other themes opt out.
    let event = View::new(THEME).with_package(pkg).with_current(&current)
        .with_unlocked(unlocked.as_ref()).active_with_used(Phase::Battle, true);
    for buff in event.into_buffs().filter(|b| matches!(b.key.as_str(),
        "char_attribute_mul" | "char_attribute_add" | "level_char_limit_add" |
        "global_buff_normal" | "global_buff_stack" | "enemy_attribute_add" | "enemy_attribute_mul")) {
        // This theme's original wire contract preserves nullable numbers on
        // label entries; blackboard order and independent items are untouched.
        let board: Vec<_> = buff.entries.into_iter().map(|(key,value,text)|
            json!({"key":key,"value":value,"valueStr":text})).collect();
        runes.push(json!({"key":buff.key,"blackboard":board}));
    }
    for (effect, prefab, attr, selector, percent) in [
        ("ep", "rogue_2_ep_damage_scale", "ep_damage_scale", None, true),
        ("boss.atkDef", "enemy_atk_down", "atk", Some("BOSS"), true),
        ("boss.atkDef", "enemy_def_down", "def", Some("BOSS"), true),
        ("enemy.move", "enemy_move_speed_down", "move_speed", None, true),
        ("enemy.asp", "enemy_attack_speed_down", "attack_speed", None, false),
        ("elite.hp", "enemy_max_hp_down", "max_hp", Some("ELITE|BOSS"), true),
        ("elite.atkDefHp", "enemy_atk_down", "atk", Some("ELITE|BOSS"), true),
        ("elite.atkDefHp", "enemy_def_down", "def", Some("ELITE|BOSS"), true),
        ("elite.atkDefHp", "enemy_max_hp_down", "max_hp", Some("ELITE|BOSS"), true),
    ] {
        if effects.enabled(effect) {
            let n = if percent { 1.0 + effects.fraction(effect) } else { effects.count(effect) as f64 };
            runes.push(global(prefab, attr, n, selector));
        }
    }
    if effects.enabled("spawn.duration") {
        runes.push(json!({"key":"global_buff_normal","blackboard":[
            {"key":"key","valueStr":"rogue_2_enroll_3_difficulty_18"},
            number("duration", effects.count("spawn.duration") as f64),
            number("atk", effects.fraction("spawn.atk")),
            number("damage_resistance", -effects.fraction("spawn.resist")),
        ]}));
    }
    if effects.enabled("floor.atk") || effects.enabled("floor.hp") {
        // 抓包每个楼层重复一组倍率，客户端逐组叠乘。
        let layers = if zone == 7 {
            crate::ext::ext_get(state, &["rlv2", "portal", "hidden", "7"])
                .and_then(|origin| origin["returnZone"].as_i64())
                .unwrap_or(5)
        } else {
            zone
        }
        .clamp(1, 6);
        for _ in 0..layers {
            runes.push(global(
                "enemy_atk_down",
                "atk",
                1.0 + effects.fraction("floor.atk"),
                None,
            ));
            runes.push(global(
                "enemy_max_hp_down",
                "max_hp",
                1.0 + effects.fraction("floor.hp"),
                None,
            ));
        }
    }
    runes
}

// 战斗卡、预投结果及实际结算共用分队配置的总次数，并非额外增加的次数。
pub(crate) fn battle_dice_limit(pkg: &Package, current: &Value) -> i64 {
    let effects = View::new(THEME).with_package(pkg).with_current(current).bands(Phase::Battle, true);
    effects.numbers(EffectQuery::new("battle_dice_up", "count", Stack::Max))
        .map(|count| count as i64)
        .max()
        .unwrap_or(1)
}

pub(crate) fn battle_dice_card(pkg: &Package, current: &Value) -> Option<String> {
    let id = current["module"]["dice"]["id"]
        .as_str()
        .unwrap_or("rogue_2_dice_1");
    let dice = pkg.rogue_module(THEME)?.table("Dice")?;
    let card = dice.dict_record("Dice", id)?.str("BattleDiceId")?;
    let detail = pkg.rogue_detail(THEME)?;
    detail.dict_record("Traps", card)?
        .str("TrapId")
        .map(str::to_owned)
}

pub(crate) fn band_buffs<'a>(
    pkg: &'a Package,
    current: &'a Value,
    phase: &str,
) -> impl Iterator<Item = RelicBuff> + 'a {
    crate::buffs::View::new(THEME).with_package(pkg).with_current(current).bands_at(phase,true)
}

pub(crate) fn held_buffs<'a>(
    pkg: &'a Package,
    current: &'a Value,
) -> impl Iterator<Item = RelicBuff> + 'a {
    crate::content::inventory_buffs(pkg, current, THEME, true)
}

fn number(key: &str, value: f64) -> Value {
    json!({"key":key,"value":value})
}

fn global(key: &str, attr: &str, value: f64, selector: Option<&str>) -> Value {
    let mut board = vec![json!({"key":"key","valueStr":key}), number(attr, value)];
    if let Some(selector) = selector {
        board.push(json!({"key":"selector.enemy_level_type","valueStr":selector}));
    }
    json!({"key":"global_buff_normal","blackboard":board})
}
