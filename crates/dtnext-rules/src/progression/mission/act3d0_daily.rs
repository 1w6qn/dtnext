use super::{param_at, MissionDef};
pub(super) use dtnext_rules_core::mission::act3d0_daily::*;

pub(super) fn stage_matches(meta: &MissionDef, stage_id: &str, now: i64) -> bool {
    let stages = param_at(meta, 1);
    stages.split('^').any(|id| id == stage_id)
        || (now >= crate::act3d0::battle::ORIGINAL_EX_OPEN
            && stage_id.strip_suffix("#f#").is_some_and(|base| {
                base.starts_with("a003_ex") && stages.split('^').any(|id| id == base)
            }))
}
