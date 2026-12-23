use dtnext_rules_core::prelude::*;
use super::super::*;
use crate::rlv2::difficulty_effects::number_after;
use crate::rlv2::runes::Runes;

const THEME: &str = super::super::rogue_4_mechanics::THEME;
const LAST_DEPARTURE: &[&str] = &["rlv2", "run", "sarkaz", "eraDeparture"];
const PROSPERITY: &str = "rogue_4_disaster_8";
const PARADOX: &str = "rogue_4_disaster_9";

fn current_id(current: &Value) -> Option<&str> {
    current["module"]["disaster"]["curDisaster"].as_str()
}

fn active(current: &Value) -> Option<(u8, usize)> {
    let id = current_id(current)?.strip_prefix("rogue_4_disaster_")?;
    let (kind, grade) = id.split_once('_')?;
    let phase = match grade {
        "a" => 0,
        "b" => 1,
        "c" => 2,
        _ => return None,
    };
    Some((kind.parse().ok()?, phase))
}

pub(in crate::rlv2) fn shop_multiplier(current: &Value) -> f64 {
    match active(current) {
        Some((4, 0 | 1)) => 1.5,
        Some((4, 2)) => 2.0,
        _ => 1.0,
    }
}

pub(in crate::rlv2) fn idea_weight_add(pkg: &Package, current: &Value) -> i64 {
    active_rule(pkg,current).and_then(|row| number_after(row.str("FunctionDesc")?, "构想的负荷", ""))
        .unwrap_or_default()
}

fn active_rule<'a>(pkg: &'a Package, current: &Value) -> Option<Record<'a>> {
    super::super::difficulty_effects::module_row(pkg, THEME, "Disaster", "DisasterData", current_id(current)?)
}

pub(in crate::rlv2) fn philosophy(current: &Value) -> Option<usize> {
    active(current).and_then(|(era, phase)| (era == 7).then_some(phase))
}

pub(in crate::rlv2) fn prosperity(current: &Value) -> bool {
    active(current).is_some_and(|(era, _)| era == 8)
}

pub(in crate::rlv2) fn alchemy_blocked(current: &Value, now: i64, index: i64) -> bool {
    philosophy(current).is_some_and(|phase| {
        let mut rng = SeededRng::new(seed(now, THEME, &format!("philosophy-node|{index}")));
        rng_below(&mut rng, 100) < [5, 10, 15][phase]
    })
}

fn notice(gain: bool, id: &str) -> Value {
    push::message("rlv2DisasterChange", json!({"gain":gain,"disasterId":id}))
}

fn change(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    next: Option<(&str, i64)>,
) -> RuleResult<Vec<Value>> {
    let previous = current_id(current).map(str::to_owned);
    let mut pushes = Vec::new();
    if let Some(id) = previous
        .as_deref()
        .filter(|id| next.is_none_or(|(new, _)| new != *id))
    {
        pushes.push(notice(false, id));
    }
    if let Some((id, steps)) = next {
        let path = ["rlv2", "outer", THEME, "collect", "disaster", id];
        if state
            .get(&path)
            .and_then(|entry| entry["state"].as_i64())
            .unwrap_or(0)
            < 2
        {
            state.set_value(&path, json!({"state":2,"progress":null}))?;
        }
        current["module"]["disaster"] = json!({"curDisaster":id,"disperseStep":steps});
        if previous.as_deref() != Some(id) {
            pushes.push(notice(true, id));
        }
    } else {
        current["module"]["disaster"] = json!({"curDisaster":null,"disperseStep":0});
    }
    super::super::rogue_4_mechanics::refresh_fragment_weights(pkg, current);
    Ok(pushes)
}

pub(in crate::rlv2) fn clear(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
) -> RuleResult<Vec<Value>> {
    change(state, pkg, current, None)
}

pub(in crate::rlv2) fn on_node_leave(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    now: i64,
    zone: i64,
    node_index: &str,
    roll_natural: bool,
) -> RuleResult<Vec<Value>> {
    let trace_length = current["player"]["trace"].as_array().map_or(0, Vec::len);
    let departure = json!([zone, node_index, trace_length]);
    if crate::ext::ext_get(state, LAST_DEPARTURE).as_ref() == Some(&departure) {
        return Ok(Vec::new());
    }
    crate::ext::ext_set(state, LAST_DEPARTURE, departure)?;
    let terminal = current["map"]["zones"][zone.to_string()]["id"] == super::super::rogue_4_rescue::TERMINAL_ZONE;
    if current_id(current).is_some() {
        let remaining = current["module"]["disaster"]["disperseStep"].i64_or_zero();
        if remaining <= 1 {
            let mut pushes = clear(state, pkg, current)?;
            if terminal {
                pushes.extend(enter_king(state, pkg, current, now, zone)?);
            }
            return Ok(pushes);
        }
        current["module"]["disaster"]["disperseStep"] = json!(remaining - 1);
        return Ok(Vec::new());
    }
    if terminal {
        enter_king(state, pkg, current, now, zone)
    } else if roll_natural {
        roll(state, pkg, current, now, zone, node_index, None)
    } else {
        Ok(Vec::new())
    }
}

