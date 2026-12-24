use super::{stage_cleared, window::ActivityPeriod};
use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;

pub const TYPE: &str = "TYPE_ACT9D0";
use crate::tables::ACTIVITY_TABLE as TABLE;
pub const DETAILS: &str = "TypeAct9d0Data";
pub const MAIN_ENTRY: &str = "main_01-10";

pub fn editions(package: &Package) -> impl Iterator<Item = (&str, Record<'_>)> {
    super::tables::detail_entries(package, DETAILS)
}

pub fn detail<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    editions(package).find_map(|(key, record)| (key == id).then_some(record))
}

pub fn basic<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    let basic = package.record(TABLE, "BasicInfo", id)?;
    (package.enum_name(dtnext_data::enums::ACTIVITY_TYPE, basic.i64("Type")?)? == TYPE)
        .then_some(basic)
}

pub fn token<'a>(package: &'a Package, id: &str) -> Option<&'a str> {
    detail(package, id)?.str("TokenItemId")
}

pub fn rewarding(package: &Package, id: &str, now: i64) -> bool {
    basic(package, id)
        .is_some_and(|row| ActivityPeriod::Claim.contains_with_positive_start(row, now))
}

pub fn entered(state: &mut PlayerState, _package: &Package, _id: &str) -> bool {
    stage_cleared(state, MAIN_ENTRY)
}
