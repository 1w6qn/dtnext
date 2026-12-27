use std::collections::BTreeSet;

use dtnext_rules_core::prelude::*;

use super::super::{document, drawable, records, THEME};
use super::{coin_counts, resolution::selector};
use crate::rlv2::economy::{ResourceQuote, SpendKind};
use crate::rlv2::{
    has_relic, pick_pool_n, random, recruit, rng_below, rng_chance, rogue_5_mechanics, PoolKind,
    RogueTables, RunPoolConfig, SeededRng,
};

pub(in crate::rlv2) fn choice_available(
    pkg: Option<&Package>,
    detail: &Record<'_>,
    current: &Value,
    player: &Value,
    choice: &str,
    description: &str,
) -> Option<bool> {
    if choice == "choice_ro5_lokk56_2" {
        return pkg.map(|pkg| qualifies_for_yan_gate(pkg, current));
    }
    if matches!(choice, "choice_ro5_heaven3_6" | "choice_ro5_heaven3_7") {
        return Some(true);
    }
    if trial_choice(choice, 8) {
        return Some(shield_trade(description).is_some_and(|(hp, _)| {
            ResourceQuote::single(SpendKind::HpMax { clamp: true }, hp)
                .is_ok_and(|quote| quote.can_pay_parts(player, current))
        }));
    }
    if choice == "choice_ro5_lokk56_10" {
        return Some(player["cursor"]["zone"].as_i64().is_some_and(|zone| {
            current["module"]["sky"]["zones"][zone.to_string()]["ap"].i64_or_zero() > 0
        }));
    }
    if matches!(choice, "choice_ro5_spband_35" | "choice_ro5_spband1_29") {
        return Some(player["property"]["hp"]["current"].i64_or_zero() > 5);
    }
    if trial_payment(choice) || trial_choice(choice, 10) {
        return Some(crate::rlv2::choice_costs_affordable(
            current,
            player,
            description,
        ));
    }
    let gold = player["property"]["gold"].i64_or_zero();
    match choice {
        "choice_ro5_ent3_1" => return Some((10..20).contains(&gold)),
        "choice_ro5_ent3_14" => return Some((20..50).contains(&gold)),
        "choice_ro5_ent3_26" => return Some(gold >= 50),
        "choice_ro5_ent3_8" => return Some(gold >= 10),
        "choice_ro5_ent3_20" => return Some(gold >= 20),
        "choice_ro5_ent3_32" => return Some(gold >= 50),
        _ => {}
    }
    if choice != "choice_ro5_bat7_2" {
        selector(choice)?;
    }
    if let Some((flower, minimum)) = held_suit_limit(detail, choice) {
        let allowed = pkg.map(|pkg| holds_suit(pkg, current, flower, minimum).unwrap_or(false));
        if allowed == Some(false) {
            return Some(false);
        }
    }
    let required = [
        ("亥食灶", "rogue_5_relic_explore_10"),
        ("寅诗壶", "rogue_5_relic_explore_11"),
        ("申铸轮", "rogue_5_relic_explore_9"),
    ]
    .into_iter()
    .find_map(|(name, id)| {
        (description.starts_with("持有") && description.contains(name)).then_some(id)
    });
    let has = required.is_none_or(|id| has_relic(current, id));
    Some(has && crate::rlv2::choice_costs_affordable(current, player, description))
}

pub(super) fn shield_trade(description: &str) -> Option<(i64, i64)> {
    let (life, shield) = description
        .strip_prefix("消耗<@ro5.lose>")?
        .split_once("</>目标生命值上限，获得<@ro5.get>")?;
    let life = life.parse().ok().filter(|&amount| amount > 0)?;
    let shield = shield
        .strip_suffix("</>护盾，通过本节点")?
        .parse()
        .ok()
        .filter(|&amount| amount > 0)?;
    Some((life, shield))
}

