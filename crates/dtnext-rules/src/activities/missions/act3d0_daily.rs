use dtnext_data::Package;
use dtnext_rules_core::mission::{param_at, MissionDef};
use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE, STAGE_VALID_INFO_CONTAINER};

pub(crate) fn stage_matches(package: &Package, meta: &MissionDef, stage_id: &str, now: i64) -> bool {
    let stages = param_at(meta, 1);
    if stages.split('^').any(|id| id == stage_id) { return true; }
    let available = package.record(STAGE_TABLE, STAGE_VALID_INFO_CONTAINER, stage_id).is_some_and(|row| {
        row.i64("StartTs").is_some_and(|ts| ts <= now)
            && row.i64("EndTs").is_some_and(|ts| ts <= 0 || now <= ts)
    });
    available && stages.split('^').any(|base| {
        package.record(STAGE_TABLE, STAGES_CONTAINER, base).is_some_and(|row| {
            row.nonempty_str("HardStagedId") == Some(stage_id)
        })
    })
}
