use dtnext_rules_core::prelude::*;
use std::collections::BTreeMap;

use super::{
    empty_shop, ensure_obj_child, json_i64, json_str, main_map, progress, unlocked, CrisisTables,
    MapKind, Schedule, CRISIS_V2_STATE_READY, ROOT, RUNE_LOCKED, RUNE_UNLOCKED,
};

#[derive(Clone, Copy)]
pub(super) struct SeasonStatus<'a> {
    current: &'a str,
    next_refresh: i64,
}

impl<'a> SeasonStatus<'a> {
    fn at(state: &mut PlayerState, tables: &'a CrisisTables, now: i64) -> Self {
        let Some(info) = tables.v2_info().filter(|_| unlocked(state)) else {
            return Self {
                current: "",
                next_refresh: -1,
            };
        };
        let schedule = &tables.v2_schedule;
        let current = if schedule.shop_open(now) {
            json_str(info, "seasonId")
        } else {
            ""
        };
        Self {
            current,
            next_refresh: schedule.next_refresh(now),
        }
    }
}

pub fn v2_needs_refresh(state: &mut PlayerState, tables: &CrisisTables, now: i64) -> bool {
    let status = SeasonStatus::at(state, tables, now);
    state.get_str(&[ROOT, "current"]).as_deref() != Some(status.current)
        || state.get_i64(&[ROOT, "nst"]) != Some(status.next_refresh)
        || (!status.current.is_empty() && !state.contains(&[ROOT, "seasons", status.current]))
}

pub fn v2_refresh(state: &mut PlayerState, tables: &CrisisTables, now: i64) -> RuleResult {
    refresh_current(state, tables, now).map(drop)
}

pub(super) fn refresh_current(
    state: &mut PlayerState,
    tables: &CrisisTables,
    now: i64,
) -> RuleResult<Option<Value>> {
    let status = SeasonStatus::at(state, tables, now);
    prepare_root(state, Some(status))?;
    let Some(info) = tables.v2_info().filter(|_| !status.current.is_empty()) else {
        return Ok(None);
    };
    let mut season = season_progress(state, status.current);
    for (map_id, stage) in info["mapStageDataMap"].object_entries() {
        if MapKind::from_stage(stage) == Some(MapKind::Temporary) {
            MapKind::Temporary.record_mut(&mut season, map_id);
        }
    }
    if let Some(map) = main_map(info) {
        refresh_runes(
            &mut season,
            &info["mapDetailDataMap"],
            map,
            &tables.v2_schedule,
            now,
        );
    }
    progress::write(state, &[ROOT, "seasons", status.current], &season)?;
    Ok(Some(season))
}

pub(super) fn prepare_root(
    state: &mut PlayerState,
    status: Option<SeasonStatus<'_>>,
) -> RuleResult {
    if let Some(status) = status {
        progress::write(state, &[ROOT, "current"], json!(status.current))?;
    } else {
        progress::seed(state, &[ROOT, "current"], || json!(""))?;
    }
    if state.remove_value_with_delta(&[ROOT, "currentSeason"])? {
        state.mark_partition_whole(ROOT);
    }
    progress::seed(state, &[ROOT, "seasons"], || json!({}))?;
    progress::seed(state, &[ROOT, "shop"], empty_shop)?;
    // 官服初值都是 -1（无「上次新纪录」「下次刷新」）。
    progress::seed(state, &[ROOT, "newRecordTs"], || json!(-1))?;
    if let Some(status) = status {
        progress::write(state, &[ROOT, "nst"], json!(status.next_refresh))?;
    } else {
        progress::seed(state, &[ROOT, "nst"], || json!(-1))?;
    }
    Ok(())
}

