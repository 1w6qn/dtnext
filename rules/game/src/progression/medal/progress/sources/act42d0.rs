use dtnext_rules_core::prelude::*;
use super::super::{activity_medals, saved_progress, settle_activity_progress};

/// 更新勋章前，战斗结算已写回区域和创伤干预状态。
pub(crate) fn settle_act42d0_medals(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    battle: activity_medals::Act42D0Battle<'_>,
) -> RuleResult<Vec<String>> {
    if !dtnext_rules_core::activity::window::event_open(package, battle.activity_id, now) {
        return Ok(Vec::new());
    }

    settle_activity_progress(state, package, now, battle.activity_id, |state, def| {
        let previous = saved_progress(state, &def.id);
        let (progress, target) = battle.progress(state, def, previous)?;
        (progress > previous).then_some((progress, target))
    })
}
