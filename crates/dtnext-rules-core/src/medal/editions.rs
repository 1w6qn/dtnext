pub mod act38side {
    use super::{edition_params as params_for_edition, stat_number};
    use crate::activity::act38side::ORIGINAL;
    use crate::prelude::*;

    pub const FIREWORK_SHOW: &str = "medal_activity_38side_06";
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

    pub fn balloon_kills(enemy_stats: &Value, enemy_ids: &[String]) -> i64 {
        enemy_stats
            .array_items()
            .filter_map(|row| {
                let key = row.get("Key")?;
                let enemy_id = key.get("enemyId")?.as_str()?;
                (enemy_ids.iter().any(|id| id == enemy_id)
                    && key.field_str("counterType") == Some("HP_ZERO")
                    && stat_number(key.get("isInvalidKilled")) == 0)
                    .then(|| stat_number(row.get("Value")).max(0))
            })
            .fold(0, i64::saturating_add)
    }
}

pub mod act44side {
    use dtnext_data::Package;
    use serde_json::Value;

    use super::{edition_params, stat_number};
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

    pub fn battle_stat(extra_info: &Value, event: &str) -> i64 {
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
}

pub mod act46side {
    use dtnext_data::Package;

    use super::edition_params;
    use crate::activity::act46side::{ORIGINAL, RERUN};

    pub fn is_medal(id: &str) -> bool {
        id.starts_with("medal_activity_46side_")
    }

    pub fn is_battle_stat(activity: &str, stat: &str) -> bool {
        matches!(activity, ORIGINAL | RERUN) && matches!(stat, "use_xdmac" | "xdturt_weak")
    }

    // 首开热更 medal_table 使用首开代币、任务与统计参数。当前内容包记录复刻版。
    pub fn original_params(package: &Package, id: &str, params: &mut [String]) {
        match (id, params) {
            ("medal_activity_46side_02", [_, deadline]) => {
                if let Some(end) = edition_params::reward_deadline(package, ORIGINAL) {
                    *deadline = end;
                }
            }
            ("medal_activity_46side_04", [missions, _]) => {
                *missions = missions.replace("46sreActivity_", "46sideActivity_");
            }
            (
                "medal_activity_46side_05"
                | "medal_activity_46side_06"
                | "medal_activity_46side_10"
                | "medal_activity_46side_105",
                [activity, ..],
            ) => *activity = ORIGINAL.to_owned(),
            _ => {}
        }
    }
}

pub mod edition_params {
    use dtnext_data::Package;

    use super::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE};

    pub fn reward_deadline(pkg: &Package, activity: &str) -> Option<String> {
        pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, activity)?
            .i64("RewardEndTime")
            .map(|end| end.to_string())
    }
}
