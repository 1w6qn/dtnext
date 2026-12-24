use dtnext_data::Package;

pub const ORIGINAL: &str = "act42side";
pub const RERUN: &str = "act42sre";

pub const TYPE: &str = "TYPE_ACT42SIDE";
use crate::tables::ACTIVITY_TABLE as TABLE;

#[derive(Clone, Copy)]
pub struct Schedule {
    pub start: i64,
    pub end: i64,
    pub reward_end: i64,
}

pub fn schedule(package: &Package, id: &str) -> Option<Schedule> {
    let row = package.record(TABLE, "BasicInfo", id)?;
    let (start, end, reward_end) = super::window::validated_times(row)?;
    (package.enum_name(dtnext_data::enums::ACTIVITY_TYPE, row.i64("Type")?)? == TYPE).then_some(
        Schedule {
            start,
            end,
            reward_end,
        },
    )
}

pub fn edition_at(package: &Package, now: i64, rewards: bool) -> Option<&'static str> {
    [RERUN, ORIGINAL].into_iter().find(|id| {
        schedule(package, id).is_some_and(|window| {
            let end = if rewards {
                window.reward_end
            } else {
                window.end
            };
            (window.start..=end).contains(&now)
        })
    })
}

pub const MEDAL_TEMPLATE: &str = "Act42sideUnlockGunCnt";
