pub use crate::activity::{main_entry_cleared as entered, MAIN_ENTRY};
use crate::activity::window::ActivityPeriod;
use dtnext_data::{Package, Record};

pub const TYPE: &str = "TYPE_ACT9D0";
pub const DETAILS: &str = "TypeAct9d0Data";

pub fn editions(package: &Package) -> impl Iterator<Item = (&str, Record<'_>)> {
    crate::activity::tables::detail_entries(package, DETAILS)
}

pub fn detail<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    crate::activity::tables::first_detail(package, DETAILS, id)
}

pub fn basic<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    crate::activity::tables::verified_basic(package, id, TYPE)
}

pub fn token<'a>(package: &'a Package, id: &str) -> Option<&'a str> {
    detail(package, id)?.str("TokenItemId")
}

pub fn rewarding(package: &Package, id: &str, now: i64) -> bool {
    basic(package, id)
        .is_some_and(|row| ActivityPeriod::Claim.contains_with_positive_start(row, now))
}
