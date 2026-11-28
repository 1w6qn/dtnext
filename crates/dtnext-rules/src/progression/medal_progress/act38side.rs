use dtnext_data::Package;
use serde_json::Value;

use super::{stat_number, ACTIVITY_BASIC_INFO, ACTIVITY_TABLE};
use crate::act38side::{ORIGINAL, RERUN};

pub(super) const SHOP: &str = "medal_activity_38side_03";
pub(super) const FIREWORK_SHOW: &str = "medal_activity_38side_06";
pub(super) const BALLOONS: &str = "medal_activity_38side_07";
pub(super) const ORIGINAL_SPEND: i64 = 4000;

pub(super) fn is_medal(id: &str) -> bool {
    id.starts_with("medal_activity_38side_")
}

pub(super) fn edition_params(pkg: &Package, edition: &str, id: &str, params: &mut [String]) {
    match (edition, id, params) {
        (ORIGINAL, "medal_activity_38side_02", [_, deadline, ..]) => {
            if let Some(end) = pkg
                .record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, ORIGINAL)
                .and_then(|row| row.i64("RewardEndTime"))
            {
                *deadline = end.to_string();
            }
        }
        (ORIGINAL, SHOP, [activity, item, target, ..]) => {
            *activity = ORIGINAL.to_owned();
            *item = "act38side_token_ticket".to_owned();
            *target = ORIGINAL_SPEND.to_string();
        }
        (RERUN, SHOP, [activity, ..]) => *activity = RERUN.to_owned(),
        (ORIGINAL, "medal_activity_38side_05", [missions, ..]) => {
            *missions = missions.replace("38sreActivity_", "38sideActivity_");
        }
        (ORIGINAL, BALLOONS, [_, _, _, target, ..]) => *target = "200".to_owned(),
        (ORIGINAL, "medal_activity_38side_10" | "medal_activity_38side_105", [activity, ..]) => {
            *activity = ORIGINAL.to_owned();
        }
        _ => {}
    }
}

pub(super) fn balloon_kills(enemy_stats: &Value, enemy_ids: &[String]) -> i64 {
    enemy_stats
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let key = row.get("Key")?;
            let enemy_id = key.get("enemyId")?.as_str()?;
            (enemy_ids.iter().any(|id| id == enemy_id)
                && key.get("counterType").and_then(Value::as_str) == Some("HP_ZERO")
                && stat_number(key.get("isInvalidKilled")) == 0)
                .then(|| stat_number(row.get("Value")).max(0))
        })
        .fold(0, i64::saturating_add)
}
