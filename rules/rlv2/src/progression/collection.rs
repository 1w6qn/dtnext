use std::collections::BTreeSet;
use dtnext_rules_core::prelude::*;
use crate::ext::{ext_get, ext_get_i64, ext_remove, ext_set_i64};
use crate::BattleOutcome;

const RUN_PROGRESS: &[&str] = &["rlv2", "run", "collection"];

fn record(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    updates: &[(&str, &str, i64)],
) -> RuleResult {
    if updates.is_empty() {
        return Ok(());
    }
    for activity in (pkg.services.collection_editions)(state, pkg, now) {
        for &(template, key, count) in updates {
            let path = ["rlv2", "run", "collection", &activity, template, key];
            let before = ext_get_i64(state, &path).unwrap_or_default();
            ext_set_i64(state, &path, before.saturating_add(count))?;
        }
    }
    Ok(())
}

pub(crate) fn recruit(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    char_id: &str,
) -> RuleResult {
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

pub(crate) fn freeze_copper(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    count: i64,
) -> RuleResult {
    record(state, pkg, now, &[("Rlv2FreezeCopper", "", count)])
}

pub(crate) fn gain_item(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    kind: &str,
) -> RuleResult {
    match kind {
        "RELIC" => crate::run_counter_add(state, &["gainedRelics"], 1),
        "ACTIVE_TOOL" => crate::run_counter_add(state, &["activeTools"], 1),
        _ => {}
    }
    record(state, pkg, now, &[("Rlv2GainItem", kind, 1)])
}

pub(crate) fn visit_node(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    kind: i64,
) -> RuleResult {
    if let Some(name) = pkg.enum_name("enum__Torappu_RoguelikeEventType", kind) {
        record(state, pkg, now, &[("Rlv2PassNodeType", name, 1)])?;
    }
    Ok(())
}

pub(crate) fn gain_experience(state: &mut PlayerState, gained: i64, levels: i64, hope: i64) {
    if gained > 0 {
        crate::run_counter_add(state, &["expEarned"], gained);
    }
    if levels > 0 {
        crate::run_counter_add(state, &["levelUps"], levels);
    }
    gain_hope(state, hope);
}

pub(crate) fn gain_hope(state: &mut PlayerState, amount: i64) {
    if amount > 0 {
        crate::run_counter_add(state, &["hopeGained"], amount);
    }
}

// 战斗伤害已由战报归档，这里只接收实际扣掉的目标生命。
pub(crate) fn nonbattle_hp_loss(state: &mut PlayerState, theme: &str, lost: i64) {
    if lost <= 0 {
        return;
    }
    if theme == "rogue_2" {
        crate::rogue_2_archive::lose_hp(state, lost);
    } else {
        crate::run_counter_add(state, &["nonBattleHpLost"], lost);
    }
}

pub(crate) fn record_zone3_roster(
    state: &mut PlayerState, pkg: &Package, current: &Value, zone: i64,
) -> RuleResult {
    if current["map"]["zones"][zone.to_string()]["id"] != "zone_3" {
        return Ok(());
    }
    let mut positions = [0; 2];
    for ch in current["troop"]["chars"].object_values() {
        if ch["type"].as_str() == Some(crate::mercenary::STATE) {
            continue;
        }
        let position = crate::common::member_form_id(ch)
            .and_then(|id| pkg.character_or_patch(id))
            .and_then(|row| row.i64("Position"));
        match position {
            Some(1) => positions[0] += 1,
            Some(2) => positions[1] += 1,
            _ => {}
        }
    }
    if positions.into_iter().any(|n| n >= 6) {
        ext_set_i64(state, &["rlv2", "run", "zone3Qualified"], 1)?;
    }
    Ok(())
}

pub(crate) fn pass_zone(
    state: &mut PlayerState, pkg: &crate::Context<'_>, current: &Value, zone: i64, now: i64,
) -> RuleResult {
    if matches!(current["game"]["theme"].as_str(), Some("rogue_3" | "rogue_4")) {
        record_zone3_roster(state, pkg, current, zone)?;
    }
    if let Some(id) = current["map"]["zones"][zone.to_string()]["id"].as_str() {
        crate::run_counter_add(state, &["clearedZones", id], 1);
    }
    record(state, pkg, now, &[("Rlv2PassZone", "", 1)])
}

pub(crate) fn battle_finished(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    snapshot: &Value,
    outcome: &BattleOutcome,
    victory: bool,
    perfect: bool,
) -> RuleResult {
    if outcome.give_up || outcome.interrupt {
        return Ok(());
    }
    let chars: BTreeSet<_> = snapshot["squadChars"].array_items()
        .filter_map(|member| member["charId"].as_str())
        .collect();
    if victory {
        let theme = crate::current_theme(state);
        let defs = dtnext_rules_core::medal::medal_defs(pkg, now);
        let with_required_char = defs.rows.iter().any(|def| {
            def.template == "Rlv2FinishBattleWithSpecChar"
                && def.params.first() == theme.as_ref()
                && def.params.iter().skip(1).take(2).any(|id| {
                    chars.contains(id.as_str()) || outcome.deployments.contains_key(id.as_str())
                })
        });
        if with_required_char {
            crate::run_counter_add(state, &["specCharWins"], 1);
        }
    }
    let squad: Vec<_> = chars
        .into_iter()
        .filter(|_| victory)
        .map(|id| format!("{}:{id}", outcome.complete_state))
        .collect();
    let mut updates: Vec<_> = outcome
        .enemy_kills
        .iter()
        .map(|(id, count)| ("Rlv2KillCertainEnemy", id.as_str(), *count))
        .collect();
    if perfect {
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
    pkg: &crate::Context<'_>,
    now: i64,
    theme: &str,
    mode: &str,
    brief: &Value,
    success: bool,
) -> RuleResult {
    if let Some(Value::Object(editions)) = ext_get(state, RUN_PROGRESS) {
        for (activity, templates) in editions {
            for (template, counters) in templates.object_entries() {
                for (key, count) in counters.object_entries() {
                    let count = count.i64_or_zero();
                    (pkg.services.advance_collection)(state, pkg, now, &activity, template, count, &|params| {
                        condition(template, params, theme, key)
                    })?;
                }
            }
        }
    }
    if success {
        let end = brief["endTs"].as_i64().unwrap_or(now);
        for activity in (pkg.services.collection_editions)(state, pkg, end) {
            (pkg.services.advance_collection)(state, pkg, now, &activity, "Rlv2PassEnding", 1, &|params| {
                params.get(1).map(String::as_str) == Some(theme)
                    && params.get(2).map(String::as_str) == Some(mode)
            })?;
            (pkg.services.advance_collection)(state, pkg, now, &activity, "Rlv2PassZone", 1, &|_| true)?;
        }
    }
    Ok(())
}

pub(crate) fn clear(state: &mut PlayerState) -> RuleResult {
    ext_remove(state, RUN_PROGRESS)?;
    Ok(())
}