pub(super) fn season_progress(state: &mut PlayerState, season_id: &str) -> Value {
    let mut season = state
        .get(&[ROOT, "seasons", season_id])
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    let map = season.as_object_mut().expect("season");
    map.entry("permanent").or_insert_with(|| json!({}));
    map.entry("temporary").or_insert_with(|| json!({}));
    map.entry("social")
        .or_insert_with(|| json!({ "assistCnt": 0, "maxPnt": "0", "chars": [] }));
    let perm = ensure_obj_child(&mut season, "permanent");
    let pm = perm.as_object_mut().expect("permanent");
    pm.entry("state").or_insert_with(|| json!(false));
    for field in ["scoreTotal", "scoreSingle"] {
        pm.entry(field).or_insert_with(|| Value::from(vec![0; 6]));
    }
    pm.entry("comment").or_insert_with(|| json!([]));
    for field in ["rune", "exRunes", "runePack", "challenge", "reward"] {
        pm.entry(field).or_insert_with(|| json!({}));
    }
    season
}

impl MapKind {
    pub(super) fn record_mut<'a>(self, season: &'a mut Value, map_id: &str) -> &'a mut Value {
        if self == Self::Permanent {
            return ensure_obj_child(season, "permanent");
        }
        let map = ensure_obj_child(ensure_obj_child(season, "temporary"), map_id);
        let fields = map.as_object_mut().expect("temporary map");
        fields.entry("state").or_insert_with(|| json!(false));
        fields.entry("scoreTotal").or_insert_with(|| json!([]));
        fields.entry("rune").or_insert_with(|| json!({}));
        fields.entry("challenge").or_insert_with(|| json!({}));
        map
    }
}

pub(super) fn refresh_runes(
    season: &mut Value,
    details: &Value,
    map_id: &str,
    schedule: &Schedule,
    now: i64,
) {
    for (slot, entry) in details[map_id]["dailyRuneUnlcokDataMap"].object_entries() {
        let rotation = json_str(entry, "mapAttachOn");
        let targets = &details[rotation]["challengeNodeDataMap"];
        let challenges = &season["temporary"][rotation]["challenge"];
        let complete = targets.as_object().is_some_and(|targets| {
            !targets.is_empty()
                && targets
                    .keys()
                    .all(|id| json_i64(challenges, id) >= CRISIS_V2_STATE_READY)
        });
        let unlock = if complete && schedule.shift_time(json_i64(entry, "startTs")) <= now {
            RUNE_UNLOCKED
        } else {
            RUNE_LOCKED
        };
        let current = season["permanent"]["exRunes"][slot].i64_or_zero();
        ensure_obj_child(&mut season["permanent"], "exRunes")[slot] = json!(current.max(unlock));
    }
}

pub struct V2RuneUnlock<'a> {
    pub season_id: &'a str,
    pub permanent_map: &'a str,
    pub temporary_map: &'a str,
    pub slots: Vec<String>,
}

pub fn v2_extra_rune_unlocks<'a>(
    state: &mut PlayerState,
    tables: &'a CrisisTables,
) -> Vec<V2RuneUnlock<'a>> {
    let Some(info) = tables.v2_info() else {
        return Vec::new();
    };
    let season_id = json_str(info, "seasonId");
    let Some(permanent_map) = main_map(info) else {
        return Vec::new();
    };
    if state.get_str(&[ROOT, "current"]).as_deref() != Some(season_id) {
        return Vec::new();
    }
    let Some(actual) = state.object_row(&[ROOT, "seasons", season_id, "permanent", "exRunes"])
    else {
        return Vec::new();
    };
    let mut groups = BTreeMap::<&str, Vec<String>>::new();
    let extra = &info["mapDetailDataMap"][permanent_map]["dailyRuneUnlcokDataMap"];
    for (slot, row) in extra.object_entries() {
        let temporary = json_str(row, "mapAttachOn");
        if !temporary.is_empty() && actual.get_i64_or_zero(slot) >= RUNE_UNLOCKED {
            groups.entry(temporary).or_default().push(slot.clone());
        }
    }
    groups
        .into_iter()
        .map(|(temporary_map, slots)| V2RuneUnlock {
            season_id,
            permanent_map,
            temporary_map,
            slots,
        })
        .collect()
}
