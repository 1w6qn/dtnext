use super::edition_params as params_for_edition;
use crate::activity::act38side::ORIGINAL;
use crate::prelude::*;

pub const BALLOONS: &str = "medal_activity_38side_07";

pub fn is_medal(id: &str) -> bool {
    id.starts_with("medal_activity_38side_")
}

pub fn edition_params(pkg: &Package, edition: &str, id: &str, params: &mut [String]) {
    match (edition, id, params) {
        (ORIGINAL, "medal_activity_38side_02", [_, deadline, ..]) => {
            if let Some(end) = params_for_edition::reward_deadline(pkg, ORIGINAL) {
                *deadline = end;
            }
        }
        (ORIGINAL, "medal_activity_38side_05", [missions, ..]) => {
            *missions = missions.replace("38sreActivity_", "38sideActivity_");
        }
        (ORIGINAL, BALLOONS, [_, _, _, target, ..]) => *target = "200".to_owned(),
        (
            ORIGINAL,
            "medal_activity_38side_10" | "medal_activity_38side_105",
            [activity, ..],
        ) => {
            *activity = ORIGINAL.to_owned();
        }
        _ => {}
    }
}
