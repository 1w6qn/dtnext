use dtnext_data::Package;
use serde_json::Value;

use super::{stat_number, ACTIVITY_BASIC_INFO, ACTIVITY_TABLE};
use crate::act44side::{ORIGINAL, RERUN};

pub(super) const SHOP: &str = "medal_activity_44side_03";
pub(super) const ORIGINAL_SPEND: i64 = 4000;

pub(super) fn is_medal(id: &str) -> bool {
    id.starts_with("medal_activity_44side_")
}

pub(super) fn is_mission_medal(id: &str) -> bool {
    matches!(id, "medal_activity_44side_02" | "medal_activity_44side_04")
}

pub(super) fn original_params(pkg: &Package, id: &str, params: &mut [String]) {
    match (id, params) {
        ("medal_activity_44side_02", [_, deadline, ..]) => {
            if let Some(end) = pkg
                .record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, ORIGINAL)
                .and_then(|row| row.i64("RewardEndTime"))
            {
                *deadline = end.to_string();
            }
        }
        (SHOP, [activity, item, target, ..]) => {
            *activity = ORIGINAL.to_owned();
            *item = "act44side_token_ticket".to_owned();
            *target = ORIGINAL_SPEND.to_string();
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

pub(super) fn is_battle_stat(activity: &str, event: &str) -> bool {
    matches!(activity, ORIGINAL | RERUN)
        && matches!(event, "pckstp_manual_active" | "trap_boxnma_killed")
}

pub(super) fn battle_stat(extra_info: &Value, event: &str) -> i64 {
    let Some(stats) = extra_info.as_object() else {
        return 0;
    };
    // 客户端复合键按主体分组。裸键可由结算上报提供相同总量，避免两者累加。
    let compound = stats.iter().filter_map(|(key, value)| {
        let payload = key.strip_prefix("SIMPLE,")?;
        let name = payload.split_once(',').map_or(payload, |(_, name)| name);
        (name == event).then(|| stat_number(Some(value)).max(0))
    });
    compound
        .reduce(i64::saturating_add)
        .unwrap_or_else(|| stat_number(stats.get(event)).max(0))
}