pub(in crate::rlv2) fn enter_paradox(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    now: i64,
    zone: i64,
) -> RuleResult<Vec<Value>> {
    if current_id(current).is_some() {
        return Ok(Vec::new());
    }
    roll(state, pkg, current, now, zone, "entry", Some(PARADOX))
}

pub(in crate::rlv2) fn enter_king(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    now: i64,
    zone: i64,
) -> RuleResult<Vec<Value>> {
    if current_id(current).is_some() {
        return Ok(Vec::new());
    }
    roll(state, pkg, current, now, zone, "entry", Some("rogue_4_disaster_2"))
}

pub(in crate::rlv2) fn start_prosperity(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let zone = current["player"]["cursor"]["zone"].as_i64().unwrap_or(1);
    roll(state, pkg, current, now, zone, "window", Some(PROSPERITY))
}

pub(in crate::rlv2) fn extend(current: &mut Value, steps: i64) {
    if steps > 0 && current_id(current).is_some() {
        let remaining = &mut current["module"]["disaster"]["disperseStep"];
        *remaining = json!(remaining.as_i64().unwrap_or(0).saturating_add(steps));
    }
}

fn roll(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    _now: i64,
    zone: i64,
    node_index: &str,
    forced: Option<&str>,
) -> RuleResult<Vec<Value>> {
    let floor = super::super::rogue_4_story::stage_pool_floor(current, zone);
    let position = usize::try_from(floor.saturating_sub(1)).unwrap_or(0);
    let grade = current["game"]["equivalentGrade"]
        .as_i64()
        .filter(|grade| *grade > 0)
        .or_else(|| current["game"]["modeGrade"].as_i64())
        .unwrap_or(0);
    let difficulty = if grade > 0 { difficulty_effects::at(pkg,THEME,"NORMAL",grade) }
        else { difficulty_effects::current(pkg,current) };
    let profile = if pkg.allows_custom_rlv2_rules() { Some(catalog::loaded(pkg)?.table("rogue_4.localDifficultyEra")) } else { None };
    let base_rate = profile.and_then(|data|data["naturalRate"].as_f64());
    if forced.is_none() && base_rate.is_none() { return Ok(Vec::new()); }
    let mut rate = base_rate.unwrap_or_default();
    if difficulty.enabled("era.rateUp") {
        rate += profile.and_then(|data|data["rateByFloor"].get(position)?.as_f64()).unwrap_or_default();
    }
    if current["module"]["fragment"]["fragments"]
        .as_object()
        .is_some_and(|slots| {
            slots.values().any(|slot| {
                slot["id"].as_str() == Some("rogue_4_fragment_D_18") && slot["used"] != true
            })
        })
    {
        rate += profile.and_then(|data|data["ropeRate"].as_f64()).unwrap_or_default();
    }
    let mut duration: i64 = if forced == Some(PROSPERITY) { 6 } else { 5 };
    if let Some(items) = current["inventory"]["relic"].as_object() {
        for item in items.values().filter_map(|item| item["id"].as_str()) {
            for buff in relic_buffs(pkg, THEME, item).into_iter().flatten() {
                for (key, value, text) in buff.entries {
                    match (buff.key.as_str(), key.as_str()) {
                        ("disaster_rate_up", "rate") => {
                            rate += text
                                .as_deref()
                                .and_then(|rates| rates.split(',').nth(position))
                                .and_then(|rate| rate.parse::<f64>().ok())
                                .unwrap_or_default()
                        }
                        ("extend_disaster", "step") => {
                            duration = duration.saturating_add(value.unwrap_or_default() as i64)
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    let mut rng = SeededRng::new(crate::rlv2::random::RunRandom::load(state)?.derive(crate::rlv2::random::RngDomain::Mechanism, &["rogue_4/disaster", &zone.to_string(),node_index]));
    if forced.is_none() && (rng_below(&mut rng, 10_000) as f64) >= rate * 10_000.0 {
        return Ok(Vec::new());
    }
    let level = difficulty.count("era.phase");
    let Some(rows) = pkg.rogue_module(THEME)
        .and_then(|module| module.table("Disaster"))
        .and_then(|disaster| disaster.list("DisasterData"))
    else {
        return Ok(Vec::new());
    };
    let required =
        forced.or_else(|| super::super::rogue_4_story::is_travel(current, zone).then_some(PARADOX));
    let candidates: Vec<_> = (0..rows.len())
        .filter_map(|index| {
            let entry = rows.table(index)?;
            let row = entry.table("Value")?;
            let kind = row.str("Type")?;
            if row.i64("Level") != Some(level)
                || required.map_or(matches!(kind, PROSPERITY | PARADOX), |id| kind != id)
            {
                return None;
            }
            entry.str("Key")
        })
        .collect();
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    let id = candidates[rng_below(&mut rng, candidates.len())];
    change(state, pkg, current, Some((id, duration.max(1))))
}

pub(in crate::rlv2) fn battle_runes(pkg: &Package, current: &Value, zone: i64) -> Vec<Value> {
    let difficulty = difficulty_effects::current(pkg, current);
    let mut runes = Runes::new(THEME);
    let floor = super::super::rogue_4_story::stage_pool_floor(current,zone).clamp(0,difficulty_effects::last_main_floor(pkg,THEME));
    for (source, prefab, attr) in [
        ("floor.atk","enemy_atk_down","atk"),("floor.hp","enemy_max_hp_down","max_hp"),
    ] {
        if difficulty.enabled(source) {
            for _ in 0..floor { runes.global(prefab,&[(attr,1.0+difficulty.fraction(source))]); }
        }
    }
    for (source,prefab,attr,base) in [
        ("elite.hp","enemy_max_hp_down","max_hp",1.0),
        ("elite.atk","enemy_atk_down","atk",1.0),
        ("elite.resist","enemy_damage_resistance[inf]","damage_resistance",0.0),
    ] {
        if difficulty.enabled(source) {
            runes.targeted(prefab,&[(attr,base+difficulty.fraction(source))],&[("selector.enemy_level_type","ELITE|BOSS")]);
        }
    }
    if difficulty.enabled("spike.hp") {
        let value = difficulty.fraction("spike.hp");
        runes.emit("char_attribute_mul",&[("max_hp",value)],&[("selector.profession","trap"),("selector.char","trap_760_skztzs")]);
        runes.emit("enemy_attribute_mul",&[("max_hp",value)],&[("selector.enemy","enemy_2073_skzrck")]);
    }
    if difficulty.enabled("deploy") {
        runes.attr("level_char_limit_add",&[("value",difficulty.count("deploy") as f64)]);
    }
    // The native modifier filters DARK elemental damage at application;
    // attaching it to allies changes incoming Necrosis, not all damage.
    if difficulty.enabled("necrosis.received") {
        runes.targeted(
            "damage_scale[ep_dark]",
            &[("ep_damage_scale", 1.0 + difficulty.fraction("necrosis.received"))],
            &[("selector.side", "ally")],
        );
    }
    // The native template adds/removes PHYSICAL_AND_MAGICAL resistance as
    // each owner enters/leaves [g]rogue_4_apoptosis; no static tile snapshot.
    if difficulty.enabled("era.enemy.resist") {
        runes.targeted(
            "rogue_4_difficulty_buff_11",
            &[("damage_resistance", difficulty.fraction("era.enemy.resist"))],
            &[("selector.side", "enemy")],
        );
    }
    let Some(row) = active_rule(pkg,current) else { return runes.entries; };
    let text = row.str("FunctionDesc").unwrap_or_default();
    let percent = |before| number_after(text,before,"%").map(|n|n as f64/100.0);
    let n = |before| number_after(text,before,"").map(|n|n as f64);
    if text.contains("出现额外的<年代之刺>") {
        runes.prefab("level_hidden_group_enable","calamity",&[]);
    }
    if let Some(scale)=percent("<年代之刺>与<饮泣之刺>的最大生命值提升") {
        runes.emit("char_attribute_mul",&[("max_hp",scale)],&[("selector.profession","trap"),("selector.char","trap_760_skztzs")]);
        runes.emit("enemy_attribute_mul",&[("max_hp",scale)],&[("selector.enemy","enemy_2073_skzrck")]);
    }
    if let Some(scale)=percent("【萨卡兹】敌人的攻击力") {
        runes.targeted("enemy_atk_down",&[("atk",1.0+scale)],&[("selector.tag","sarkaz")]);
    }
    if text.contains("印痕中的干员无法主动撤退") {runes.global("rogue_4_disaster_buff_8",&[]);}
    if let Some(loss)=percent("部署时损失当前生命值的") {runes.global("deploy_damage_except_trap[once]",&[("hp_ratio",loss)]);}
    if let Some(cost)=n("所有友方单位部署费用") {runes.attr("char_attribute_add",&[("cost",cost)]);}
    if let Some(hp)=percent("所有敌人生命值") {runes.global("enemy_max_hp_down",&[("max_hp",1.0+hp)]);}
    if let Some(limit)=n("可部署人数") {runes.attr("level_char_limit_add",&[("value",limit)]);}
    if let Some(hp)=percent("我方单位最大生命值提升") {runes.attr("char_attribute_mul",&[("max_hp",hp)]);}
    if text.contains("我方单位的形象不再可见") {runes.prefab("char_ability_new","rogue_3_SetSpineColorBalck",&[]);}
    runes.entries
}
