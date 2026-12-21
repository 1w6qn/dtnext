use dtnext_rules_core::prelude::*;
use super::{activity_medals, entry_done, finish_event_medals, medal_defs, saved_progress, write_event_progress};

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

    let defs = medal_defs(package, now);
    let mut finished = Vec::new();
    for def in defs.iter().filter(|def| battle.includes(def)) {
        let id = def.id.as_str();
        if entry_done(state, id) {
            continue;
        }
        let previous = saved_progress(state, id);
        let (progress, target) = some_or!(battle.progress(state, def, previous), continue);
        let progress = progress.min(target);
        if target <= 0 || progress <= previous {
            continue;
        }
        write_event_progress(state, now, id, Some((progress, target)), progress == target, &mut finished)?;
    }
    finish_event_medals(state, &defs, now, &mut finished)?;
    Ok(finished)
}
