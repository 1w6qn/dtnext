use serde_json::Value;

use super::Mission;

pub(super) fn target(mission: &Mission) -> i64 {
    if mission.zone {
        5
    } else {
        1
    }
}

fn event(stats: &Value, name: &str) -> i64 {
    stats
        .get("extraBattleInfo")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(key, _)| key.rsplit(',').next() == Some(name))
        .map(|(_, value)| dtnext_rules_core::medal::stat_number(Some(value)).max(0))
        .fold(0, i64::saturating_add)
}

pub(super) fn matches(mission: &Mission, stage: &str, rank: i64, stats: &Value) -> bool {
    if mission.zone {
        return !["act25side_tr", "act25side_st", "act25side_sp"]
            .iter()
            .any(|prefix| stage.starts_with(prefix));
    }
    if rank != 3 || mission.stage != stage {
        return false;
    }
    check_condition(&mission.id, stats)
}

fn check_condition(id: &str, stats: &Value) -> bool {
    let telemetry = stats.get("extraBattleInfo").is_some_and(Value::is_object);
    match id {
        "mission_1_4" => event(stats, "ristar_hit_enemy") >= 15,
        "mission_2_2" | "mission_4_3" => telemetry && event(stats, "cbrokt_fly") == 0,
        "mission_2_5" | "mission_3_2" => event(stats, "ristar_hit_enemy") >= 20,
        "mission_3_3" => telemetry && event(stats, "gravity_change") <= 2,
        "mission_3_4" => telemetry && event(stats, "ristar_kill_ally") == 0,
        "mission_3_5" | "mission_4_5" | "mission_7_3" => {
            telemetry && event(stats, "gravity_change") <= 3
        }
        "mission_4_2" => telemetry && event(stats, "ristar_capture") <= 5,
        "mission_4_4" => event(stats, "gravity_change") >= 5,
        "mission_5_3" => event(stats, "ristar_hit_enemy") >= 10,
        "mission_6_1" => telemetry && event(stats, "cbrokt_fly") <= 6,
        "mission_7_2" => event(stats, "ristar_hit_enemy") >= 16,
        "mission_8_2" => telemetry && event(stats, "ristar_capture") <= 6,
        _ => true,
    }
}
