//! 黑流树海局外难度、分队资格与结局勋章记录。
use super::super::*;
use crate::char_ops::{CHARACTER_TABLE, CHARS_CONTAINER};
use std::collections::BTreeMap;
use std::sync::{Arc, Weak};
use dtnext_state::{ObjectStamp, PartitionStamp};

const THEME: &str = "rogue_6";
const OUTER: &[&str] = &["rlv2", "outer", THEME];
pub(crate) const FAILURE_SUPPORT: &str = "rogue_6_legacy_10";

/// 通关与编目条件只依赖历史和投资记录，不展开整份收藏品。
pub(super) fn saved_records(state: &mut PlayerState) -> Value {
    let mut outer = Value::Null;
    outer["record"] = state.get(&["rlv2", "outer", THEME, "record"]).unwrap_or_default();
    outer["bank"] = state.get(&["rlv2", "outer", THEME, "bank"]).unwrap_or_default();
    outer
}

fn opened(detail: &Record<'_>, enroll: Option<&str>, now: i64) -> bool {
    enroll.filter(|id| !id.is_empty()).is_none_or(|id| {
        scrap::row(detail, "Enrolls", id)
            .and_then(|row| row.i64("EnrollTime"))
            .is_some_and(|start| now >= start)
    })
}

fn normal_grades<'a>(detail: &Record<'a>) -> impl Iterator<Item = (i64, Record<'a>)> {
    detail.list("Difficulties").into_iter().flat_map(|list| {
        (0..list.len()).filter_map(move |i| {
            let row = list.table(i)?;
            (row.i64("ModeDifficulty") == Some(mode_id("NORMAL")))
                .then(|| (row.i64("Grade").unwrap_or(0), row))
        })
    })
}

fn highest_clear(outer: &Value) -> Option<i64> {
    let medals = outer
        .pointer("/record/bandGrade")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|bands| bands.values())
        .filter_map(Value::as_object)
        .flat_map(|grades| grades.iter())
        .filter(|(ending, _)| ending.starts_with("ro6_ending_"))
        .filter_map(|(_, grade)| grade.as_i64().filter(|grade| *grade >= 0))
        .max();
    let history = outer["record"]["history"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| row["result"].as_i64() == Some(1) && row["mode"].as_str() == Some("NORMAL"))
        .filter_map(|row| row["modeGrade"].as_i64().filter(|grade| *grade >= 0))
        .max();
    medals.into_iter().chain(history).max()
}

pub(in crate::rlv2) fn check_entry(
    state: &mut PlayerState,
    detail: &Record<'_>,
    grade: i64,
    now: i64,
) -> Result<(), RuleError> {
    let outer = saved_records(state);
    let unlocked = grade == 0
        || highest_clear(&outer).is_some_and(|cleared| grade <= cleared.saturating_add(1))
        || state.get_i64(&["rlv2", "outer", THEME, "collect", "modeGrade", "NORMAL", &grade.to_string(), "state"])
            .is_some_and(|s| s > 0);
    if !normal_grades(detail)
        .any(|(id, row)| id == grade && opened(detail, row.str("EnrollId"), now))
    {
        return Err(RuleError::bad_request("该保密等级尚未开放"));
    }
    if !unlocked {
        return Err(RuleError::bad_request("请先通关上一级保密等级"));
    }
    Ok(())
}

fn sync_grades(outer: &mut Value, detail: &Record<'_>, now: i64) {
    let clear = highest_clear(outer);
    let mode = &mut outer["collect"]["modeGrade"]["NORMAL"];
    for (grade, row) in normal_grades(detail) {
        let entry = &mut mode[grade.to_string()];
        if !opened(detail, row.str("EnrollId"), now) {
            continue;
        }
        let before = entry["state"].as_i64().unwrap_or(0);
        let unlocked = grade == 0 || clear.is_some_and(|max| grade <= max.saturating_add(1));
        let status = if clear.is_some_and(|max| grade <= max) {
            2
        } else {
            before.max(i64::from(unlocked))
        };
        if entry.is_null() || status != before {
            *entry = json!({"state":status});
        }
    }
}

