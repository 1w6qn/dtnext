use dtnext_data::Package;
use dtnext_rules_core::mission::{param_at, MissionDef};

pub(crate) fn stage_matches(package: &Package, meta: &MissionDef, stage_id: &str, now: i64) -> bool {
    let stages = param_at(meta, 1);
    if stages.split('^').any(|id| id == stage_id) { return true; }
    let available = if super::active_id(package, now) == Some(super::ORIGINAL) {
        super::battle::original_open(stage_id, now)
    } else {
        package.stage_valid_info(stage_id).is_some_and(|row| {
            row.i64("StartTs").is_some_and(|ts| ts <= now)
                && row.i64("EndTs").is_some_and(|ts| ts <= 0 || now <= ts)
        })
    };
    available && stages.split('^').any(|base| {
        package.stage(base).is_some_and(|row| {
            row.nonempty_str("HardStagedId") == Some(stage_id)
        })
    })
}
