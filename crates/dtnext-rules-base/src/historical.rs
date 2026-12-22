use dtnext_data::Package;
use dtnext_rules_core::tables::{BUILDING_ROOT_CLASS, BUILDING_TABLE};

pub fn dorm_lock_active(package: &Package, now: i64) -> Option<bool> {
    let time = package.root_record(BUILDING_TABLE, BUILDING_ROOT_CLASS)?
        .table("StationManageConstData")?
        .i64("DormLockUpdateTime")
        .filter(|time| *time > 0)?;
    Some(now >= time)
}
