use dtnext_data::{List, Package, Record};

use super::{ORIGINAL, PERMANENT, RERUN, TYPE};

const ACTIVITY: &str = "activity_table";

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

pub(super) fn dict<'a>(
    record: Record<'a>,
    field: &str,
) -> impl Iterator<Item = (&'a str, Record<'a>)> {
    record.list(field).into_iter().flat_map(|list| {
        (0..list.len())
            .filter_map(move |i| list.table(i))
            .filter_map(|row| Some((row.str("Key")?, row.table("Value")?)))
    })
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
    (package.enum_name("enum__Torappu_ActivityType", basic.i64("Type")?)? == TYPE).then_some(basic)
}

pub(super) fn edition_open(package: &Package, id: &str, now: i64, rewards: bool) -> bool {
    let Some(row) = edition_row(package, id) else {
        return false;
    };
    let end = if rewards { "RewardEndTime" } else { "EndTime" };
    matches!(
        (row.i64("StartTime"), row.i64(end)),
        (Some(start), Some(end)) if start > 0 && (start..=end).contains(&now)
    )
}

pub(super) fn retro_open(package: &Package, now: i64) -> bool {
    package
        .record("retro_table", "RetroActList", PERMANENT)
        .and_then(|row| row.i64("StartTime"))
        .is_some_and(|start| start > 0 && now >= start)
}

pub(super) fn residents<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    let activity = activity_root(package)?.table("Activity")?;
    dict(activity, "TypeAct20SideData").find_map(|(key, record)| (key == id).then_some(record))
}

pub(super) fn random_part(part: &Record<'_>) -> bool {
    part.bool("ObtainInRandom") == Some(true)
}
