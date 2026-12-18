use dtnext_data::Package;

use super::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE};

pub fn reward_deadline(pkg: &Package, activity: &str) -> Option<String> {
    pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, activity)?
        .i64("RewardEndTime")
        .map(|end| end.to_string())
}

pub fn coin_cost(activity: &str, coin: &str, target: i64) -> [String; 3] {
    [activity.to_owned(), coin.to_owned(), target.to_string()]
}
