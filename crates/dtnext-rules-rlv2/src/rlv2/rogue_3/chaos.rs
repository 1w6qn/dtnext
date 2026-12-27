use dtnext_rules_core::prelude::*;
use crate::rlv2::runes::Runes;
use crate::rlv2::buffs::{EffectQuery, Phase, Stack, View};
use super::super::*;

const THEME: &str = "rogue_3";
const PURIFY: &str = "rogue_3_chaos_purify";

fn chaos_data(pkg: &Package) -> Option<Record<'_>> {
    pkg.rogue_module(THEME)?.table("Chaos")
}

fn grade(current: &Value) -> i64 {
    current["game"]["modeGrade"].i64_or_zero()
}

fn chaos_ranges(pkg:&Package, chaos:&Record<'_>, mode:&str, grade:i64, predefined:Option<&str>) -> Option<Vec<(i64,i64,i64)>> {
    let unusual = (mode == "CHALLENGE").then(||pkg.rogue_detail(THEME)?.dict_record("Challenges",predefined?)).flatten()
        .is_some_and(|r| dtnext_data::record::strings(r.list("ChallengeConditionDes"))
            .any(|line|line.contains("坍缩范式初始较难获得，但后续非常容易加深")));
    let threshold = difficulty_effects::at(pkg,THEME,mode,grade).count("chaos.deepen");
    let choices: Vec<Vec<_>> = chaos.records("LevelInfoDict").map(|entry| {
        let mut rows = entry.list("Value")?.records().map(|row| {
            let bounds = row.table("Value")?;
            Some((row.i64("Key")?, bounds.i64("ChaosLevelBeginNum")?, bounds.i64("ChaosLevelEndNum")?))
        }).collect::<Option<Vec<_>>>()?;
        rows.sort_unstable_by_key(|row|row.0);
        (rows.first().is_some_and(|r|r.0==0 && r.1==0) && rows.iter().all(|r|r.2>r.1)
            && rows.windows(2).all(|r|r[1].0==r[0].0+1 && r[1].1==r[0].2)).then_some(rows)
    }).collect::<Option<Vec<_>>>()?;
    let baseline = choices.iter().filter(|x|choices.iter().all(|y|x[0].2<=y[0].2))
        .filter(|x|choices.iter().filter(|y|x[0].2==y[0].2).all(|y|
            x.len()==y.len() && x.iter().zip(y).all(|(a,b)|a.2>=b.2)));
    let unique = |mut list: Vec<Vec<(i64, i64, i64)>>| if list.len() == 1 { list.pop() } else { None };
    let base = unique(baseline.cloned().collect())?;
    if unusual {
        return unique(choices.into_iter().filter(|y|y.len()==base.len() && y[0].2>base[0].2
            && y.iter().zip(&base).any(|(a,b)|a.2<b.2)).collect());
    }
    if threshold==0 {return Some(base);}
    unique(choices.into_iter().filter(|y| y.len()==base.len() && y.iter().zip(&base).all(|(m,n)|
        if n.1<threshold {m==n} else {m.2<=n.2}) && y.iter().zip(&base).any(|(m,n)|m.2<n.2)).collect())
}

pub(in crate::rlv2) fn initial_threshold(pkg: &Package, mode: &str, grade: i64, predefined: Option<&str>) -> Option<i64> {
    chaos_data(pkg)
        .and_then(|chaos| chaos_ranges(pkg,&chaos, mode, grade, predefined))
        .and_then(|rows| rows.first().map(|row| row.2))
}

struct Paradigm<'a> {
    id: &'a str,
    next: Option<&'a str>,
    previous: Option<&'a str>,
}

fn max_chaos_slots(chaos: &Record<'_>) -> RuleResult<usize> {
    let slots = chaos.table("ModuleConsts").or_internal("缺少坍缩模块常量")?.require_i64("MaxChaosSlot")?;
    usize::try_from(slots).map_err(|_| RuleError::internal("坍缩槽位上限无效"))
}

fn paradigms<'a>(chaos: &Record<'a>) -> RuleResult<Vec<Paradigm<'a>>> {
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

fn rng_for(state: &mut PlayerState, current: &Value, salt: &str) -> SeededRng {
    let zone = &current["player"]["cursor"]["zone"];
    let position = &current["player"]["cursor"]["position"];
    SeededRng::new(random::keyed(state, current, THEME, &format!("{zone}|{position}|{salt}")))
}

/// Captured once from the active paradigm at the start of the selected option.
pub(in crate::rlv2) struct ChoiceDequantization {
    chance: f64,
    extra: i64,
    before_value: i64,
    before_level: i64,
    key: String,
}

pub(in crate::rlv2) fn prepare_choice_dequantization(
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
    pub(in crate::rlv2) fn finish(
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

fn pick<'a, T>(candidates: &'a [T], rng: &mut SeededRng) -> Option<&'a T> {
    candidates.get((rng.next_f64() * candidates.len() as f64) as usize)
}

fn next_paradigm<'a>(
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

