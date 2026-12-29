use dtnext_data::Package;

pub const ORIGINAL: &str = "act42side";
pub const RERUN: &str = "act42sre";

pub const TYPE: &str = "TYPE_ACT42SIDE";

#[derive(Clone, Copy)]
pub struct Schedule {
    pub start: i64,
    pub end: i64,
    pub reward_end: i64,
}

pub fn schedule(package: &Package, id: &str) -> Option<Schedule> {
    let row = crate::activity::tables::verified_basic(package, id, TYPE)?;
    let (start, end, reward_end) = crate::activity::window::validated_times(row)?;
    Some(Schedule { start, end, reward_end })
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
