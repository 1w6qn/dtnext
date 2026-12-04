use dtnext_data::Package;

use super::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE};

pub(super) fn reward_deadline(pkg: &Package, activity: &str) -> Option<String> {
    pkg.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, activity)?
        .i64("RewardEndTime")
        .map(|end| end.to_string())
}

pub(super) fn coin_cost(activity: &str, coin: &str, target: i64) -> [String; 3] {
    [activity.to_owned(), coin.to_owned(), target.to_string()]
}

pub(super) fn mission_group(
    pkg: &Package,
    activity: &str,
    fixed_target: Option<usize>,
) -> Option<Vec<String>> {
    let group = crate::mission::activity_group(pkg, activity)?;
    let target = fixed_target.unwrap_or(group.mission_ids.len());
    Some(vec![group.mission_ids.join(";"), target.to_string()])
}
