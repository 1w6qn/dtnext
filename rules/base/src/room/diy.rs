use std::collections::BTreeMap;

use dtnext_state::PlayerState;
use dtnext_rules_core::{RuleOptionExt, RuleResult};

pub fn completed_dorm_level(state: &mut PlayerState, slot: &str) -> Option<i64> {
    crate::construction::completed_room_level(state, slot, crate::room::DORMITORY_ROOM)
}

pub fn clamp_room_comfort(
    package: Option<&dtnext_data::Package>,
    room: &str,
    level: Option<i64>,
    raw: i64,
) -> RuleResult<i64> {
    let raw = raw.max(0);
    let (Some(package), Some(level)) = (package, level) else {
        return Ok(raw);
    };
    if level == 0 {
        return Ok(0);
    }
    let field = match room {
        "DORMITORY" => "DormData",
        "PRIVATE" => "PrivateRoomData",
        _ => return Ok(raw),
    };
    let limit = crate::construction::facility_phase(package, field, level)
        .and_then(|phase| phase.i64("DecorationLimit"))
        .filter(|limit| *limit > 0)
        .or_internal("缺少当前房间等级的氛围上限")?;
    Ok(raw.min(limit))
}

/// 客户端的 comfort 已是有效值。读时也为仍含旧超限值的活档封顶，
/// 不写入存档，也不改已发放的奖励。
pub fn effective_dorm_comfort(
    state: &mut PlayerState,
    package: Option<&dtnext_data::Package>,
    slot: &str,
) -> RuleResult<i64> {
    let stored = state.get_i64_or_zero(&["building", "rooms", "DORMITORY", slot, "comfort"]);
    clamp_room_comfort(package, "DORMITORY", completed_dorm_level(state, slot), stored)
}

pub(crate) fn dorm_comforts(
    state: &mut PlayerState,
    package: &dtnext_data::Package,
) -> RuleResult<BTreeMap<String, i64>> {
    crate::room::slot_ids(state, crate::room::DORMITORY_ROOM).into_iter()
        .map(|slot| {
            let comfort = effective_dorm_comfort(state, Some(package), &slot)?;
            Ok((slot, comfort))
        })
        .collect()
}
