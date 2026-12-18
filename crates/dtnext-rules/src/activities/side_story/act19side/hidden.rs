use dtnext_data::Package;
use dtnext_rules_core::tables::ACTIVITY_TABLE;
use dtnext_rules_core::reward::RewardBundle;
use dtnext_rules_core::medal::stat_number;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::activities::missions::activity_battle_event_count;
use crate::RuleError;

const DV_S1: &str = "act19side_s01";
const DV_S2: &str = "act19side_s02";
const DOROTHY: &str = "enemy_1257_lydrty";
const HEAVY_ARMOR: (&str, &str) = ("enemy_1255_lybgpa", "trap_075_bgarmn");
const ASSAULT_ARMOR: (&str, &str) = ("enemy_1256_lyacpa", "trap_077_rmtarmn");

pub(crate) fn unlocked(state: &mut PlayerState, stage_id: &str) -> bool {
    !matches!(stage_id, DV_S1 | DV_S2)
        || state
            .get_i64(&["dungeon", "hideStages", stage_id, "unlock"])
            .unwrap_or(0)
            > 0
}

pub(crate) fn operator_allowed(stage_id: &str, char_id: &str) -> bool {
    match stage_id {
        DV_S1 => !matches!(char_id, "char_4048_doroth" | "char_108_silent"),
        DV_S2 => !matches!(
            char_id,
            "char_4048_doroth" | "char_108_silent" | "char_202_demkni"
        ),
        _ => true,
    }
}

pub(crate) fn adjust_first_clear_rewards(stage_id: &str, rewards: &mut [RewardBundle]) {
    if stage_id == DV_S2 {
        // DisplayDetailRewards has no quantity. PRTS DV-S-2 r421152 lists 20,000 LMD.
        for reward in rewards.iter_mut().filter(|reward| reward.id == "4001") {
            reward.count = 20_000;
        }
    }
}

pub(crate) fn refresh(state: &mut PlayerState, package: &Package) -> Result<(), RuleError> {
    for hidden_id in [DV_S1, DV_S2] {
        let Some(definition) = package.record(ACTIVITY_TABLE, "HiddenStageData", hidden_id)
        else {
            continue;
        };
        let Some(show_stage) = definition.str("ShowStageId") else {
            continue;
        };
        if state
            .get_i64(&["dungeon", "stages", show_stage, "state"])
            .unwrap_or(0)
            >= 2
        {
            update_missions(state, hidden_id, None)?;
        }
    }
    Ok(())
}

fn update_missions(
    state: &mut PlayerState,
    hidden_id: &str,
    completed_slot: Option<usize>,
) -> Result<(), RuleError> {
    let path = ["dungeon", "hideStages", hidden_id];
    let mut hidden = match state.get(&path) {
        Some(Value::Object(hidden)) => hidden,
        _ => serde_json::Map::new(),
    };
    let mut missions = match hidden.remove("missions") {
        Some(Value::Array(missions)) => missions,
        _ => Vec::new(),
    };
    missions.resize(2, Value::Null);
    for (index, mission) in missions.iter_mut().enumerate() {
        let target = mission.get("target").and_then(Value::as_i64);
        let value = mission.get("value").and_then(Value::as_i64);
        if !matches!((target, value), (Some(target), Some(value)) if target > 0 && value >= 0) {
            *mission = json!({"target": 1, "value": 0});
        }
        if completed_slot == Some(index) {
            let target = stat_number(mission.get("target"));
            if stat_number(mission.get("value")) < target {
                mission["value"] = json!(target);
                crate::system_push::enqueue(state, "hideStageMission", json!({
                    "stageId":hidden_id,"missionIdx":index,"state":4,
                }))?;
            }
        }
    }
    hidden.insert("missions".to_owned(), Value::Array(missions));
    hidden.entry("unlock").or_insert(json!(0));
    state.set_value(&path, Value::Object(hidden))?;
    Ok(())
}

pub(crate) fn armor_defeated(
    enemies: &Value,
    extra: &Value,
    chars: &Value,
    (enemy_id, trap_id): (&str, &str),
) -> i64 {
    let active = activity_battle_event_count(extra, enemies, enemy_id, "killed");
    let dormant = activity_battle_event_count(extra, enemies, trap_id, "killed").max(
        activity_battle_event_count(extra, enemies, trap_id, "be_killed"),
    );
    let trap_deaths = chars
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| {
            let key = &entry["Key"];
            key["charId"].as_str() == Some(trap_id) && key["counterType"].as_str() == Some("DEAD")
        })
        .map(|entry| stat_number(entry.get("Value")).max(0))
        .fold(0, i64::saturating_add);
    active.saturating_add(dormant.max(trap_deaths))
}

pub(crate) fn enemy_encountered(enemies: &Value, id: &str) -> bool {
    enemies.as_array().is_some_and(|rows| {
        rows.iter().any(|entry| {
            let key = &entry["Key"];
            key["enemyId"].as_str() == Some(id)
                && matches!(
                    key["counterType"].as_str(),
                    Some("ENCOUNTER" | "REACH_EXIT" | "DEADLIKE_REACH_EXIT")
                )
                && stat_number(entry.get("Value")) > 0
        })
    })
}

pub(crate) fn record_battle(
    state: &mut PlayerState,
    package: &Package,
    stage_id: &str,
    complete_state: i64,
    stats: &Value,
) -> Result<(), RuleError> {
    if !matches!(
        stage_id,
        "act19side_tr01" | "act19side_03" | "act19side_05" | "act19side_06" | "act19side_07"
    ) || complete_state < 2
    {
        return Ok(());
    }
    refresh(state, package)?;
    if complete_state != dtnext_rules_core::stage::COMPLETE_STATE {
        return Ok(());
    }
    let enemies = &stats["enemyStats"];
    let extra = &stats["extraBattleInfo"];
    let armor_defeated = |armor| armor_defeated(enemies, extra, &stats["charStats"], armor);
    // HiddenStageData 提供顺序与前置，战报条件取自关卡数据和 PRTS r431323/r431328。
    let (hidden_id, slot, reached) = match stage_id {
        "act19side_03" => (DV_S1, 0, armor_defeated(HEAVY_ARMOR) >= 1),
        "act19side_05" => (
            DV_S1,
            1,
            enemy_encountered(enemies, DOROTHY)
                && activity_battle_event_count(extra, enemies, DOROTHY, "killed") == 0,
        ),
        "act19side_06" => (DV_S2, 0, armor_defeated(ASSAULT_ARMOR) >= 1),
        "act19side_07" => (
            DV_S2,
            1,
            armor_defeated(HEAVY_ARMOR) >= 2 && armor_defeated(ASSAULT_ARMOR) >= 4,
        ),
        _ => return Ok(()),
    };
    if !reached {
        return Ok(());
    }
    let Some(mission) = package
        .record(ACTIVITY_TABLE, "HiddenStageData", hidden_id)
        .and_then(|definition| definition.list("Missions"))
        .and_then(|missions| missions.table(slot))
    else {
        return Ok(());
    };
    let prerequisite_cleared = mission.str("UnlockStageId").is_some_and(|stage| {
        state
            .get_i64(&["dungeon", "stages", stage, "state"])
            .unwrap_or(0)
            >= 2
    });
    if mission.str("MissionStageId") == Some(stage_id) && prerequisite_cleared {
        update_missions(state, hidden_id, Some(slot))?;
    }
    Ok(())
}
