use dtnext_data::Package;

use super::edition_params;
use crate::activity::act44side::{ORIGINAL, RERUN};

pub fn is_medal(id: &str) -> bool {
    id.starts_with("medal_activity_44side_")
}

pub fn is_mission_medal(id: &str) -> bool {
    matches!(id, "medal_activity_44side_02" | "medal_activity_44side_04")
}

pub fn original_params(pkg: &Package, id: &str, params: &mut [String]) {
    match (id, params) {
        ("medal_activity_44side_02", [_, deadline, ..]) => {
            if let Some(end) = edition_params::reward_deadline(pkg, ORIGINAL) {
                *deadline = end;
            }
        }
        ("medal_activity_44side_04", [missions, ..]) => {
            *missions = missions.replace("44sreActivity_", "44sideActivity_");
        }
        ("medal_activity_44side_06", [activity, ..]) => {
            *activity = ORIGINAL.to_owned();
        }
        ("medal_activity_44side_10", [activity, _, target, ..]) => {
            *activity = ORIGINAL.to_owned();
            *target = "30".to_owned();
        }
        ("medal_activity_44side_105", [activity, _, target, ..]) => {
            *activity = ORIGINAL.to_owned();
            *target = "50".to_owned();
        }
        _ => {}
    }
}

pub fn is_battle_stat(activity: &str, event: &str) -> bool {
    matches!(activity, ORIGINAL | RERUN)
        && matches!(event, "pckstp_manual_active" | "trap_boxnma_killed")
}
