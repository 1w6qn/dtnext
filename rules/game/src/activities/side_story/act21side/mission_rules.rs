pub(crate) use dtnext_rules_core::activity::main_entry_cleared as unlocked;
use dtnext_rules_core::prelude::*;
use crate::activities::missions::*;

pub(crate) struct SiracusanoBattle<'a> {
    pub stage: &'a str,
    pub rank: i64,
    pub enemy_stats: &'a Value,
    pub extra_info: &'a Value,
    pub char_stats: &'a Value,
    pub squad: &'a Value,
}

pub fn refresh_siracusano(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
    let edition = some_or!(crate::act21side::edition_at(pkg, now, true), return Ok(()));
    if !unlocked(state) {
        return Ok(());
    }
    for meta in activity_definitions(pkg, edition, false) {
        stage::clear::initialize_mission(state, pkg, &meta)?;
    }
    Ok(())
}

fn deployed_owned_char(
    state: &mut PlayerState,
    battle: &SiracusanoBattle<'_>,
    char_id: &str,
) -> i64 {
    let deployment = dtnext_rules_core::battle_stats::char_total(battle.char_stats, "SPAWN", |id| id == char_id);
    if deployment == 0 {
        return 0;
    }
    let own = battle
        .squad.field_array("slots")
        .into_iter()
        .flatten()
        .filter_map(|slot| slot.get("charInstId")?.as_i64().filter(|id| *id > 0))
        .any(|id| {
            state
                .object_row(&["troop", "chars", &id.to_string()])
                .and_then(|row| row.get_str("charId")).as_deref()
                == Some(char_id)
        });
    if own { deployment } else { 0 }
}

fn matches_battle(
    state: &mut PlayerState,
    meta: &MissionDef,
    battle: &SiracusanoBattle<'_>,
) -> bool {
    let number = |index| param_at(meta, index).parse::<i64>().ok();
    let branch = param_at(meta, 0);
    match (meta.template.as_str(), branch) {
        ("CompleteAnyStage" | "CompleteStageAct", _) => {
            stage::clear::matches_clear(meta, battle.stage, battle.rank)
        }
        ("CompleteStageCondition", "8" | "9") => stage::records::battle_threshold(
            meta, battle.stage, battle.rank, battle.extra_info, battle.enemy_stats,
        ),
        ("CompleteStageCondition", "13") => {
            param_at(meta, 2) == battle.stage
                && number(1).is_some_and(|rank| battle.rank >= rank)
                && number(4).is_some_and(|n| deployed_owned_char(state, battle, param_at(meta, 3)) >= n)
        }
        _ => false,
    }
}

pub(crate) fn record_siracusano_battle(
    state: &mut PlayerState,
    pkg: &Package,
    started_at: i64,
    battle: &SiracusanoBattle<'_>,
) -> RuleResult {
    let edition = some_or!(crate::act21side::edition_at(pkg, started_at, false), return Ok(()));
    if !matches!(battle.rank, 2 | 3) || !unlocked(state) {
        return Ok(());
    }
    for meta in activity_definitions(pkg, edition, false) {
        if !mission_active(state, pkg, &meta) || !matches_battle(state, &meta, battle) {
            continue;
        }
        let prior = saved_value(state, &meta);
        set_node(
            state,
            &meta,
            MISSION_STATE_ACTIVE,
            target_of(&meta),
            prior.saturating_add(1),
        )?;
    }
    Ok(())
}
