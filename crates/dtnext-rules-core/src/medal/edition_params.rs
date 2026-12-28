use dtnext_data::Package;


pub fn reward_deadline(pkg: &Package, activity: &str) -> Option<String> {
    pkg.activity_info(activity)?
        .i64("RewardEndTime")
        .map(|end| end.to_string())
}
