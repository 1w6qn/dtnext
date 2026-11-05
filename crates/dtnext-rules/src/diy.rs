//! 自定义（DIY）基建：/building/upgradeDiyLevel。
//!
//! 参考实现（DoctorateTs app/game/modules/building/logic/construction.ts:upgradeDiyLevel）是
//! "简化实现"——不扣任何资源，只把 `event.building` 刷新到下一个 04:00/16:00 重置边界，
//! 让客户端重新拉取基建事件。这里保持同一行为（202 + delta）。

use anyhow::Result;
use dtnext_state::PlayerState;

/// `/building/upgradeDiyLevel` 的结果。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DiyLevelOutcome {
    /// 写入后的 `event.building`。
    pub event_building: i64,
    /// `event.building` 是否真的变了。
    pub changed: bool,
}

/// 刷新 `event.building` 到下一个重置边界（无其它副作用）。
pub fn upgrade_diy_level(state: &mut PlayerState, now: i64) -> Result<DiyLevelOutcome> {
    let boundary = crate::reset::next_daily_boundary(now);
    let changed = state.set_i64(&["event", "building"], boundary)?;
    Ok(DiyLevelOutcome {
        event_building: boundary,
        changed,
    })
}
