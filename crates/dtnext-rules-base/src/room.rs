use dtnext_data::Package;

/// 房间容量所在表与容器字段（manifest 里的字段名）。
pub const BUILDING_TABLE: &str = "building_data";
pub const ROOMS_FIELD: &str = "Rooms";
/// 训练室类型名（房间 slot 的 roomId 取值）。
pub const TRAINING_ROOM: &str = "TRAINING";
/// 宿舍（「患难之交」心情互换只在宿舍换班时触发）。
pub const DORMITORY_ROOM: &str = "DORMITORY";
/// 训练室房间记录容器（building.rooms.TRAINING）。
pub const TRAINING_ROOMS_FIELD: &str = "TRAINING";

/// 读房间某一级的进驻上限。
///
/// 数据路径：building_data.Rooms[roomId].Phases[level-1].MaxStationedNum。
/// 房间/等级/字段缺失时返回 None（调用方不做上限校验）。
pub fn room_capacity(package: &Package, room_id: &str, level: i64) -> Option<i64> {
    if level < 1 {
        return None;
    }
    let room = package.record(BUILDING_TABLE, ROOMS_FIELD, room_id)?;
    let phases = room.list("Phases")?;
    let phase = phases.table((level - 1) as usize)?;
    phase.i64("MaxStationedNum")
}
