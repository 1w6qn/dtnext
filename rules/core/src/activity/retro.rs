use super::window::ActivityPeriod;
use crate::tables::RETRO_TABLE;
use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::Value;

pub fn archive_open(package: &Package, retro_id: &str, now: i64) -> bool {
    package
        .retro_activity(retro_id)
        .and_then(|row| row.i64("StartTime"))
        .is_some_and(|start| start > 0 && now >= start)
}

pub fn linked_archive<'a>(package: &'a Package, stage: &str) -> Option<&'a str> {
    let zone = package.retro_stage(stage)?.str("ZoneId")?;
    package.str(RETRO_TABLE, "ZoneToRetro", zone)
}

pub fn edition_play_end(package: &Package, id: &str, now: i64) -> Option<i64> {
    let ids = package.retro_activity(id)?.list("LinkedActId")?;
    (0..ids.len()).filter_map(|i| package.activity_info(ids.str(i)?))
        .filter_map(|row| ActivityPeriod::Play.positive_range(row))
        .find(|range| range.contains(&now))
        .map(|range| *range.end())
}

pub fn edition_playing(package: &Package, id: &str, now: i64) -> bool {
    edition_play_end(package, id, now).is_some()
}

// 插曲进入常驻后仍可复刻，复刻战斗期按限时版本结算。
pub fn stage_archive<'a>(package: &'a Package, stage: &str, now: i64) -> Option<&'a str> {
    let id = linked_archive(package, stage)?;
    let window = package.record(RETRO_TABLE, "StageValidInfo", stage)?;
    let start = window.i64("StartTs")?;
    let end = window.i64("EndTs")?;
    (start > 0 && now >= start && (end < 0 || now <= end)
        && archive_open(package, id, now) && !edition_playing(package, id, now))
        .then_some(id)
}

pub fn block_open(state: &mut PlayerState, id: &str) -> bool {
    // 已收录但尚未花费事相结晶的活动同时有 open=1、locked=1。
    flag(state, &["retro", "block", id, "open"])
        && state.get(&["retro", "block", id, "locked"])
            .is_some_and(|v| v == false || v == 0)
}

pub fn flag(state: &mut PlayerState, path: &[&str]) -> bool {
    match state.get(path) {
        Some(Value::Bool(value)) => value,
        Some(Value::Number(value)) => value.as_i64() == Some(1),
        _ => false,
    }
}