// 资格按钱盒持有量判断，结果仍以实际投出的通宝为准。
pub(super) fn held_suit_limit(detail: &Record<'_>, choice: &str) -> Option<(bool, usize)> {
    let row = detail.dict_record("Choices", choice)?;
    let locked = row
        .str("LockedCoverDesc")?
        .strip_prefix("（持有至少<@ro5.lose>")?;
    let (minimum, suit) = locked.split_once("</>枚")?;
    let flower = match suit {
        "花钱时可选）" => true,
        "厉钱时可选）" => false,
        _ => return None,
    };
    Some((flower, minimum.parse().ok().filter(|&amount| amount > 0)?))
}

pub(super) fn holds_suit(
    pkg: &Package,
    current: &Value,
    flower: bool,
    minimum: usize,
) -> RuleResult<bool> {
    let module = document(pkg, "Copper").or_bad_request("原包缺少通宝目录")?;
    let bag = current["module"]["copper"]["bag"]
        .as_object()
        .or_bad_request("通宝钱盒缺失")?;
    let coins = records(&module, "CopperData");
    let held = coin_counts(pkg, &coins, bag, bag.keys())?;
    Ok(if flower { held.flower } else { held.hazard } >= minimum)
}

pub(in crate::rlv2) fn project_options(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    player: &Value,
    scene: &mut Value,
    config: Option<&RunPoolConfig>,
) {
    let options = some_or!(scene["choices"].as_object_mut(), return);
    if let Some(status) = options.get_mut("choice_ro5_lokk56_2") {
        *status = json!(i64::from(qualifies_for_yan_gate(pkg, current)));
    }
    let flower = "choice_ro5_chest_4";
    let hazard = "choice_ro5_chest_5";
    if !(options.contains_key(flower) || options.contains_key(hazard)) {
        return;
    }
    let module = some_or!(document(pkg, "Copper"), return);
    let bag = some_or!(current["module"]["copper"]["bag"].as_object(), return);
    let coins = records(&module, "CopperData");
    let drawable_indexes = bag
        .iter()
        .filter_map(|(index, item)| drawable(detail, item).then_some(index));
    let Ok(count) = coin_counts(pkg, &coins, bag, drawable_indexes) else {
        return;
    };
    for (choice, count) in [(flower, count.flower), (hazard, count.hazard)] {
        if let Some(status) = options.get_mut(choice) {
            *status = json!(i64::from(count > 0));
        }
    }
    let candidates = if options.contains_key(flower) {
        [1, 2, 11]
    } else {
        [9, 10, 12]
    };
    let active: Vec<_> = candidates
        .into_iter()
        .map(|n| format!("choice_ro5_chest_{n}"))
        .filter(|id| options.get(id).and_then(Value::as_i64) == Some(1))
        .collect();
    let pool = rogue_5_mechanics::relic_pool(state, detail, current, false);
    let random_seed = random::keyed(state, current, "copper-chest", &player["cursor"].to_string());
    for (id, relic) in active.into_iter().zip(pick_pool_n(
        random_seed,
        &pool,
        3,
        config,
        PoolKind::ItemRelic,
    )) {
        scene["choiceAdditional"][id]["rewards"] = json!([{"id":relic,"count":1,"type":"ITEM"}]);
    }
}

