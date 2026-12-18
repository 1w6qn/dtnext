//! 四月辑录的首开、复刻和剧情回看窗口。

use dtnext_data::{Package, Record};

use super::window::ActivityPeriod;
use crate::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_ENUM, ACTIVITY_TABLE};

pub const FAMILIES: [&str; 5] = ["act3fun", "act4fun", "act5fun", "act6fun", "act7fun"];
pub const RAP_ACTIVITY: &str = "act17d7";

fn activity_info<'a>(package: &'a Package, family: &str) -> Option<Record<'a>> {
    let info = package.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, family)?;
    (package.enum_name(ACTIVITY_ENUM, info.i64("Type")?)? == "APRIL_FOOL").then_some(info)
}

pub fn featured(package: &Package, family: &str, now: i64) -> bool {
    activity_info(package, family)
        .is_some_and(|info| ActivityPeriod::Play.contains_with_positive_start(info, now))
}

pub fn family_open(package: &Package, family: &str, now: i64, period: ActivityPeriod) -> bool {
    let Some(first_start) = activity_info(package, family).and_then(|info| info.i64("StartTime"))
    else {
        return false;
    };
    first_start > 0 && now >= first_start && archive_open(package, now, period)
}

// 《四月辑录》复刻沿用当年活动窗口，旧活动的大厅开关仍各自按首开窗口投影。
fn archive_open(package: &Package, now: i64, period: ActivityPeriod) -> bool {
    FAMILIES
        .iter()
        .filter_map(|id| activity_info(package, id))
        .any(|info| period.contains_with_positive_start(info, now))
}

pub fn archive_open_since_2021(package: &Package, now: i64) -> bool {
    ActivityPeriod::Play.is_open_with_positive_start(package, RAP_ACTIVITY, now)
        || archive_open(package, now, ActivityPeriod::Play)
}
