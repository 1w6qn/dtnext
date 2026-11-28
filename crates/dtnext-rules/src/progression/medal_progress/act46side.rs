use dtnext_data::Package;

use crate::act46side::{ORIGINAL, RERUN};

pub(super) const SHOP: &str = "medal_activity_46side_03";
pub(super) const ORIGINAL_SPEND: i64 = 4_000;

pub(super) fn is_medal(id: &str) -> bool {
    id.starts_with("medal_activity_46side_")
}

pub(super) fn is_battle_stat(activity: &str, stat: &str) -> bool {
    matches!(activity, ORIGINAL | RERUN) && matches!(stat, "use_xdmac" | "xdturt_weak")
}

// 首开热更 medal_table 使用首开代币、任务与统计参数。当前内容包记录复刻版。
pub(super) fn original_params(package: &Package, id: &str, params: &mut [String]) {
    match (id, params) {
        ("medal_activity_46side_02", [_, deadline]) => {
            if let Some(end) = package
                .record("activity_table", "BasicInfo", ORIGINAL)
                .and_then(|record| record.i64("RewardEndTime"))
            {
                *deadline = end.to_string();
            }
        }
        (SHOP, [activity, coin, target]) => {
            *activity = ORIGINAL.to_owned();
            *coin = "act46side_token_detector".to_owned();
            *target = ORIGINAL_SPEND.to_string();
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
