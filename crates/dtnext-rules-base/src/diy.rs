use dtnext_state::PlayerState;

pub fn completed_dorm_level(state: &mut PlayerState, slot: &str) -> Option<i64> {
    let path = ["building", "roomSlots", slot];
    let room = state.get(&path)?;
    if room["roomId"].as_str() != Some("DORMITORY") {
        return None;
    }
    Some(crate::construction::completed_slot_level(
        room["state"].as_i64()?,
        room["level"].as_i64()?,
    ))
}

pub fn clamp_dorm_comfort(
    package: Option<&dtnext_data::Package>,
    level: Option<i64>,
    raw: i64,
) -> i64 {
    let raw = raw.max(0);
    let (Some(package), Some(level)) = (package, level) else {
        return raw;
    };
    if level == 0 {
        return 0;
    }
    let limit = usize::try_from(level - 1).ok().and_then(|index| {
        package
            .root_record(crate::room::BUILDING_TABLE, "clz_Torappu_BuildingData")?
            .table("DormData")?
            .list("Phases")?
            .table(index)?
            .i64("DecorationLimit")
            .filter(|limit| *limit > 0)
    });
    limit.map_or(raw, |limit| raw.min(limit))
}

/// 客户端的 comfort 已是有效值。读时也为仍含旧超限值的活档封顶，
/// 不写入存档，也不改已发放的奖励。
pub fn effective_dorm_comfort(
    state: &mut PlayerState,
    package: Option<&dtnext_data::Package>,
    slot: &str,
) -> i64 {
    let stored = state
        .get_i64(&["building", "rooms", "DORMITORY", slot, "comfort"])
        .unwrap_or(0);
    clamp_dorm_comfort(package, completed_dorm_level(state, slot), stored)
}