fn unlocked_band(outer: &Value, id: &str) -> bool {
    outer["collect"]["band"][id]["state"].as_i64().unwrap_or(0) > 0
}

pub(in crate::rlv2) fn conditional_band(id: &str) -> bool {
    matches!(
        id,
        "rogue_6_band_8"
            | "rogue_6_band_9"
            | "rogue_6_band_10"
            | "rogue_6_band_11"
            | "rogue_6_band_12"
            | "rogue_6_band_13"
            | "rogue_6_band_23"
            | "rogue_6_band_24"
    )
}

const CLEARS: &[&str] = &["rlv2", "progress", THEME, "endings"];

#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct EndingClear {
    pub(crate) count: i64,
    pub(crate) grade: i64,
    last: i64,
}

pub(crate) fn ending_clears(
    state: &mut PlayerState,
    outer: &Value,
    mode: &str,
) -> BTreeMap<String, EndingClear> {
    let mut clears: BTreeMap<String, EndingClear> =
        crate::ext::ext_get(state, &[CLEARS, &[mode]].concat())
            .and_then(|rows| serde_json::from_value(rows).ok())
            .unwrap_or_default();
    if mode == "NORMAL" {
        // 分队记录是持久的通关事实，也覆盖导入账号。
        let mut counts = BTreeMap::<String, i64>::new();
        for (band, entries) in outer["record"]["bandCnt"].as_object().into_iter().flatten() {
            for (id, n) in entries.as_object().into_iter().flatten() {
                if !id.starts_with("ro6_ending_") {
                    continue;
                }
                let total = counts.entry(id.clone()).or_default();
                *total = total.saturating_add(n.as_i64().unwrap_or(0).max(0));
                let row = clears.entry(id.clone()).or_default();
                row.grade = row
                    .grade
                    .max(outer["record"]["bandGrade"][band][id].as_i64().unwrap_or(0));
            }
        }
        for (id, count) in counts {
            let row = clears.entry(id).or_default();
            row.count = row.count.max(count);
        }
    }
    for entry in outer["record"]["history"].as_array().into_iter().flatten() {
        if entry["result"].as_i64() != Some(1) || entry["mode"].as_str() != Some(mode) {
            continue;
        }
        if let Some(id) = entry["ending"]
            .as_str()
            .filter(|id| id.starts_with("ro6_ending_"))
        {
            let row = clears.entry(id.to_owned()).or_default();
            row.count = row.count.max(1);
            row.grade = row.grade.max(entry["modeGrade"].as_i64().unwrap_or(0));
            row.last = row.last.max(entry["endTs"].as_i64().unwrap_or(0));
        }
    }
    clears.retain(|_, row| row.count > 0);
    clears
}

pub(in crate::rlv2) fn has_clear(state: &mut PlayerState, mode: &str, ending: &str) -> bool {
    let outer = saved_records(state);
    ending_clears(state, &outer, mode).contains_key(ending)
}

pub(in crate::rlv2) fn has_clear_since(state: &mut PlayerState, release: i64) -> bool {
    let outer = saved_records(state);
    completed_since(&ending_clears(state, &outer, "NORMAL"), release)
}

pub(super) fn completed_since(endings: &BTreeMap<String, EndingClear>, release: i64) -> bool {
    endings
        .values()
        .any(|row| row.last >= release)
}

fn open_clear_bands(
    outer: &mut Value, detail: &Record<'_>, now: i64, endings: &BTreeMap<String, EndingClear>,
) {
    let release =
        scrap::row(detail, "Enrolls", "rogue_6_enroll_1").and_then(|row| row.i64("EnrollTime"));
    if release.is_some_and(|release| now >= release && completed_since(endings, release)) {
        for id in ["rogue_6_band_23", "rogue_6_band_24"] {
            if !unlocked_band(outer, id) {
                outer["collect"]["band"][id] = json!({"state":1,"progress":null});
            }
        }
    }
}

