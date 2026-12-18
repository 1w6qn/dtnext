//! 故事集的入口、关卡归属与作战窗口。

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;

use super::{stage_cleared, tables::first_detail, window::ActivityPeriod};
use crate::stage::{STAGE_TABLE, STAGE_VALID_INFO_CONTAINER};
use crate::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_ENUM, ACTIVITY_TABLE};

pub const TYPE: &str = "MINISTORY";
pub const MAIN_ENTRY: &str = "main_01-10";
pub const LEGACY_IDS: [&str; 3] = ["act4d0", "act6d5", "act7d5"];

pub fn entered(state: &mut PlayerState) -> bool {
    stage_cleared(state, MAIN_ENTRY)
}

pub fn modern_basic<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    let basic = package.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, id)?;
    (package.enum_name(ACTIVITY_ENUM, basic.i64("Type")?)? == TYPE).then_some(basic)
}

pub fn legacy_detail<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    if !LEGACY_IDS.contains(&id) {
        return None;
    }
    first_detail(package, "TypeAct4d0Data", id)
}

pub fn stage_activity(stage: &str) -> Option<&str> {
    let (id, _) = stage.split_once('_')?;
    id.starts_with("act").then_some(id)
}

fn legacy_stage(package: &Package, id: &str, stage: &str) -> bool {
    // 旧故事集的 StageInfo 只列普通关卡，突袭沿用普通关卡的归属。
    let normal = stage.strip_suffix("#f#").unwrap_or(stage);
    legacy_detail(package, id).is_some_and(|activity| {
        activity
            .records("StageInfo")
            .any(|row| row.str("StageId") == Some(normal))
    })
}

pub fn stage_belongs(package: &Package, stage: &str) -> bool {
    stage_activity(stage).is_some_and(|id| {
        modern_basic(package, id).is_some() || legacy_stage(package, id, stage)
    })
}

pub fn stage_gate(package: &Package, stage: &str, now: i64) -> Option<bool> {
    let id = stage_activity(stage)?;
    if legacy_stage(package, id, stage) {
        return Some(ActivityPeriod::Play.is_open_with_positive_start(package, id, now));
    }
    let basic = modern_basic(package, id)?;
    if !ActivityPeriod::Play.contains_with_positive_start(basic, now) {
        return Some(false);
    }
    let validity = package.record(STAGE_TABLE, STAGE_VALID_INFO_CONTAINER, stage);
    Some(validity.is_none_or(|window| {
        window.i64("StartTs").is_none_or(|start| now >= start)
            && window.i64("EndTs").is_none_or(|end| end <= 0 || now <= end)
    }))
}
