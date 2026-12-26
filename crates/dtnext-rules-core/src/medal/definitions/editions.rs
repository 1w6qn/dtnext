use dtnext_data::Package;

use crate::activity::{act13d5, act25side, act38side, act42side, act44side, act46side, act9d0};
use crate::medal::{self, edition_params};

#[derive(PartialEq, Eq)]
pub(super) struct MedalEditions {
    original_casimir: bool,
    original_lone_trail: bool,
    firework_edition: Option<&'static str>,
    original_gunsmith: bool,
    original_ruin: bool,
    original_snow: bool,
    original_taichi: bool,
}

impl MedalEditions {
    pub(super) fn at(package: &Package, now: i64) -> Self {
        Self {
            original_casimir: act13d5::edition_at(package, now, true) == Some(act13d5::ORIGINAL),
            original_lone_trail: act25side::edition_at(package, now, true)
                == Some(act25side::ORIGINAL),
            firework_edition: act38side::edition_at(package, now, true),
            original_gunsmith: act42side::edition_at(package, now, true)
                == Some(act42side::ORIGINAL),
            original_ruin: act44side::active_id(package, now, true) == Some(act44side::ORIGINAL),
            original_snow: act46side::edition_at(package, now, true) == Some(act46side::ORIGINAL),
            original_taichi: act9d0::rewarding(package, "act16d5", now),
        }
    }

    pub(super) fn apply_params(
        &self,
        package: &Package,
        id: &str,
        template: &str,
        params: &mut Vec<String>,
    ) {
        if self.original_casimir && template != "ActivityCoinCost" {
            act13d5::original_medal_params(id, params);
        }
        if self.original_lone_trail {
            lone_trail_original_params(package, id, params);
        }
        if let Some(edition) = self.firework_edition {
            medal::act38side::edition_params(package, edition, id, params);
        }
        if self.original_gunsmith {
            gunsmith_original_params(package, id, params);
        }
        if self.original_ruin {
            medal::act44side::original_params(package, id, params);
        }
        if self.original_snow {
            medal::act46side::original_params(package, id, params);
        }
        if self.original_taichi && id == "medal_activity_16d5_02" {
            *params = vec!["act16d5".into(), "300".into()];
        }
    }
}

fn lone_trail_original_params(pkg: &Package, id: &str, params: &mut [String]) {
    use crate::activity::act25side::ORIGINAL;

    match (id, params) {
        ("medal_activity_25side_02", values) => {
            if let (Some(end), Some(deadline)) = (
                edition_params::reward_deadline(pkg, ORIGINAL),
                values.get_mut(1),
            ) {
                *deadline = end;
            }
        }
        ("medal_activity_25side_05", [missions, ..]) => {
            *missions = missions.replace("25sreActivity_", "25sideActivity_");
        }
        ("medal_activity_25side_07", [edition, ..]) => {
            *edition = ORIGINAL.to_owned();
        }
        _ => {}
    }
}

fn gunsmith_original_params(pkg: &Package, id: &str, params: &mut [String]) {
    use crate::activity::act42side::{schedule, ORIGINAL};
    match (id, params) {
        ("medal_activity_42side_02", [_, deadline, ..]) => {
            if let Some(window) = schedule(pkg, ORIGINAL) {
                *deadline = window.reward_end.to_string();
            }
        }
        ("medal_activity_42side_05", [missions, ..]) => {
            *missions = missions.replace("42sreActivity_", "42sideActivity_");
        }
        (
            "medal_activity_42side_06" | "medal_activity_42side_10" | "medal_activity_42side_105",
            [edition, ..],
        ) => {
            *edition = ORIGINAL.to_owned();
        }
        _ => {}
    }
}
