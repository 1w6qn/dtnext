use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::retro::archive_open;
use dtnext_rules_core::tables::{RETRO_ACT_LIST, RETRO_TABLE};
use crate::mainss;

pub(super) fn seed_standard_access(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    open_retro_blocks(state, package, now)?;
    crate::construction::sync_operators(state, package, now)
}

fn open_retro_blocks(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    let mut ids = package
        .keys(RETRO_TABLE, RETRO_ACT_LIST)
        .unwrap_or_default();
    ids.sort_unstable();
    for id in ids {
        let row = some_or!(package.retro_activity(&id), continue);
        let kind = row.enum_name("Type", "enum__Torappu_RetroType");
        if !matches!(kind, Some("SIDESTORY" | "BRANCHLINE"))
            || !archive_open(package, &id, now)
            || mainss::is_permanent_block(package, &id)
        {
            continue;
        }
        state.set_i64(&["retro", "block", &id, "locked"], 0)?;
        state.set_i64(&["retro", "block", &id, "open"], 1)?;
    }
    Ok(())
}
