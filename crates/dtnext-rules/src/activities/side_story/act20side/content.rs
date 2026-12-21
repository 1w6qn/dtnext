use dtnext_data::{List, Package, Record};

use dtnext_rules_core::tables::ACTIVITY_TABLE as ACTIVITY;
use crate::activities::shared::window::ActivityPeriod;
pub(super) use crate::activities::shared::tables::dictionary as dict;

use super::{ORIGINAL, PERMANENT, RERUN, TYPE};


pub(super) fn activity_root(package: &Package) -> Option<Record<'_>> {
    package.root_record(ACTIVITY, "clz_Torappu_ActivityTable")
}

pub(super) fn car_data(package: &Package) -> Option<Record<'_>> {
    activity_root(package)?.table("CarData")
}

pub(super) fn car_constants(package: &Package) -> Option<Record<'_>> {
    car_data(package)?.table("ConstData")
}

pub(super) fn strings(list: List<'_>) -> impl Iterator<Item = &str> {
    (0..list.len()).filter_map(move |index| list.str(index))
}

pub(super) fn equipment(package: &Package) -> impl Iterator<Item = (&str, Record<'_>)> {
    car_data(package)
        .into_iter()
        .flat_map(|row| dict(row, "CarDict"))
}

pub(super) fn slots<'a>(part: &Record<'a>) -> impl Iterator<Item = &'static str> + 'a {
    part.list("PosList").into_iter().flat_map(|list| {
        (0..list.len()).filter_map(move |i| {
            let slot = usize::try_from(list.i64(i)?).ok()?.checked_sub(1)?;
            super::SLOTS.get(slot).copied()
        })
    })
}

pub(super) fn edition_row<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    if !matches!(id, ORIGINAL | RERUN) {
        return None;
    }
    let basic = package.record(ACTIVITY, "BasicInfo", id)?;
    (package.enum_name(dtnext_data::enums::ACTIVITY_TYPE, basic.i64("Type")?)? == TYPE).then_some(basic)
}

pub(super) fn edition_open(package: &Package, id: &str, now: i64, rewards: bool) -> bool {
    let period = ActivityPeriod::from_rewards(rewards);
    edition_row(package, id).is_some_and(|row| period.contains_with_positive_start(row, now))
}

pub(super) fn retro_open(package: &Package, now: i64) -> bool {
    crate::activities::shared::sidestory::archive_open(package, PERMANENT, now)
}

pub(super) fn residents<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    crate::activities::shared::tables::detail_entries(package, "TypeAct20SideData")
        .find_map(|(key, row)| (key == id).then_some(row))
}

pub(super) fn random_part(part: &Record<'_>) -> bool {
    part.bool("ObtainInRandom") == Some(true)
}
