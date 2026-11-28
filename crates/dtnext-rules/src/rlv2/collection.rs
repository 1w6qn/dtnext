use std::collections::BTreeSet;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::ext::{ext_get, ext_get_i64, ext_remove, ext_set_i64};
use crate::mission::collection::{active_rlv2_editions, advance_in_activity};
use crate::RuleError;

use super::BattleOutcome;

const RUN_PROGRESS: &[&str] = &["rlv2", "run", "collection"];

fn record(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    updates: &[(&str, &str, i64)],
) -> Result<(), RuleError> {
    if updates.is_empty() {
        return Ok(());
    }
    for activity in active_rlv2_editions(state, pkg, now) {
        for &(template, key, count) in updates {
            let path = ["rlv2", "run", "collection", &activity, template, key];
            let before = ext_get_i64(state, &path).unwrap_or_default();
            ext_set_i64(state, &path, before.saturating_add(count))?;
        }
    }
    Ok(())
}

pub(super) fn recruit(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    char_id: &str,
) -> Result<(), RuleError> {
    record(
        state,
        pkg,
        now,
        &[
            ("Rlv2RecruitChar", "", 1),
            ("Rlv2RecruitSpecificChar", char_id, 1),
        ],
    )
}

pub(super) fn freeze_copper(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    count: i64,
) -> Result<(), RuleError> {
    record(state, pkg, now, &[("Rlv2FreezeCopper", "", count)])
}

pub(super) fn gain_item(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    kind: &str,
) -> Result<(), RuleError> {
    if super::current_theme(state).as_deref() == Some("rogue_4") {
        match kind {
            "RELIC" => super::run_counter_add(state, &["gainedRelics"], 1),
            "ACTIVE_TOOL" => super::run_counter_add(state, &["activeTools"], 1),
            _ => {}
        }
    }
    record(state, pkg, now, &[("Rlv2GainItem", kind, 1)])
}

pub(super) fn visit_node(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    kind: i64,
) -> Result<(), RuleError> {
    if let Some(name) = pkg.enum_name("enum__Torappu_RoguelikeEventType", kind) {
        record(state, pkg, now, &[("Rlv2PassNodeType", name, 1)])?;
    }
    Ok(())
}

pub(super) fn pass_zone(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<(), RuleError> {
    if super::current_theme(state).as_deref() == Some("rogue_4") {
        if let Some(zone) = state.get_i64(&["rlv2", "current", "player", "cursor", "zone"]) {
            let id = state.get(&["rlv2", "current", "map", "zones", &zone.to_string(), "id"]);
            if id.as_ref().and_then(Value::as_str) == Some("zone_3") {
                super::run_counter_add(state, &["sarkaz", "passedZone3"], 1);
            }
        }
    }
    record(state, pkg, now, &[("Rlv2PassZone", "", 1)])
}

pub(super) fn record_battle_squad(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    squad: &Value,
) -> Result<(), RuleError> {
    if super::current_theme(state).as_deref() != Some("rogue_4")
        && active_rlv2_editions(state, pkg, now).is_empty()
    {
        return Ok(());
    }
    let ids = super::jiyuan_mechanics::squad_members(squad);
    let Some(troop) = state.get(&["rlv2", "current", "troop", "chars"]) else {
        return Ok(());
    };
    let chars: BTreeSet<_> = ids
        .iter()
        .filter_map(|id| troop[id]["charId"].as_str())
        .collect();
    if !chars.is_empty() {
        crate::ext::ext_set(state, &["rlv2", "battle", "collectionSquad"], json!(chars))?;
    }
    Ok(())
}

pub(super) fn battle_finished(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    snapshot: &Value,
    outcome: &BattleOutcome,
    victory: bool,
) -> Result<(), RuleError> {
    if outcome.give_up || outcome.interrupt {
        return Ok(());
    }
    if victory && super::current_theme(state).as_deref() == Some("rogue_4")
        && (snapshot["collectionSquad"].as_array().is_some_and(|squad| squad.iter()
            .any(|id| id.as_str() == Some("char_4151_tinman")))
            || outcome.deployments.contains_key("char_4151_tinman"))
    {
        super::run_counter_add(state, &["sarkaz", "tinmanWins"], 1);
    }
    let squad: Vec<_> = snapshot["collectionSquad"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|_| victory)
        .map(|id| format!("{}:{id}", outcome.complete_state))
        .collect();
    let mut updates: Vec<_> = outcome
        .enemy_kills
        .iter()
        .map(|(id, count)| ("Rlv2KillCertainEnemy", id.as_str(), *count))
        .collect();
    if victory && outcome.complete_state == 3 {
        updates.push(("Rlv2PerfectBattle", "", 1));
    }
    updates.extend(
        squad
            .iter()
            .map(|id| ("BattleFinishWithChar", id.as_str(), 1)),
    );
    record(state, pkg, now, &updates)
}

fn condition(template: &str, params: &[String], theme: &str, key: &str) -> bool {
    let param = |index: usize| params.get(index).map(String::as_str);
    match template {
        "Rlv2RecruitChar" | "Rlv2PerfectBattle" | "Rlv2PassZone" | "Rlv2FreezeCopper" => true,
        "Rlv2GainItem" => param(2) == Some(key) && (key != "CAPSULE" || theme == "rogue_1"),
        "Rlv2PassNodeType" => param(2) == Some(key),
        "Rlv2KillCertainEnemy" | "Rlv2RecruitSpecificChar" => {
            param(1) == Some(theme) && param(2) == Some(key)
        }
        "BattleFinishWithChar" => key.split_once(':').is_some_and(|(rank, char_id)| {
            param(1) == Some(char_id)
                && rank
                    .parse::<i64>()
                    .ok()
                    .zip(param(3).and_then(|v| v.parse().ok()))
                    .is_some_and(|(actual, required)| actual >= required)
        }),
        _ => false,
    }
}

pub(crate) fn settle(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    theme: &str,
    mode: &str,
    brief: &Value,
    success: bool,
) -> Result<(), RuleError> {
    if let Some(Value::Object(editions)) = ext_get(state, RUN_PROGRESS) {
        for (activity, templates) in editions {
            for (template, counters) in templates.as_object().into_iter().flatten() {
                for (key, count) in counters.as_object().into_iter().flatten() {
                    let count = count.as_i64().unwrap_or_default();
                    advance_in_activity(state, pkg, now, &activity, template, count, |params| {
                        condition(template, params, theme, key)
                    })?;
                }
            }
        }
    }
    if success {
        let end = brief["endTs"].as_i64().unwrap_or(now);
        for activity in active_rlv2_editions(state, pkg, end) {
            advance_in_activity(state, pkg, now, &activity, "Rlv2PassEnding", 1, |params| {
                params.get(1).map(String::as_str) == Some(theme)
                    && params.get(2).map(String::as_str) == Some(mode)
            })?;
            advance_in_activity(state, pkg, now, &activity, "Rlv2PassZone", 1, |_| true)?;
        }
    }
    Ok(())
}

pub(crate) fn clear(state: &mut PlayerState) -> Result<(), RuleError> {
    ext_remove(state, RUN_PROGRESS)?;
    Ok(())
}
