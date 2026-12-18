use dtnext_data::{Package, Record};
use super::window::{self, ActivityPeriod, ActivityWindow};

pub const ORIGINAL: &str = "act44side";
pub const RERUN: &str = "act44sre";

const ACTIVITY_TYPE: &str = "TYPE_ACT44SIDE";

pub fn active_id(package: &Package, now: i64, reward_period: bool) -> Option<&str> {
    window::latest_edition_at(
        details(package).filter_map(|(id, _)| Some((id, schedule(package, id)?))),
        ActivityPeriod::from_rewards(reward_period),
        now,
    )
}

pub fn schedule(package: &Package, id: &str) -> Option<ActivityWindow> {
    let basic = super::tables::verified_basic(package, id, ACTIVITY_TYPE)?;
    ActivityWindow::validated(basic)
}

pub fn details(package: &Package) -> impl Iterator<Item = (&str, Record<'_>)> {
    super::tables::detail_entries(package, "TypeAct44SideData")
}

pub const MEDAL_TEMPLATE: &str = "ActivityMilestonePoint";
