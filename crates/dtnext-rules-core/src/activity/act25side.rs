use dtnext_data::Package;

pub const ORIGINAL: &str = "act25side";
pub const RERUN: &str = "act25sre";

pub fn edition_at(package: &Package, now: i64, reward_period: bool) -> Option<&'static str> {
    super::window::edition_at(package, now, reward_period, [RERUN, ORIGINAL])
}
