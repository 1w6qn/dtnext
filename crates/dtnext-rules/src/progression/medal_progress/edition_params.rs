use dtnext_data::Package;

pub(super) use dtnext_rules_core::medal::edition_params::{coin_cost, reward_deadline};

pub(super) fn mission_group(
    pkg: &Package,
    activity: &str,
    fixed_target: Option<usize>,
) -> Option<Vec<String>> {
    let group = crate::mission::activity_group(pkg, activity)?;
    let target = fixed_target.unwrap_or(group.mission_ids.len());
    Some(vec![group.mission_ids.join(";"), target.to_string()])
}