fn sync_grid_zone_ids(state: &mut PlayerState) -> Result<(), RuleError> {
    if state.get_str(&["rlv2", "current", "game", "theme"]).as_deref() != Some(THEME) {
        return Ok(());
    }
    let path = ["rlv2", "current", "module", "gridZone", "zones"];
    let zones = state.get(&path).unwrap_or(Value::Null);
    let map = state.get(&["rlv2", "current", "map", "zones"]).unwrap_or(Value::Null);
    for (index, zone) in map.as_object().into_iter().flatten() {
        let Some(id) = zone["id"].as_str() else { continue };
        let old = format!("zone_{index}");
        if id != old {
            if let Some(grid) = zones.get(&old) {
                if zones.get(id).is_none() {
                    state.set_value(&[&path[..], &[id]].concat(), grid.clone())?;
                }
                state.remove_value_with_delta(&[&path[..], &[&old]].concat())?;
            }
        }
    }
    Ok(())
}

pub struct CheckedBlackstream {
    package: Weak<Package>,
    rlv2: PartitionStamp,
    troop: PartitionStamp,
    progress: Option<ObjectStamp>,
    checked_at: i64,
    next_enroll: Option<i64>,
}

pub(crate) fn sync_cached(
    state: &mut PlayerState,
    pkg: &Arc<Package>,
    now: i64,
    checked: &mut Option<Arc<CheckedBlackstream>>,
) -> Result<(), RuleError> {
    let progress = state.object_stamp(&["dnExt", "rlv2"]);
    if let Some(last) = checked.as_ref() {
        if last.package.as_ptr() == Arc::as_ptr(pkg)
            && now >= last.checked_at
            && last.next_enroll.is_none_or(|start| now < start)
            && state.partition_stamp("rlv2").is_some_and(|stamp| last.rlv2.matches(&stamp))
            && state.partition_stamp("troop").is_some_and(|stamp| last.troop.matches(&stamp))
            && match (&last.progress, &progress) {
                (Some(a), Some(b)) => a.matches(b),
                (None, None) => true,
                _ => false,
            }
        {
            return Ok(());
        }
    }
    let version = state.version();
    sync(state, pkg, now)?;
    if state.version() != version || state.object_len(OUTER).is_none() {
        return Ok(());
    }
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME) else {
        return Ok(());
    };
    if pkg.record(RLV2_TABLE, "Topics", THEME)
        .and_then(|topic| topic.i64("StartTime"))
        .is_some_and(|start| now >= start)
    {
        if let (Some(rlv2), Some(troop)) = (state.partition_stamp("rlv2"), state.partition_stamp("troop")) {
            let next_enroll = dtnext_data::record::key_values(detail.list("Enrolls"))
                .filter_map(|(_, row)| row.i64("EnrollTime"))
                .filter(|&start| start > now)
                .min();
            *checked = Some(Arc::new(CheckedBlackstream {
                package: Arc::downgrade(pkg), rlv2, troop, progress, checked_at: now, next_enroll,
            }));
        }
    }
    Ok(())
}

