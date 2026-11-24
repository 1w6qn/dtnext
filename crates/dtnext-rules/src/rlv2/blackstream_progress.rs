//! 黑流树海局外难度、分队资格与结局勋章记录。
use super::*;
use crate::char_ops::{CHARACTER_TABLE, CHARS_CONTAINER};

const THEME: &str = "rogue_6";
const OUTER: &[&str] = &["rlv2", "outer", THEME];
pub(crate) const FAILURE_SUPPORT: &str = "rogue_6_legacy_10";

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
                .then(|| row.i64("Grade").map(|grade| (grade, row)))
                .flatten()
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

pub(super) fn check_entry(
    state: &mut PlayerState,
    detail: &Record<'_>,
    grade: i64,
    now: i64,
) -> Result<(), RuleError> {
    let outer = state.get(OUTER).unwrap_or(Value::Null);
    let unlocked = grade == 0
        || highest_clear(&outer).is_some_and(|cleared| grade <= cleared.saturating_add(1))
        || outer["collect"]["modeGrade"]["NORMAL"][grade.to_string()]["state"]
            .as_i64()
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

pub(super) fn conditional_band(id: &str) -> bool {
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

fn open_clear_bands(outer: &mut Value, detail: &Record<'_>, now: i64) {
    let release =
        scrap::row(detail, "Enrolls", "rogue_6_enroll_1").and_then(|row| row.i64("EnrollTime"));
    if release.is_some_and(|release| {
        now >= release
            && outer["record"]["history"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|row| {
                    row["result"].as_i64() == Some(1)
                        && row["mode"].as_str() == Some("NORMAL")
                        && row["endTs"].as_i64().is_some_and(|ended| ended >= release)
                })
    }) {
        for id in ["rogue_6_band_23", "rogue_6_band_24"] {
            if !unlocked_band(outer, id) {
                outer["collect"]["band"][id] = json!({"state":1,"progress":null});
            }
        }
    }
}

pub(crate) fn sync(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<(), RuleError> {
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
    if state.get(OUTER).is_none_or(|outer| !outer.is_object()) {
        let Some(init) = find_init_row(&detail, "NORMAL", 0, None) else {
            return Ok(());
        };
        ensure_outer_theme(state, pkg, THEME, &detail, &init)?;
    }
    let Some(mut outer) = state.get(OUTER) else {
        return Ok(());
    };
    let before = outer["collect"].clone();
    if !outer["collect"]["modeGrade"]["MONTH_TEAM"]["0"].is_object()
        && (outer["record"]["stageCnt"]
            .as_object()
            .is_some_and(|stages| !stages.is_empty())
            || outer["buff"]["score"]
                .as_i64()
                .is_some_and(|score| score > 0))
    {
        outer["collect"]["modeGrade"]["MONTH_TEAM"]["0"] = json!({"state":1});
    }
    if training_effects::account_band(state, pkg, THEME, "rogue_6_band_3").is_some()
        && !unlocked_band(&outer, "rogue_6_band_22")
    {
        outer["collect"]["band"]["rogue_6_band_22"] = json!({"state":1,"progress":null});
    }
    sync_grades(&mut outer, &detail, now);
    open_clear_bands(&mut outer, &detail, now);
    if outer["collect"] != before {
        state.set_value(
            &["rlv2", "outer", THEME, "collect"],
            outer["collect"].take(),
        )?;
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
        if ch["type"].as_str() == Some(super::mercenary::STATE)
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
) {
    if brief["mode"].as_str() != Some("NORMAL") {
        return;
    }
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME) else {
        return;
    };
    let grade = brief["modeGrade"].as_i64().unwrap_or(0);
    let band = brief["band"].as_str().unwrap_or_default();
    let ending = brief["ending"].as_str().unwrap_or_default();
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
        outer["collect"]["endBook"][ending] = json!({"state":2,"progress":null});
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
            "seed":current["game"]["seed"].as_str().unwrap_or_default(), "bandId":band,
            "mode":"NORMAL", "modeGrade":grade, "ending":ending,
            "failEnding":brief["failEnding"].as_str().unwrap_or_default(),
            "result":i64::from(success), "endTs":now
        }));
        let excess = rows.len().saturating_sub(100);
        rows.drain(..excess);
    }
    sync_grades(outer, &detail, now);
    open_clear_bands(outer, &detail, now);
}