pub(in crate::rlv2) fn change(state: &mut PlayerState, current: &mut Value, pkg: &Package, delta: i64) -> RuleResult {
    apply_change(state, current, pkg, delta, true).map(drop)
}

// 宣告通过 rlv2ChaosChange 单独通知范式消退，保留此前的 deltaChaos（抓包 1815、2011）。
pub(super) fn declare_totem(state: &mut PlayerState, current: &mut Value, pkg: &Package, reduction: i64) -> RuleResult<Vec<String>> {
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

pub(in crate::rlv2) fn growth_reward(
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

pub(in crate::rlv2) fn change_level(state: &mut PlayerState, current: &mut Value, pkg: &Package, delta: i64) -> RuleResult {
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

pub(in crate::rlv2) fn record_changes(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    now: i64,
) -> RuleResult {
    super::super::monthly::record_chaos_change(state, pkg, current, now)?;
    for id in current["module"]["chaos"]["chaosList"].array_items()
        .filter_map(Value::as_str)
    {
        super::super::rogue_3_progress::mark_collected(state, pkg, "chaos", id, now)?;
    }
    Ok(())
}

pub(in crate::rlv2) fn effective_vision_max(pkg: &Package, inventory: &Value) -> i64 {
    let base = exploration::vision_max(pkg, THEME).unwrap_or(6).max(0);
    inventory["relic"].object_values()
        .filter_map(|relic| relic["id"].as_str())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .filter_map(|id| {
            let buffs = relic_buffs(pkg, THEME, id)?;
            if !buffs.iter().any(|buff| buff.key == "vision_limitation_up") {
                return None;
            }
            buffs.iter().filter(|buff| buff.key == "layer_vision")
                .filter_map(|buff| buff.num("max"))
                .filter(|&max| max.is_finite() && max.fract() == 0.0 && max <= f64::from(i32::MAX))
                .map(|max| max as i64)
                .max()
        })
        .fold(base, i64::max)
}

pub(in crate::rlv2) fn sync_vision_cap(current: &mut Value, pkg: &Package) {
    let max = effective_vision_max(pkg, &current["inventory"]);
    let value = exploration::vision_value(&current["module"]);
    exploration::set_vision_value(&mut current["module"], value, Some(max));
}

pub(in crate::rlv2) fn change_vision(current: &mut Value, pkg: &Package, delta: i64) {
    let max = effective_vision_max(pkg, &current["inventory"]);
    let before = exploration::vision_value(&current["module"]);
    let value = before.saturating_add(delta).clamp(0, max);
    exploration::set_vision_value(&mut current["module"], value, Some(max));
    if value >= before {
        return;
    }
    let recovery = if delta < 0 {
        content::inventory_buffs(pkg, current, THEME, false)
            .filter(|buff| buff.key == "extra_gain_on_cost"
                && buff.label_value("id1") == Some("rogue_3_vision")
                && buff.label_value("id2") == Some("rogue_3_hp"))
            .filter_map(|buff| buff.num("gain"))
            .filter(|gain| gain.is_finite() && *gain > 0.0 && gain.fract() == 0.0)
            .map(|gain| gain as i64)
            .max().unwrap_or(0)
    } else { 0 };
    let damage = if has_paradigm(current, "rogue_3_chaos_8_a") {
        2
    } else {
        i64::from(has_paradigm(current, "rogue_3_chaos_8"))
    };
    if damage > 0 {
        let hp = &mut current["player"]["property"]["hp"];
        for key in ["current", "max"] {
            hp[key] = json!(hp[key].as_i64().unwrap_or(1).saturating_sub(damage).max(1));
        }
    }
    if recovery > 0 {
        let hp = &mut current["player"]["property"]["hp"];
        let before = hp["current"].i64_or_zero();
        let max = hp["max"].i64_or_zero();
        if before < max {
            hp["current"] = json!(before.saturating_add(recovery).min(max));
        }
    }
}

fn has_paradigm(current: &Value, id: &str) -> bool {
    current["module"]["chaos"]["chaosList"]
        .as_array()
        .is_some_and(|list| list.iter().any(|entry| entry.as_str() == Some(id)))
}

fn totem_options(pkg: &Package) -> Option<Vec<&str>> {
    let data = pkg.rogue_module(THEME)?.table("TotemBuff")?.list("TotemBuffDatas")?;
    let mut options = Vec::new();
    for i in 0..data.len() {
        let entry = data.table(i)?;
        let id = entry.nonempty_str("Key")?;
        let row = entry.table("Value")?;
        if row.enum_value("Color")? > 0 && !id.contains("_boss") {
            options.push(id);
        }
    }
    Some(options)
}

pub(in crate::rlv2) fn random_totem(state: &mut PlayerState, current: &Value, pkg: &Package, salt: &str) -> Option<String> {
    pick_totem(pkg, &mut rng_for(state, current, salt))
}

pub(in crate::rlv2) fn pick_totem(pkg: &Package, rng: &mut SeededRng) -> Option<String> {
    pick(&totem_options(pkg)?, rng).map(|id| (*id).to_owned())
}

pub(in crate::rlv2) fn totem_affix(
    state: &mut PlayerState, current: &Value, pkg: &Package, piece: &str, index: &str,
) -> Option<String> {
    let chance = difficulty_effects::current(pkg, current).totem_chance();
    if chance <= 0.0 { return None; }
    let mut rng = rng_for(state, current, &format!("totem-affix|{index}"));
    if rng.next_f64() >= chance {
        return None;
    }
    let module = pkg.rogue_module(THEME)?.table("TotemBuff")?;
    let board = module.dict_record("TotemBuffDatas", piece)?;
    if board.str("CombineGroupName") != Some("normal") {
        return None;
    }
    let allowed = match board.enum_name("Pos", "enum__Torappu_RoguelikeTotemPosType")? {
        "LOCATION" => ["rogue_3_totem_enchant_1", "rogue_3_totem_enchant_4"],
        "EFFECT" => ["rogue_3_totem_enchant_2", "rogue_3_totem_enchant_3"],
        _ => return None,
    };
    let ids = module.records("SubBuffs").filter_map(|entry| entry.str("Key"))
        .filter(|id| allowed.contains(id)).collect::<Vec<_>>();
    pick(&ids, &mut rng).map(|id| (*id).to_owned())
}

pub(in crate::rlv2) fn take_prediction(current: &mut Value) -> Option<String> {
    if current["module"]["chaos"]["predict"]
        .as_str()
        .is_some_and(|id| !id.is_empty())
    {
        return None;
    }
    current
        .pointer_mut("/module/totem/predictTotemId")?
        .take()
        .as_str()
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
}

pub(in crate::rlv2) fn enter_zone(state: &mut PlayerState, current: &mut Value, pkg: &Package, zone: i64) -> RuleResult {
    if current["game"]["theme"].as_str() != Some(THEME) || !(1..=7).contains(&zone) {
        return Ok(());
    }
    let buffs = difficulty_effects::current(pkg, current);
    let destination = format!("zone_{zone}");
    // Difficulty and owned sources run now. Frozen growth runs after the chaos
    // transition, at the pre-existing post-entry hook; never consume it twice.
    let active = View::new(THEME).with_package(pkg).with_current(current).active(Phase::EnterFloor);
    let vision: i64 = active.numbers(EffectQuery::new("zone_into_reward", "count", Stack::Sum)
        .with_label("id", "rogue_3_vision").with_label("zone", &destination))
        .map(|n| n as i64).sum();
    if vision != 0 { change_vision(current, pkg, vision); }
    let added = if (2..=6).contains(&zone) {
        3 + (zone - 2) * buffs.count("chaos.increment")
    } else {
        0
    };
    change(state, current, pkg, added)?;
    match rogue_3_modes::investigation(current) {
        Some(11) => change_vision(current, pkg, -2),
        Some(13) if zone == 1 => change(state, current, pkg, 12)?,
        _ => {}
    }
    let view = View::new(THEME).with_package(pkg).with_current(current);
    let band = view.bands(Phase::EnterFloor, false);
    let predictor = view.definition(Phase::EnterFloor, "rogue_3_feature_predict_1");
    let division = band.numbers(EffectQuery::new("predict_totem_or_chaos", "division", Stack::Max))
        .chain(predictor.numbers(EffectQuery::new("predict_totem_or_chaos", "division", Stack::Max)))
        .map(|n| n as i64).max();
    if division.is_some_and(|threshold| current["module"]["chaos"]["level"].i64_or_zero() < threshold) {
        current["module"]["chaos"]["predict"] = json!("");
        current["module"]["totem"]["predictTotemId"] =
            json!(random_totem(state, current, pkg, &format!("predict|{zone}")).unwrap_or_default());
    } else {
        let data = chaos_data(pkg).or_internal("缺少坍缩模块配置")?;
        let slots = max_chaos_slots(&data)?;
        let list: Vec<_> = current["module"]["chaos"]["chaosList"].array_items()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        let old = current["module"]["chaos"]["predict"].str_or_empty();
        let next = next_paradigm(
            &paradigms(&data)?,
            &list,
            slots,
            old,
            &mut rng_for(state, current, &format!("predict|{zone}")),
        )
        .map(|(_, id)| id)
        .unwrap_or_default();
        current["module"]["chaos"]["predict"] = json!(next);
        current["module"]["totem"]["predictTotemId"] = Value::Null;
    }
    Ok(())
}

fn count_buff(pkg: &Package, current: &Value, key: &str) -> i64 {
    content::inventory_buffs(pkg, current, THEME, true)
        .filter(|buff| buff.key == key && buff.text("id").as_deref() == Some(PURIFY))
        .filter_map(|buff| buff.num("count").map(|count| count as i64))
        .sum()
}

pub(in crate::rlv2) fn battle_result(state: &mut PlayerState, current: &mut Value, pkg: &Package, perfect: bool) -> RuleResult {
    let extra = difficulty_effects::current(pkg, current).count("chaos.imperfect");
    let delta = if perfect {
        -count_buff(pkg, current, "gain_on_perfect")
    } else {
        1 + extra + count_buff(pkg, current, "cost_on_imperfect")
    };
    change(state, current, pkg, delta)?;
    current["module"]["chaos"]["lastBattleGain"] = json!(delta.max(0));
    Ok(())
}

pub(in crate::rlv2) fn battle_node(
    state: &mut PlayerState,
    map: &Value,
    zone: &str,
    index: &str,
) -> Option<Value> {
    crate::ext::ext_get(state, &["rlv2", "truth", zone, "nodes", index]).or_else(|| {
        map.pointer(&format!("/zones/{zone}/nodes/{index}"))
            .cloned()
    })
}

fn portal_ranged_damage_distance(pkg: &Package, current: &Value, zone: i64) -> Option<f32> {
    let region = current["map"]["zones"][zone.to_string()]["id"].as_str()?;
    let detail = pkg.rogue_detail(THEME)?;
    let text = detail.dict_record("Zones", region)?.nonempty_str("BuffDescription")?;
    let tail = text.split_once("对距离")?.1;
    let distance = if let Some(color) = tail.strip_prefix("<color=") {
        let (amount, rest) = color.split_once('>')?.1.split_once("</color>")?;
        rest.starts_with("或以上的敌人").then_some(amount.strip_suffix('格')?)?
    } else {
        tail.split_once("格或以上的敌人")?.0
    };
    distance.parse::<f32>().ok().filter(|n| n.is_finite() && *n > 0.0)
}

pub(in crate::rlv2) fn battle_runes(pkg: &Package, current: &Value, zone: i64) -> Vec<Value> {
    let difficulty = difficulty_effects::current(pkg, current);
    let normal = current["game"]["mode"].as_str() == Some("NORMAL");
    let mut runes = Runes::new(THEME);
    if normal {
        let zone_level = if (1..=7).contains(&zone) {
            zone
        } else {
            current
                .pointer(&format!("/map/zones/{zone}/id"))
                .and_then(Value::as_str)
                .and_then(|id| {
                    id.strip_prefix("zone_s_")?
                        .split('_')
                        .next()?
                        .parse::<i64>()
                        .ok()
                })
                .unwrap_or(1)
        };
        if difficulty.enabled("floor.atk") || difficulty.enabled("floor.hp") {
            for _ in 0..zone_level {
                for (source,prefab,attr) in [
                    ("floor.atk","enemy_atk_down","atk"),("floor.hp","enemy_max_hp_down","max_hp")
                ] {
                    if difficulty.enabled(source) {
                        runes.global(prefab,&[(attr,1.0+difficulty.fraction(source))]);
                    }
                }
            }
        }
        let atk = 1.0 + difficulty.fraction("enemy.atk");
        let hp = 1.0 + difficulty.fraction("enemy.hp");
        let def = 1.0 + difficulty.fraction("enemy.def");
        for kind in ["NORMAL", "ELITE", "BOSS"] {
            let atk = atk + if kind == "ELITE" { difficulty.fraction("elite.atk") } else { 0.0 };
            let resistance = -difficulty.fraction("enemy.resist")
                - if kind == "BOSS" { difficulty.fraction("boss.resist") } else { 0.0 }
                - if kind != "NORMAL" { difficulty.fraction("elite.resist") } else { 0.0 };
            for (attr, prefab, v, base) in [
                ("atk", "enemy_atk_down", atk, 1.0),
                ("max_hp", "enemy_max_hp_down", hp, 1.0),
                ("def", "enemy_def_down", def, 1.0),
                (
                    "damage_resistance",
                    "enemy_damage_resistance[inf]",
                    resistance,
                    0.0,
                ),
            ] {
                if v > base {
                    let mut rune = runes::encode(THEME, "global_buff_normal", &[("key", prefab)], &[(attr, v)]);
                    rune["blackboard"]
                        .as_array_mut()
                        .expect("战斗黑板")
                        .push(json!({"key":"selector.enemy_level_type","valueStr":kind}));
                    runes.entries.push(rune);
                }
            }
        }
        if difficulty.enabled("deploy") {
            runes.attr("level_char_limit_add", &[("value", difficulty.count("deploy") as f64)]);
        }
    }
    if zone != 6 {
        let groups = super::story::active_road_buffs(pkg, current).into_iter().flatten()
            .filter(|buff| buff.key == "level_hidden_group_enable")
            .filter_map(|buff| buff.text("key").filter(|group| !group.is_empty()))
            .collect::<std::collections::BTreeSet<_>>();
        for group in groups {
            runes.prefab("level_hidden_group_enable", &group, &[]);
        }
    }
    if has_paradigm(current, "rogue_3_chaos_2_a") || has_paradigm(current, "rogue_3_chaos_2") {
        let deeper = has_paradigm(current, "rogue_3_chaos_2_a");
        runes.global(
            "rogue_3_blackfog[random_tile]",
            &[
                ("cnt", if deeper { 8.0 } else { 4.0 }),
                ("attack_speed", if deeper { -75.0 } else { -50.0 }),
                ("rogue_3_blackfog[enemy].attack_speed", 0.0),
            ],
        );
    }
    if has_paradigm(current, "rogue_3_chaos_3") || has_paradigm(current, "rogue_3_chaos_3_a") {
        let deeper = has_paradigm(current, "rogue_3_chaos_3_a");
        let factor = if deeper { 1.2 } else { 1.15 };
        runes.global(
            "enemy_attr_final[tag]",
            &[
                ("max_hp", factor),
                ("move_speed", factor),
                ("attack_speed", if deeper { 20.0 } else { 0.0 }),
            ],
        );
    }
    if has_paradigm(current, "rogue_3_chaos_7") || has_paradigm(current, "rogue_3_chaos_7_a") {
        let ratio = if has_paradigm(current, "rogue_3_chaos_7_a") {
            0.6
        } else {
            0.3
        };
        runes.global("deploy_damage", &[("hp_ratio", ratio)]);
    }
    if has_paradigm(current, "rogue_3_chaos_9_a") {
        runes.global("enemy_max_hp_down", &[("max_hp", 1.10)]);
    }
    if has_paradigm(current, "rogue_3_chaos_6_a") {
        runes.attr("level_cost_increase_time_mul", &[("scale", 1.0 / 0.6)]);
    } else if has_paradigm(current, "rogue_3_chaos_6") {
        runes.attr("level_cost_increase_time_mul", &[("scale", 1.0 / 0.8)]);
    }
    if has_paradigm(current, "rogue_3_chaos_10") || has_paradigm(current, "rogue_3_chaos_10_a") {
        runes.prefab("char_ability_new", "rogue_3_SetSpineColorBalck", &[]);
        if has_paradigm(current, "rogue_3_chaos_10_a") {
            runes.attr("char_cost_add", &[("value", 1.0)]);
        }
    }
    let band = View::new(THEME).with_package(pkg).with_current(current).bands(Phase::Battle, false);
    for buff in band.into_buffs().filter(|b| matches!(b.key.as_str(), "level_char_limit_add" | "char_attribute_mul")) {
        let params: Vec<_> = buff.entries.iter().filter_map(|(key, value, _)| Some((key.as_str(), (*value)?))).collect();
        runes.attr(&buff.key, &params);
    }
    match super::super::rogue_3_story::portal_variation(current, &zone.to_string()) {
        Some("variation_1") => {
            runes.attr("char_attribute_mul", &[("atk", 0.3), ("max_hp", 0.3)]);
            runes.global(
                "rogue_3_blackfog[random_tile]",
                &[
                    ("cnt", 12.0),
                    ("attack_speed", -50.0),
                    ("rogue_3_blackfog[enemy].attack_speed", 0.0),
                ],
            );
        }
        Some("variation_2") => {
            runes.attr("char_attribute_mul", &[("atk", -0.4)]);
            // CheckDistance 的半径包含边界。取相邻的较小 f32，使恰好两格走增伤分支。
            if let Some(distance) = portal_ranged_damage_distance(pkg, current, zone) {
                let mut rune = runes::encode(
                    THEME, "global_buff_normal", &[("key", "damage_scale[type]")],
                    &[
                        ("range_radius", f64::from(distance.next_down())),
                        ("damage_resistance", -1.0),
                        ("physical", 1.0),
                        ("magical", 1.0),
                        ("pure", 1.0),
                        ("element", 1.0),
                    ],
                );
                rune["blackboard"]
                    .as_array_mut()
                    .expect("战斗符文黑板应为数组")
                    .push(json!({"key":"selector.side","value":0,"valueStr":"enemy"}));
                runes.entries.push(rune);
            }
        }
        Some("variation_3") => {
            runes.attr("level_char_limit_add", &[("value", -4.0)]);
            runes.attr("char_attribute_mul", &[("respawn_time", -0.8)]);
        }
        Some("variation_4") => {
            runes.attr("char_skill_cost_mul", &[("scale", 0.7)]);
            runes.prefab("char_ability_new", "AutoSkillTrigger", &[]);
        }
        Some("variation_5") => {
            runes.attr("enemy_attribute_mul", &[("move_speed", -0.5)]);
            runes.attr(
                "enemy_attribute_add",
                &[
                    ("def", 800.0),
                    ("magic_resistance", 30.0),
                    ("mass_level", 1.0),
                ],
            );
        }
        _ => {}
    }
    runes.entries
}

fn effects(pkg: &Package, current: &Value, keys: &[&str]) -> Vec<(String, RelicBuff)> {
    content::slot_effects(pkg, current, THEME, keys)
}

fn move_reward(
    state: &mut PlayerState, pkg: &Package, current: &Value, buff: &RelicBuff, salt: &str,
) -> Option<(String, i64)> {
    let weights = buff.text("weights")?.split(',')
        .map(|text| text.parse::<usize>().ok()).collect::<Option<Vec<_>>>()?;
    let total = weights.iter().sum::<usize>();
    if total == 0 { return None; }
    let mut roll = rng_below(&mut rng_for(state, current, salt), total);
    let index = weights.iter().position(|weight| {
        if roll < *weight { return true; }
        roll -= *weight;
        false
    })?;
    let count = buff.text("counts")?.split(',').nth(index)?.parse().ok()?;
    let id = match buff.text("rewards")?.split(',').nth(index)? {
        "EMPTY" => return None,
        "pool_all_totem" => random_totem(state, current, pkg, &format!("totem|{salt}"))?,
        id => id.to_owned(),
    };
    Some((id, count))
}

pub(in crate::rlv2) fn node_rewards(
    state: &mut PlayerState, pkg: &crate::Context<'_>, detail: &Record<'_>, current: &mut Value,
    node_type: i64, x: i64, now: i64, event: i64,
) -> RuleResult {
    let vision = exploration::vision_value(&current["module"]);
    let direction = current["player"]["cursor"]["position"]["x"].as_i64()
        .map(|old| if old == x { "VERTICAL" } else { "HORIZONTAL" });
    let node = pkg.enum_name("enum__Torappu_RoguelikeEventType", node_type);
    let mut grants = Vec::new();
    if node_type == EV_PORTAL && rogue_3_modes::investigation(current) == Some(4) {
        grants.push(("rogue_3_vision".to_owned(), 1));
    }
    for (slot, buff) in effects(pkg, current, &["move_reward", "condition_node_into_reward", "node_into_reward"]) {
        if let Some(id) = buff.text("condition_id") {
            let threshold = buff.num("condition_count").unwrap_or(0.0) as i64;
            if id != "rogue_3_vision" || !match buff.text("condition").as_deref() {
                Some("UPPER") => vision <= threshold,
                Some("LOWER") => vision >= threshold,
                _ => false,
            } {
                continue;
            }
        }
        if buff.key == "move_reward" {
            if direction.is_some() && buff.text("move_type").as_deref() == direction {
                let salt = format!("move|{event}|{slot}");
                grants.extend(move_reward(state, pkg, current, &buff, &salt));
            }
        } else if buff.text("node").is_some_and(|types| types.split(',').any(|ty| {
            Some(ty) == node || (ty == "NOBAT" && node_type != 0 && node_type & (7 | EV_BATTLE_SHOP | 134_217_728) == 0)
        })) {
            if let (Some(id), Some(count)) = (buff.text("id"), buff.num("count")) {
                grants.push((id, count as i64));
            }
        }
    }
    if !grants.is_empty() {
        let mut player = current["player"].take();
        for (id, count) in grants {
            RunRewards::new(pkg, THEME, detail, now).give(state, &mut player, current, &id, count)?;
        }
        current["player"] = player;
    }
    Ok(())
}

pub(in crate::rlv2) fn chaos_exp_bonus(pkg: &Package, current: &Value) -> i64 {
    let level = current["module"]["chaos"]["level"].i64_or_zero();
    effects(pkg, current, &["chaos_player_exp_up"]).into_iter().map(|(_, buff)| {
        let step = (buff.num("count").unwrap_or(1.0) as i64).max(1);
        (level / step) * (100.0 * buff.num("up").unwrap_or(0.0)).round() as i64
    }).sum()
}

/// A completed defeat can stack resources explicitly awarded after a battle,
/// but it does not roll victory rewards or increment elite-victory counters.
pub(in crate::rlv2) fn defeat_layers(
    state: &mut PlayerState, pkg: &Package, current: &mut Value, battle_id: &str,
) -> RuleResult {
    let mut rng = SeededRng::new(random::keyed(state, current, "battle", &format!("battle-defeat-layer|{battle_id}")));
    if crate::rlv2::battle::layers::advance(pkg, current, THEME, "layer_after_battle_data", |_, buff| {
        if buff.text("suffix").is_some()
            || buff.num("is_success").is_some_and(|value| value != 0.0)
            || !rng_chance(&mut rng, buff.num("prob").unwrap_or(1.0))
        {
            return None;
        }
        Some(buff.num("scale").unwrap_or(1.0) as i64)
    }) {
        state.save_part("inventory", &current["inventory"])?;
    }
    Ok(())
}

pub(in crate::rlv2) fn victory_effects(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    player: &mut Value,
    battle_id: &str,
    node_type: i64,
) -> RuleResult<i64> {
    let mut rng = SeededRng::new(random::keyed(state, current, "battle", &format!("victory|{battle_id}")));
    let before = player["property"]["hp"]["current"].i64_or_zero();
    for (slot, buff) in effects(pkg, current, &["layer_after_battle_data", "battle_extra_reward"]) {
        if !rng_chance(&mut rng, buff.num("prob").unwrap_or(1.0)) {
            continue;
        }
        if buff.key == "layer_after_battle_data" {
            let layer = &mut current["inventory"]["relic"][&slot]["layer"];
            let old = layer.i64_or_zero();
            let max = buff.num("max").unwrap_or(i64::MAX as f64) as i64;
            let new = old.saturating_add(buff.num("scale").unwrap_or(1.0) as i64).min(max);
            if new != old {
                *layer = json!(new);
                state.set_value(&["rlv2", "current", "inventory", "relic", &slot, "layer"], json!(new))?;
            }
        } else {
            let count = buff.num("count").unwrap_or(0.0) as i64;
            match buff.text("id").as_deref() {
                Some("rogue_3_hp") => {
                    let hp = player["property"]["hp"]["current"].as_i64().unwrap_or(1);
                    add_hp(player, "current", count.max(1 - hp.max(1)));
                    clamp_hp_current(player);
                }
                Some("rogue_3_gold") => {
                    rogue_3_modes::grant_gold(state, player, count);
                }
                Some("rogue_3_population") => {
                    let max = &mut player["property"]["population"]["max"];
                    *max = json!(max.as_i64().unwrap_or(0).saturating_add(count));
                }
                _ => {}
            }
        }
    }
    if let Some(node) = pkg.enum_name("enum__Torappu_RoguelikeEventType", node_type) {
        if super::super::battle::layers::advance(pkg, current, THEME, "layer_after_battle_node", |_, buff| {
            (buff.label_value("node") == Some(node)).then_some(1)
        }) {
            state.save_part("inventory", &current["inventory"])?;
        }
    }
    Ok(player["property"]["hp"]["current"].as_i64().unwrap_or(before) - before)
}

pub(in crate::rlv2) fn battle_boxes(
    state: &mut PlayerState,
    rules: &crate::rlv2::battle::ChestRules,
    detail: &Record<'_>, current: &Value, stage: &str, battle_id: &str,
) -> RuleResult<Value> {
    let mut rng = SeededRng::new(random::keyed(state, current, "battle", &format!("boxes|{battle_id}")));
    let guaranteed = rogue_3_modes::investigation(current) == Some(3);
    super::super::battle::roll_chests(rules, detail, stage, &mut rng, 1.0, guaranteed)
}

pub(in crate::rlv2) fn box_gold(pkg: &Package, current: &Value, report: &Value) -> i64 {
    let consts = some_or!(pkg.rogue_detail(THEME).and_then(|detail| detail.table("GameConst")), return 0);
    let bonuses = effects(pkg, current, &["extra_gold_from_chest"]);
    let events = &report["battleData"]["stats"]["extraBattleInfo"];
    [
        ("NormBoxTrapId", 2),
        ("RareBoxTrapId", 4),
        ("BadBoxTrapId", 10),
    ]
    .into_iter()
    .filter_map(|(field, gold)| {
        let id = consts.str(field)?;
        let key = format!("SIMPLE,{id},{id}");
        let count = events[&key]
            .as_i64()
            .or_else(|| {
                events
                    .as_array()?
                    .iter()
                    .find(|entry| entry["Key"].as_str() == Some(key.as_str()))?["Value"]
                    .as_i64()
            })
            .unwrap_or(0)
            .clamp(0, 99);
        let extra: i64 = bonuses.iter()
            .filter(|(_, buff)| buff.text("id").as_deref() == Some(id))
            .filter_map(|(_, buff)| buff.num("count").map(|count| count as i64))
            .sum();
        Some(count * (gold + extra))
    })
    .sum()
}

pub(in crate::rlv2) fn battle_rewards(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    node_type: i64,
    zone: i64,
    battle_id: &str,
    now: i64,
) -> RuleResult<Vec<Vec<Value>>> {
    let battle_rng = |state: &mut PlayerState, source: &str| {
        SeededRng::new(random::keyed(state, current, "battle", &format!("{source}|{battle_id}")))
    };
    let mut rng = battle_rng(state, "sami-reward");
    let boss = node_type & 4 != 0;
    let elite = node_type & 2 != 0;
    let gold = if boss {
        4
    } else if elite {
        4 + zone.min(6) / 2
    } else {
        2 + zone.min(6) / 2
    };
    let mut groups = Vec::new();
    for (slot, buff) in effects(pkg, current, &["add_totem_drop"]) {
        if rng_chance(&mut rng, buff.num("rate").unwrap_or(0.0)) {
            if let Some(id) = pick_totem(pkg, &mut battle_rng(state, &format!("extra-totem|{slot}"))) {
                groups.push(vec![json!({"id":id,"count":1,"sub":0})]);
            }
        }
    }
    if current["game"]["mode"].as_str() == Some("CHALLENGE") {
        return Ok(groups);
    }
    groups.insert(0, vec![json!({"id":"rogue_3_gold","count":gold,"sub":0})]);
    let source = View::new(THEME).with_package(pkg)
        .definition_if_present(Phase::BattleReward, "rogue_3_feature_totem_drop")
        .or_bad_request("当前内容包缺少萨米战斗密文板掉落规则")?;
    let totem_count = if boss {
        let config = source.rows("totem_drop_boss").next().or_bad_request("当前内容包缺少首领密文板掉落槽")?;
        config.entries.iter().filter(|(key,_,pool)| {
            key.strip_prefix("pool").and_then(|n|n.parse::<usize>().ok()).is_some_and(|n|n>0)
                && pool.as_deref().is_some_and(|p|!p.is_empty())
        }).count()
    } else {
        let kind = if elite {"BATTLE_ELITE"} else if node_type & 1 != 0 {"BATTLE_NORMAL"} else {"EVENTS"};
        let target = EffectQuery::new("totem_drop", "rate", Stack::First)
            .with_label("node_type", kind).with_label("pool", "pool_all_totem");
        let chance = source.rows("totem_drop").find(|buff| target.matches(buff))
            .and_then(|b| b.num("rate")).filter(|p|(0.0..=1.0).contains(p))
            .or_bad_request("当前内容包未给出该类战斗密文板掉率")?;
        if rng_chance(&mut rng,chance) {
            let choices = View::new(THEME).with_package(pkg).with_current(current)
                .profile_amount(Phase::BattleReward, "base_totem_choices").filter(|v|v.is_finite() && v.fract()==0.0 && *v>0.0 && *v<=u16::MAX as f64)
                .or_bad_request("缺少萨米普通战斗密文板基础选择数")?;
            choices as usize
        } else {0}
    };
    let mut totems = Vec::new();
    for n in 0..totem_count {
        if let Some(id) = pick_totem(pkg, &mut battle_rng(state, &format!("totem|{n}"))) {
            totems.push(json!({"id":id,"count":1,"sub":n}));
        }
    }
    if !totems.is_empty() {
        let extra = crate::rlv2::development::effects::run(
            state, pkg, THEME, crate::rlv2::development::effects::Effect::TotemOptions,
        );
        if extra > 0 {
            let mut remaining = totem_options(pkg).unwrap_or_default();
            remaining.retain(|id| !totems.iter().any(|item| item["id"].as_str() == Some(*id)));
            let mut rng = battle_rng(state, "growth-totem-choice");
            for _ in 0..extra {
                if remaining.is_empty() { break; }
                let Some(&id) = pick(&remaining, &mut rng) else { break; };
                remaining.retain(|candidate| *candidate != id);
                totems.push(json!({"id":id,"count":1,"sub":totems.len()}));
            }
        }
        groups.push(totems);
    }
    if rng.next_f64() < 0.25 {
        groups.push(vec![json!({"id":"rogue_3_vision","count":1,"sub":0})]);
    } else if rng.next_f64() < 0.2 {
        groups.push(vec![json!({"id":"rogue_3_hp","count":1,"sub":0})]);
    }
    if boss || elite || rng.next_f64() < 0.35 {
        let pool = relic_pool(state, detail, current, now);
        if let Some(id) = pick(&pool, &mut rng) {
            let mut items = vec![json!({"id":id,"count":1,"sub":0})];
            let mut extras = battle_rng(state, "clover");
            crate::rlv2::battle::extend_collectible_choices(
                pkg, current, &mut items, pool.iter().map(String::as_str), None, &mut extras,
            );
            groups.push(items);
        }
    }
    Ok(groups)
}

pub(in crate::rlv2) fn invite_available(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    now: i64,
) -> bool {
    rogue_3_modes::investigation(current).is_none()
        && super::super::rogue_3_story::expansion_open(detail, 2, now)
        && detail.dict_record("Enrolls", "rogue_3_enroll_2")
            .and_then(|row| row.i64("EnrollTime"))
            .is_some_and(|release| super::super::rogue_3_progress::has_clear_since(state, release))
        && !has_relic(current, "rogue_3_relic_boss_4a")
}

pub(in crate::rlv2) fn relic_pool(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    now: i64,
) -> Vec<String> {
    let mut eligible: Vec<_> = super::super::item_pool(detail, THEME, "relic")
        .into_iter()
        .filter(|id| !has_relic(current, id))
        .collect();
    if invite_available(state, detail, current, now) {
        eligible.push("rogue_3_relic_boss_4a".into());
    }
    eligible
}

pub(in crate::rlv2) fn shop_price(current: &Value, base: i64, discounted: i64) -> i64 {
    let percent = if has_paradigm(current, "rogue_3_chaos_5_a") {
        if base >= 16 {
            200
        } else {
            150
        }
    } else if has_paradigm(current, "rogue_3_chaos_5") {
        125
    } else {
        100
    };
    discounted.saturating_mul(percent).saturating_add(99) / 100
}

pub(in crate::rlv2) fn battle_exp(current: &Value, zone: i64, node_type: i64, stage: &str) -> i64 {
    let floor = if (1..=7).contains(&zone) {
        zone
    } else {
        current
            .pointer(&format!("/map/zones/{zone}/id"))
            .and_then(Value::as_str)
            .and_then(|id| id.strip_prefix("zone_s_")?.split('_').next()?.parse().ok())
            .unwrap_or(3)
    };
    if node_type & 4 != 0 {
        44 + (floor - 3).max(0) * 13
    } else if node_type & 2 != 0 {
        [16, 25, 33, 41, 50, 58, 66][floor.clamp(1, 7) as usize - 1]
    } else if stage.starts_with("ro3_ev_") {
        22
    } else {
        [13, 16, 19, 22, 27, 30, 33][floor.clamp(1, 7) as usize - 1]
    }
}