pub(in crate::rlv2) fn sync(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<(), RuleError> {
    sync_grid_zone_ids(state)?;
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME) else {
        return Ok(());
    };
    let Some(start) = pkg
        .record(RLV2_TABLE, "Topics", THEME)
        .and_then(|topic| topic.i64("StartTime"))
    else {
        return Ok(());
    };
    if now < start {
        return Ok(());
    }
    if state.object_len(OUTER).is_none() {
        let Some(init) = find_init_row(&detail, "NORMAL", 0, None) else {
            return Ok(());
        };
        ensure_outer_theme(state, pkg, THEME, &detail, &init)?;
    }
    let mut outer = saved_records(state);
    for field in ["modeGrade", "mode", "band"] {
        if let Some(value) = state.get(&["rlv2", "outer", THEME, "collect", field]) {
            outer["collect"][field] = value;
        }
    }
    let grades = outer["collect"]["modeGrade"].clone();
    let bands = outer["collect"]["band"].clone();
    if super::opening::practitioner_unlocked(state, &outer) {
        super::opening::unlock_practitioner(&mut outer);
    }
    if !unlocked_band(&outer, "rogue_6_band_22")
        && training_effects::account_band(state, pkg, THEME, "rogue_6_band_3").is_some()
    {
        outer["collect"]["band"]["rogue_6_band_22"] = json!({"state":1,"progress":null});
    }
    sync_grades(&mut outer, &detail, now);
    let endings = ending_clears(state, &outer, "NORMAL");
    open_clear_bands(&mut outer, &detail, now, &endings);
    if outer["collect"]["modeGrade"] != grades || outer["collect"]["band"] != bands {
        // 保留 collect 的增量粒度及未参与计算的字段。
        let path = ["rlv2", "outer", THEME, "collect"];
        let mut collect = state.get(&path).unwrap_or_default();
        for field in ["modeGrade", "band"] {
            if let Some(value) = outer["collect"].get_mut(field) {
                collect[field] = value.take();
            }
        }
        state.set_value(&path, collect)?;
    }
    if let Some(archive) = super::relic_archive::Archive::load(pkg, now) {
        archive.sync_outer(state, &outer, &endings, now)?;
    }
    Ok(())
}

fn unlock_professions(pkg: &Package, outer: &mut Value, current: &Value) {
    let mut counts = [0_i64; 8];
    let mut seen = std::collections::BTreeSet::new();
    for ch in current["troop"]["chars"]
        .as_object()
        .into_iter()
        .flat_map(|chars| chars.values())
    {
        if ch["type"].as_str() == Some(super::super::mercenary::STATE)
            || ch["type"].as_str() == Some("MONTHLY")
        {
            continue;
        }
        let Some(id) = ch["charId"].as_str().filter(|id| seen.insert(*id)) else {
            continue;
        };
        let Some(profession) = pkg
            .record(CHARACTER_TABLE, CHARS_CONTAINER, id)
            .and_then(|row| row.i64("Profession"))
        else {
            continue;
        };
        if let Some(index) = [1, 2, 4, 8, 16, 32, 64, 512]
            .into_iter()
            .position(|category| profession == category)
        {
            counts[index] += 1;
        }
    }
    // ProfessionCategory: warrior, sniper, tank, medic, support, caster, special, pioneer.
    for (id, mask, goal) in [
        ("rogue_6_band_8", 0b1000_0001, 5),
        ("rogue_6_band_9", 0b0001_0100, 5),
        ("rogue_6_band_10", 0b0000_1010, 5),
        ("rogue_6_band_11", 0b0110_0000, 5),
        ("rogue_6_band_12", 0b0011_1010, 4),
        ("rogue_6_band_13", 0b1100_0101, 4),
    ] {
        let value = counts
            .iter()
            .enumerate()
            .filter(|(index, _)| mask & (1 << index) != 0)
            .map(|(_, count)| count)
            .sum::<i64>();
        if !unlocked_band(outer, id) {
            let value = value
                .max(
                    outer["collect"]["band"][id]["progress"][0]
                        .as_i64()
                        .unwrap_or(0),
                )
                .min(goal);
            outer["collect"]["band"][id] =
                json!({"state": i64::from(value >= goal), "progress":[value, goal]});
        }
    }
}

