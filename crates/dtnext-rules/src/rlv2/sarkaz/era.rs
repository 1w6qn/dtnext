//! 萨卡兹年代的离开节点时机、档案和效果。
use super::super::*;

const THEME: &str = super::super::sarkaz_mechanics::THEME;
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

pub(in crate::rlv2) fn idea_weight_add(current: &Value) -> i64 {
    match active(current) {
        Some((5, phase)) => [1, 1, 2][phase],
        _ => 0,
    }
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
    json!({"path":"rlv2DisasterChange","payload":{"gain":gain,"disasterId":id}})
}

fn change(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    next: Option<(&str, i64)>,
) -> Result<Vec<Value>, RuleError> {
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
    super::super::sarkaz_mechanics::refresh_fragment_weights(pkg, current);
    Ok(pushes)
}

pub(in crate::rlv2) fn clear(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
) -> Result<Vec<Value>, RuleError> {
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
) -> Result<Vec<Value>, RuleError> {
    let trace_length = current["player"]["trace"].as_array().map_or(0, Vec::len);
    let departure = json!([zone, node_index, trace_length]);
    if crate::ext::ext_get(state, LAST_DEPARTURE).as_ref() == Some(&departure) {
        return Ok(Vec::new());
    }
    crate::ext::ext_set(state, LAST_DEPARTURE, departure)?;
    let terminal = current["map"]["zones"][zone.to_string()]["id"] == super::super::sarkaz_rescue::TERMINAL_ZONE;
    if current_id(current).is_some() {
        let remaining = current["module"]["disaster"]["disperseStep"]
            .as_i64()
            .unwrap_or(0);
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
) -> Result<Vec<Value>, RuleError> {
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
) -> Result<Vec<Value>, RuleError> {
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
) -> Result<Vec<Value>, RuleError> {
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
    now: i64,
    zone: i64,
    node_index: &str,
    forced: Option<&str>,
) -> Result<Vec<Value>, RuleError> {
    let floor = super::super::sarkaz_story::stage_pool_floor(current, zone);
    let position = usize::try_from(floor.saturating_sub(1)).unwrap_or(0);
    let grade = current["game"]["equivalentGrade"]
        .as_i64()
        .filter(|grade| *grade > 0)
        .or_else(|| current["game"]["modeGrade"].as_i64())
        .unwrap_or(0);
    // 国服 2025-01-20 的难度符文组与「时与光」内容包黑板叠加。
    // 灾祸表无基础概率或自然候选权重，基础仍沿用 30% 与等权候选。
    let mut rate = 0.30;
    if grade >= 2 {
        rate += [0.0, 0.0, 0.10, 0.15, 0.20, 0.20, 0.20]
            .get(position)
            .copied()
            .unwrap_or_default();
    }
    if current["module"]["fragment"]["fragments"]
        .as_object()
        .is_some_and(|slots| {
            slots.values().any(|slot| {
                slot["id"].as_str() == Some("rogue_4_fragment_D_18") && slot["used"] != true
            })
        })
    {
        rate += 0.10;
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
    let mut rng = SeededRng::new(seed(now, THEME, &format!("disaster|{zone}|{node_index}")));
    if forced.is_none() && (rng_below(&mut rng, 10_000) as f64) >= rate * 10_000.0 {
        return Ok(Vec::new());
    }
    let level = 1 + i64::from(grade >= 6) + i64::from(grade >= 12);
    let Some(rows) = pkg
        .record(RLV2_TABLE, RLV2_MODULES, THEME)
        .and_then(|module| module.table("Disaster"))
        .and_then(|disaster| disaster.list("DisasterData"))
    else {
        return Ok(Vec::new());
    };
    let required =
        forced.or_else(|| super::super::sarkaz_story::is_travel(current, zone).then_some(PARADOX));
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

pub(in crate::rlv2) fn battle_runes(current: &Value) -> Vec<Value> {
    let Some((kind, phase)) = active(current) else {
        return Vec::new();
    };
    let rune = |key: &str, blackboard: Value| json!({"key":key,"blackboard":blackboard});
    // 2025-01-20 moveAndBattleStart 抓包给出 C 阶战斗符文；各档数值按内容包 DisasterData。
    match kind {
        1 => {
            let scale = [1.0, 1.5, 2.0][phase];
            vec![
                rune(
                    "level_hidden_group_enable",
                    json!([{"key":"key","valueStr":"calamity"}]),
                ),
                rune(
                    "char_attribute_mul",
                    json!([
                        {"key":"selector.profession","valueStr":"trap"},
                        {"key":"selector.char","valueStr":"trap_760_skztzs"},
                        {"key":"max_hp","value":scale}
                    ]),
                ),
                rune(
                    "enemy_attribute_mul",
                    json!([
                        {"key":"selector.enemy","valueStr":"enemy_2073_skzrck"},
                        {"key":"max_hp","value":scale}
                    ]),
                ),
            ]
        }
        2 => vec![
            rune(
                "global_buff_normal",
                json!([
                    {"key":"key","valueStr":"enemy_atk_down"},
                    {"key":"selector.tag","valueStr":"sarkaz"},
                    {"key":"atk","value":([1.2, 1.35, 1.5][phase])}
                ]),
            ),
            // 2.7.71 的印痕模板检查此全局标记，再在印痕内施加禁撤。
            rune(
                "global_buff_normal",
                json!([{"key":"key","valueStr":"rogue_4_disaster_buff_8"}]),
            ),
        ],
        3 => vec![rune(
            "global_buff_normal",
            json!([
                {"key":"key","valueStr":"deploy_damage_except_trap[once]"},
                {"key":"hp_ratio","value":([0.25, 0.5, 0.7][phase])}
            ]),
        )],
        4 => vec![rune(
            "char_attribute_add",
            json!([{"key":"cost","value":([2, 3, 5][phase])}]),
        )],
        5 => vec![rune(
            "global_buff_normal",
            json!([
                {"key":"key","valueStr":"enemy_max_hp_down"},
                {"key":"max_hp","value":([1.2, 1.3, 1.5][phase])}
            ]),
        )],
        6 => vec![rune(
            "level_char_limit_add",
            json!([{"key":"value","value":([-1, -2, -3][phase])}]),
        )],
        8 => vec![rune(
            "char_attribute_mul",
            json!([{"key":"max_hp","value":([0.2, 0.3, 0.5][phase])}]),
        )],
        9 => vec![rune(
            "char_ability_new",
            json!([{"key":"key","valueStr":"rogue_3_SetSpineColorBalck"}]),
        )],
        _ => Vec::new(),
    }
}
