mod modifiers;
mod paradigms;
mod rewards;
mod totems;
mod vision;

pub(crate) use modifiers::battle_runes;
pub(crate) use paradigms::{
    change, change_level, ChoiceDequantization, growth_reward, prepare_choice_dequantization,
};
pub(super) use paradigms::declare_totem;
pub(crate) use rewards::{
    battle_boxes, battle_rewards, box_gold, chaos_exp_bonus, defeat_layers, node_rewards,
    victory_effects,
};
pub(crate) use totems::{enter_zone, pick_totem, random_totem, take_prediction, totem_affix};
pub(crate) use vision::{change_vision, effective_vision_max, grant_vision, sync_vision_cap};

use dtnext_rules_core::prelude::*;
use crate::runes::Runes;
use crate::buffs::{EffectQuery, Phase, Stack, View};
use crate::*;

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

pub(crate) fn initial_threshold(pkg: &Package, mode: &str, grade: i64, predefined: Option<&str>) -> Option<i64> {
    chaos_data(pkg)
        .and_then(|chaos| chaos_ranges(pkg,&chaos, mode, grade, predefined))
        .and_then(|rows| rows.first().map(|row| row.2))
}

fn rng_for(state: &mut PlayerState, current: &Value, salt: &str) -> SeededRng {
    let zone = &current["player"]["cursor"]["zone"];
    let position = &current["player"]["cursor"]["position"];
    SeededRng::new(random::keyed(state, current, THEME, &format!("{zone}|{position}|{salt}")))
}

pub(crate) fn record_changes(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    now: i64,
) -> RuleResult {
    crate::monthly::record_chaos_change(state, pkg, current, now)?;
    for id in current["module"]["chaos"]["chaosList"].array_items()
        .filter_map(Value::as_str)
    {
        crate::settle::note_discovery(state, "chaos", id)?;
    }
    Ok(())
}

fn has_paradigm(current: &Value, id: &str) -> bool {
    current["module"]["chaos"]["chaosList"]
        .as_array()
        .is_some_and(|list| list.iter().any(|entry| entry.as_str() == Some(id)))
}

fn count_buff(pkg: &Package, current: &Value, key: &str) -> i64 {
    content::inventory_buffs(pkg, current, THEME, true)
        .filter(|buff| buff.key == key && buff.text("id").as_deref() == Some(PURIFY))
        .filter_map(|buff| buff.num("count").map(|count| count as i64))
        .sum()
}

pub(crate) fn battle_result(state: &mut PlayerState, current: &mut Value, pkg: &Package, perfect: bool) -> RuleResult {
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

pub(crate) fn battle_node(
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

pub(crate) fn invite_available(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    now: i64,
) -> bool {
    rogue_3_modes::investigation(current).is_none()
        && crate::rogue_3_story::expansion_open(detail, 2, now)
        && crate::archive::relics::unlocked(state, THEME, "rogue_3_relic_boss_4a")
        && !has_relic(current, "rogue_3_relic_boss_4a")
}

pub(crate) fn shop_price(current: &Value, base: i64, discounted: i64) -> i64 {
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

pub(crate) fn battle_exp(current: &Value, zone: i64, node_type: i64, stage: &str) -> i64 {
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