pub(crate) fn settle(
    state: &mut PlayerState,
    pkg: &Package,
    outer: &mut Value,
    current: &Value,
    brief: &Value,
    success: bool,
    now: i64,
) -> Result<(), RuleError> {
    let Some(mode @ ("NORMAL" | "MONTH_TEAM")) = brief["mode"].as_str() else {
        return Ok(());
    };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME) else {
        return Ok(());
    };
    let grade = brief["modeGrade"].as_i64().unwrap_or(0);
    let band = brief["band"].as_str().unwrap_or_default();
    let ending = brief["ending"].as_str().unwrap_or_default();
    if success {
        if scrap::row(&detail, "Endings", ending).is_none() {
            return Err(RuleError::internal("黑流树海结算缺少有效结局"));
        }
        let mut clears = ending_clears(state, outer, mode);
        let row = clears.entry(ending.to_owned()).or_default();
        row.count = row.count.saturating_add(1);
        row.grade = row.grade.max(grade);
        row.last = row.last.max(brief["endTs"].as_i64().unwrap_or(now));
        crate::ext::ext_set(state, &[CLEARS, &[mode]].concat(), json!(clears))?;
        let count = ["NORMAL", "MONTH_TEAM"]
            .into_iter()
            .filter_map(|mode| {
                ending_clears(state, outer, mode)
                    .get(ending)
                    .map(|row| row.count)
            })
            .fold(0_i64, i64::saturating_add);
        project_ending_archive(outer, &detail, ending, count, now);
    }
    if mode != "NORMAL" {
        return Ok(());
    }
    if let Some(Value::Object(stages)) = crate::ext::ext_get(state, &["rlv2", "run", "wonStages"]) {
        for (stage, count) in stages {
            let slot = &mut outer["record"]["stageCnt"][stage];
            *slot = json!(
                slot.as_i64()
                    .unwrap_or(0)
                    .saturating_add(count.as_i64().unwrap_or(0))
            );
        }
    }
    if success && !ending.is_empty() && !band.is_empty() {
        let root = band_ref_rows(&detail)
            .into_iter()
            .find(|(id, _)| id == band)
            .map(|(_, row)| row.normal_band_id)
            .filter(|id| !id.is_empty())
            .unwrap_or_else(|| band.to_owned());
        let slot = &mut outer["record"]["bandCnt"][&root][ending];
        *slot = json!(slot.as_i64().unwrap_or(0).saturating_add(1));
        let slot = &mut outer["record"]["bandGrade"][&root][ending];
        *slot = json!(slot.as_i64().unwrap_or(grade).max(grade));
        unlock_professions(pkg, outer, current);
    }
    if let Some(used) = outer.pointer_mut(&format!("/collect/modeGrade/NORMAL/{grade}/state")) {
        if used.as_i64().is_some_and(|state| state > 0) {
            *used = json!(2);
        }
    }
    let history = &mut outer["record"]["history"];
    if !history.is_array() {
        *history = json!([]);
    }
    if let Some(rows) = history.as_array_mut() {
        rows.push(json!({
            "seed":brief["seed"], "bandId":band,
            "mode":"NORMAL", "modeGrade":grade, "ending":ending,
            "failEnding":brief["failEnding"].as_str().unwrap_or_default(),
            "result":i64::from(success), "endTs":brief["endTs"]
        }));
        let excess = rows.len().saturating_sub(100);
        rows.drain(..excess);
    }
    sync_grades(outer, &detail, now);
    let endings = ending_clears(state, outer, "NORMAL");
    open_clear_bands(outer, &detail, now, &endings);
    Ok(())
}

fn project_ending_archive(
    outer: &mut Value,
    detail: &Record<'_>,
    ending: &str,
    count: i64,
    now: i64,
) {
    let books = detail
        .table("ArchiveComp")
        .and_then(|row| row.table("Endbook"))
        .and_then(|row| row.list("Endbook"));
    let Some(books) = books else { return };
    let Some(book) = (0..books.len())
        .filter_map(|i| books.table(i)?.table("Value"))
        .find(|book| book.str("EndingId") == Some(ending))
    else {
        return;
    };
    if let Some(cg) = book.str("CgId").filter(|id| !id.is_empty()) {
        let row = &mut outer["collect"]["pic"][cg];
        if row.as_i64().unwrap_or(0) < 1 {
            *row = json!(1);
        }
    }
    let Some(items) = book.list("ClientEndbookItemDatas") else {
        return;
    };
    for item in items.records() {
        // 只有明确为重复见证结局的条目能从结算计数推进。
        if item.i64("SortId") != Some(3) || !opened(detail, item.str("EnrollId"), now) {
            continue;
        }
        if let Some(id) = item.str("EndBookId") {
            let row = &mut outer["collect"]["endBook"][id];
            if row["state"].as_i64() != Some(2) {
                *row = endbook::repeated_ending_progress(count);
            }
        }
    }
}
