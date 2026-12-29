use super::*;

pub(super) struct Paradigm<'a> {
    id: &'a str,
    next: Option<&'a str>,
    previous: Option<&'a str>,
}

pub(super) fn max_chaos_slots(chaos: &Record<'_>) -> RuleResult<usize> {
    let slots = chaos.table("ModuleConsts").or_internal("缺少坍缩模块常量")?.require_i64("MaxChaosSlot")?;
    usize::try_from(slots).map_err(|_| RuleError::internal("坍缩槽位上限无效"))
}

pub(super) fn paradigms<'a>(chaos: &Record<'a>) -> RuleResult<Vec<Paradigm<'a>>> {
    let rows = chaos.list("ChaosDatas").or_internal("缺少坍缩范式配置")?;
    (0..rows.len()).map(|i| {
        let entry = rows.table(i).or_internal("坍缩范式配置无效")?;
        let row = entry.table("Value").or_internal("缺少坍缩范式内容")?;
        Ok(Paradigm {
            id: entry.require_str("Key")?,
            next: row.nonempty_str("NextChaosId"),
            previous: row.nonempty_str("PrevChaosId"),
        })
    }).collect()
}

/// Captured once from the active paradigm at the start of the selected option.
pub(crate) struct ChoiceDequantization {
    pub(super) chance: f64,
    pub(super) extra: i64,
    before_value: i64,
    before_level: i64,
    pub(super) key: String,
}

pub(crate) fn prepare_choice_dequantization(
    pkg: &Package, current: &Value, event: &str, choice: &str,
) -> Option<ChoiceDequantization> {
    let table = chaos_data(pkg)?;
    let base = table.dict_record("ChaosDatas", "rogue_3_chaos_1")?;
    let chaos = &current["module"]["chaos"];
    let owned = |id: &str| chaos["chaosList"].array_items().any(|row| row.as_str() == Some(id));
    let active = if let Some(next) = base.nonempty_str("NextChaosId").filter(|id| owned(id)) {
        table.dict_record("ChaosDatas", next)?
    } else if owned(base.str("ChaosId")?) {
        base
    } else {
        return None;
    };
    // The original package exposes this particular effect as explicit function
    // text, not a generic combat Buff or an extra roll tied to all chaos changes.
    let effect = active.str("FunctionDesc")?
        .strip_prefix("在非战斗节点选项中付出希望、源石锭或增长坍缩值时，有")?;
    let (chance, extra) = effect.split_once("%概率提升")?;
    let chance: u32 = chance.parse().ok().filter(|percent: &u32| *percent <= 100)?;
    let extra: i64 = extra.strip_suffix('点')?.parse().ok().filter(|amount: &i64| *amount > 0)?;
    Some(ChoiceDequantization {
        chance: f64::from(chance) / 100.0,
        extra,
        before_value: chaos["value"].i64_or_zero(),
        before_level: chaos["level"].i64_or_zero(),
        key: format!("{event}|{choice}"),
    })
}

impl ChoiceDequantization {
    /// One attempt for the whole option. A payment and a rise together are one
    /// trigger, and the increment from this very effect cannot trigger itself.
    pub(crate) fn finish(
        self, state: &mut PlayerState, pkg: &Package, current: &mut Value, player: &mut Value,
        paid: bool, collapse_growth_already_rewarded: bool,
    ) -> RuleResult {
        let before_bonus = current["module"]["chaos"]["value"].i64_or_zero();
        let grew_during_choice = before_bonus > self.before_value;
        if (!paid && !grew_during_choice) || before_bonus == i64::MAX
            || !rng_chance(&mut SeededRng::new(random::draw(state, current, "sami-dequantize", &self.key)?), self.chance)
        {
            return Ok(());
        }
        let prior_delta = grew_during_choice.then(|| current["module"]["chaos"]["deltaChaos"].clone());
        change(state, current, pkg, self.extra)?;
        let after = current["module"]["chaos"]["value"].i64_or_zero();
        if after <= before_bonus {
            return Ok(());
        }
        if let Some(prior) = prior_delta {
            // The client receives one option result, so retain any paradigms
            // crossed by the base increase as well as by the extra increase.
            let delta = &mut current["module"]["chaos"]["deltaChaos"];
            let ids: Vec<Value> = prior["dChaos"].array_items()
                .chain(delta["dChaos"].array_items()).cloned().collect();
            delta["preLevel"] = json!(self.before_level);
            delta["dValue"] = json!(after.saturating_sub(self.before_value));
            delta["dChaos"] = json!(ids);
        }
        if !collapse_growth_already_rewarded {
            growth_reward(state, pkg, current, player, before_bonus);
        }
        Ok(())
    }
}

pub(super) fn pick<'a, T>(candidates: &'a [T], rng: &mut SeededRng) -> Option<&'a T> {
    candidates.get((rng.next_f64() * candidates.len() as f64) as usize)
}

pub(super) fn next_paradigm<'a>(
    data: &[Paradigm<'a>],
    list: &[String],
    slots: usize,
    predict: &str,
    rng: &mut SeededRng,
) -> Option<(Option<usize>, &'a str)> {
    let mut choices: Vec<_> = list
        .iter()
        .enumerate()
        .filter_map(|(index, id)| {
            Some((Some(index), data.iter().find(|entry| entry.id == id)?.next?))
        })
        .collect();
    if list.len() < slots {
        choices.extend(
            data.iter()
                .filter(|entry| {
                    entry.previous.is_none()
                        && !list
                            .iter()
                            .any(|id| id == entry.id || entry.next == Some(id.as_str()))
                })
                .map(|entry| (None, entry.id)),
        );
    }
    choices
        .iter()
        .find(|entry| entry.1 == predict)
        .or_else(|| pick(&choices, rng))
        .copied()
}

