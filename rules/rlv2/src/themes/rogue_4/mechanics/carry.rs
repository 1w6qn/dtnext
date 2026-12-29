use super::development::DEVELOPMENTS;
use super::*;

/// 「在路上」只改首次招募希望；按本次招募来源的培养阶段选取天赋档位。
pub(crate) fn tinman_recruit_hope_delta(theme: &str, source: &Value) -> i64 {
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

pub(crate) fn update_troop_weights(state: &mut PlayerState, pkg: &Package, current: &mut Value) -> RuleResult {
    let learned = crate::ext::ext_get(state, DEVELOPMENTS);
    let carry_raises = crate::development::effects::carry_raises(pkg, learned.as_ref(), &current["game"]);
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

pub(crate) fn check_move(current: &Value) -> RuleResult {
    if weight_state(current) == 2 {
        Err(RuleError::bad_request("思维负荷超过阻滞点"))
    } else {
        Ok(())
    }
}

pub(crate) fn move_cost(state: &mut PlayerState, current: &mut Value) {
    if weight_state(current) == 1 {
        inventory::spend_hp_keep_one(state, THEME, &mut current["player"], 1);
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

pub(crate) fn refresh_troop(state: &mut PlayerState, pkg: &Package) -> RuleResult {
    if let Ok(mut current) = current(state) {
        update_troop_weights(state, pkg, &mut current)?;
        state.set_value(FRAGMENT, current["module"]["fragment"].take())?;
    }
    Ok(())
}
