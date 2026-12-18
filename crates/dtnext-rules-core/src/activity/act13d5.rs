use dtnext_data::Package;
use super::window;

pub const ORIGINAL: &str = "act13d5";
pub const RERUN: &str = "act7sre";
pub const TOKEN: &str = "act13d5_token_securities";
pub const RERUN_TOKEN: &str = "act13d5_token_securities_rep_1";
pub const ORIGINAL_SHOP: &str = "shop_act13d5";
pub const RERUN_SHOP: &str = "shop_act7sre";

// 1.1.90 的勋章参数后来被复刻内容覆盖，勋章 ID 沿用同一套。
pub(crate) fn original_medal_params(id: &str, params: &mut [String]) {
    match (id, params) {
        ("medal_activity_13d5_02", [activity, _, target]) => {
            *activity = ORIGINAL.into();
            *target = "100".into();
        }
        ("medal_activity_13d5_07", [missions, _]) => {
            *missions = (1..=25)
                .map(|n| format!("13D5Activity_{n}"))
                .collect::<Vec<_>>()
                .join(";");
        }
        ("medal_activity_13d5_08", [activity, _]) => *activity = ORIGINAL.into(),
        ("medal_activity_13d5_09", [_, deadline]) => *deadline = "1604519999".into(),
        ("medal_activity_13d5_10", [activity, token, target]) => {
            *activity = ORIGINAL.into();
            *token = TOKEN.into();
            *target = "4000".into();
        }
        _ => {}
    }
}

pub fn edition_at(package: &Package, now: i64, reward_period: bool) -> Option<&'static str> {
    window::edition_at(package, now, reward_period, [ORIGINAL, RERUN])
}