pub(super) fn qualifies_for_yan_gate(pkg: &Package, current: &Value) -> bool {
    use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
    let has_yan = |record: &Record<'_>| record.str("NationId") == Some("yan");
    let Some(detail) = pkg.rogue_detail(THEME) else {
        return false;
    };
    // 招募结果在干员派遣或离队后仍保留，按招募记录统计炎国干员。
    current["inventory"]["recruit"]
        .object_values()
        .filter(|ticket| ticket["state"].as_i64() == Some(2))
        .filter(|ticket| {
            ticket["id"].as_str().is_some_and(|id| {
                detail.dict_record("RecruitTickets", id).is_some()
                    && recruit::custom_ticket_effect(&detail, id).is_none()
            })
        })
        .filter_map(|ticket| {
            let result = ticket.get("result")?;
            (result.field_bool("isUpgrade") != Some(true)
                && result.field_bool("isCure") != Some(true))
            .then(|| result["charId"].as_str())
            .flatten()
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(|id| pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, id))
        .filter(|record| {
            has_yan(record)
                || record.table("MainPower").as_ref().is_some_and(has_yan)
                || record
                    .list("SubPower")
                    .is_some_and(|powers| powers.records().any(|power| has_yan(&power)))
        })
        .take(4)
        .count()
        >= 4
}

pub(in crate::rlv2) fn next_scene(
    state: &mut PlayerState, current: &Value, choice: &str, event: &str,
) -> Option<&'static str> {
    let draw = random::keyed(state, current, "divine-scene", &format!("{choice}|{event}"));
    let succeeds = rng_chance(&mut SeededRng::new(draw), 0.5);
    Some(match choice {
        "choice_ro5_chest_3" if succeeds => "scene_ro5_chest_2",
        "choice_ro5_chest_3" => "scene_ro5_chest_3",
        // 原包未公开「点拨」的报价权重，沿用同类二选一事件的等权抽取。
        "choice_ro5_heaven4_4" if succeeds => "scene_ro5_heaven4_2",
        "choice_ro5_heaven4_4" => "scene_ro5_heaven4_3",
        "choice_ro5_heaven4_5" if succeeds => "scene_ro5_heaven4_6",
        "choice_ro5_heaven4_5" => "scene_ro5_heaven4_7",
        "choice_ro5_heaven4_12" => "scene_ro5_heaven4_4",
        "choice_ro5_double6b_5" | "choice_ro5_double6b_8" => {
            // 禳解的随机结果组来自事件表；各组权重未公布。
            let groups = ["scene_ro5_double6b_1", "scene_ro5_double6b_2", "scene_ro5_double6b_5",
                "scene_ro5_double6b_8", "scene_ro5_double6b_10"];
            groups[rng_below(&mut SeededRng::new(draw), groups.len())]
        }
        "choice_ro5_double6b_11" => "scene_ro5_double6b_10",
        "choice_ro5_ent3_7" if succeeds => "scene_ro5_ent3_9",
        "choice_ro5_ent3_19" if succeeds => "scene_ro5_ent3_14",
        "choice_ro5_ent3_31" if succeeds => "scene_ro5_ent3_23",
        "choice_ro5_ent3_7" | "choice_ro5_ent3_19" | "choice_ro5_ent3_31" => "scene_ro5_ent3_7",
        _ => return None,
    })
}

pub(in crate::rlv2) fn battle_stage(
    state: &mut PlayerState, current: &Value, choice: &str, event: &str,
) -> Option<String> {
    let id = match choice {
        "choice_ro5_bat9_4" => "ro5_t_9_a",
        "choice_ro5_bat9_6" => "ro5_t_9_b",
        "choice_ro5_bat9_7" => "ro5_t_9_c",
        "choice_ro5_bat9_8" => "ro5_e_t_9_b",
        "choice_ro5_bat9_9" => "ro5_e_t_9_c",
        "choice_ro5_bat9_5" => {
            return Some(format!(
                "ro5_n_4_{}",
                1 + rng_below(&mut SeededRng::new(random::keyed(state, current, "divine-battle", event)), 6)
            ));
        }
        _ => return None,
    };
    Some(id.into())
}

pub(super) fn trial_choice(choice: &str, option: u16) -> bool {
    let (family, id) = some_or!(
        choice
            .strip_prefix("choice_ro5_")
            .and_then(|s| s.rsplit_once('_')),
        return false
    );
    matches!(family, "lokk16" | "lokk26" | "lokk36" | "lokk46" | "lokk56")
        && id.parse() == Ok(option)
}

pub(super) fn trial_payment(choice: &str) -> bool {
    choice == "choice_ro5_lokk56_3" || (trial_choice(choice, 4) && choice != "choice_ro5_lokk56_4")
}

pub(in crate::rlv2) fn trial_failure(scene: &str) -> bool {
    scene
        .strip_prefix("scene_ro5_")
        .and_then(|scene| scene.rsplit_once('_'))
        .is_some_and(|(family, step)| {
            step == "9" && matches!(family, "lokk16" | "lokk26" | "lokk36" | "lokk46" | "lokk56")
        })
}