pub(crate) fn change(state: &mut PlayerState, current: &mut Value, pkg: &Package, delta: i64) -> RuleResult {
    apply_change(state, current, pkg, delta, true).map(drop)
}

// 宣告通过 rlv2ChaosChange 单独通知范式消退，保留此前的 deltaChaos（抓包 1815、2011）。
pub(in super::super) fn declare_totem(state: &mut PlayerState, current: &mut Value, pkg: &Package, reduction: i64) -> RuleResult<Vec<String>> {
    apply_change(state, current, pkg, -reduction, false)
}

fn apply_change(
    state: &mut PlayerState, current: &mut Value, pkg: &Package, delta: i64, update_delta: bool,
) -> RuleResult<Vec<String>> {
    let data = chaos_data(pkg).or_internal("缺少坍缩模块配置")?;
    let mode = current["game"]["mode"].str_or_empty();
    let ranges = chaos_ranges(pkg, &data, mode, grade(current), current["game"]["predefined"].as_str())
        .or_internal("坍缩等级配置无效")?;
    let slots = max_chaos_slots(&data)?;
    let data = paradigms(&data)?;
    let chaos = current.pointer("/module/chaos").filter(|c| c.is_object()).or_internal("缺少本局坍缩状态")?;
    let before = chaos["value"].i64_or_zero().max(0);
    let value = before.saturating_add(delta).max(0);
    let previous_level = chaos["level"].i64_or_zero()
        .clamp(0, ranges.len() as i64 - 1);
    let (level, _, end) = ranges
        .iter()
        .rev()
        .find(|row| value >= row.1)
        .copied()
        .or_internal("坍缩区间缺失")?;
    let mut list: Vec<_> = chaos["chaosList"].array_items()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let mut predict = chaos["predict"].str_or_empty().to_owned();
    let mut changed = Vec::new();
    for step in previous_level..level {
        let mut rng = SeededRng::new(random::draw(state, current, "sami-chaos", &format!("gain|{step}"))?);
        let (index, id) = some_or!(next_paradigm(&data, &list, slots, &predict, &mut rng), break);
        match index {
            Some(index) => list[index] = id.to_owned(),
            None => list.push(id.to_owned()),
        }
        if predict == id {
            predict.clear();
        }
        changed.push(id.to_owned());
    }
    for remaining_level in (level..previous_level).rev() {
        let choices: Vec<_> = list
            .iter()
            .enumerate()
            .filter_map(|(index, id)| {
                let entry = data.iter().find(|entry| entry.id == id)?;
                // 深化也占一个坍缩等级；回落时先保证四个槽位能容纳剩余等级。
                (entry.previous.is_some()
                    || list.len().saturating_sub(1) * 2 >= remaining_level as usize)
                    .then_some((index, entry))
            })
            .collect();
        let mut rng = SeededRng::new(random::draw(state, current, "sami-chaos", &format!("lose|{remaining_level}"))?);
        let Some(&(index, entry)) = pick(&choices, &mut rng) else {
            break;
        };
        if let Some(old) = entry.previous {
            list[index] = old.to_owned();
            changed.push(old.to_owned());
        } else {
            let id = list.remove(index);
            if let Some(predicted) = data.iter().find(|entry| entry.id == predict) {
                if predicted.previous == Some(id.as_str()) {
                    predict = id.clone();
                }
            }
            changed.push(id);
        }
    }
    let chaos = &mut current["module"]["chaos"];
    if update_delta && delta != 0 {
        chaos["deltaChaos"] = json!({"dValue":value-before,"preLevel":previous_level,"afterLevel":level,"dChaos":changed});
    }
    chaos["value"] = json!(value);
    chaos["level"] = json!(level);
    chaos["curMaxValue"] = json!(end);
    chaos["chaosList"] = json!(list);
    chaos["predict"] = json!(predict);
    Ok(changed)
}

pub(crate) fn growth_reward(
    state: &mut PlayerState, pkg: &Package, current: &Value, player: &mut Value, before: i64,
) {
    if current["module"]["chaos"]["value"].i64_or_zero() <= before {
        return;
    }
    let gain: i64 = content::inventory_buffs(pkg, current, THEME, false)
        .filter(|buff| buff.key == "extra_gain_on_cost"
            && buff.text("id1").as_deref() == Some("rogue_3_chaos_purify")
            && buff.text("id2").as_deref() == Some("rogue_3_gold"))
        .filter_map(|buff| buff.num("gain").map(|value| value as i64))
        .sum();
    if gain > 0 {
        rogue_3_modes::grant_gold(state, player, gain);
    }
}

pub(crate) fn change_level(state: &mut PlayerState, current: &mut Value, pkg: &Package, delta: i64) -> RuleResult {
    let chaos = chaos_data(pkg).or_internal("缺少坍缩模块配置")?;
    let mode = current["game"]["mode"].str_or_empty();
    let ranges = chaos_ranges(pkg, &chaos, mode, grade(current), current["game"]["predefined"].as_str())
        .or_internal("坍缩等级配置无效")?;
    let chaos = &current["module"]["chaos"];
    let level = chaos["level"].i64_or_zero();
    let value = chaos["value"].i64_or_zero();
    let target = level
        .saturating_add(delta)
        .clamp(0, ranges.len() as i64 - 1);
    if target != level {
        let (_, start, end) = ranges[target as usize];
        let new_value = if delta > 0 { start } else { end - 1 };
        change(state, current, pkg, new_value.saturating_sub(value))?;
    }
    Ok(())
}
