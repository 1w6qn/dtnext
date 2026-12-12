//! 纯剧情活动及 2021 年复刻入口的大厅状态。

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::Value;

use super::{activity_row_type, ROOT_CLASS, TABLE};
use crate::april_fool::{announcement_open, archive_open_since_2021, RAP_ACTIVITY};
use crate::RuleError;

const KIND: &str = "AVG_ONLY";
const CONVICTION_ACTIVITY: &str = "act8d2";

fn is_open(row: Record<'_>, now: i64) -> bool {
    row.i64("StartTime")
        .zip(row.i64("EndTime"))
        .is_some_and(|(start, end)| start > 0 && (start..=end).contains(&now))
}

struct StoryEntries(Vec<usize>);

fn activities(package: &Package) -> impl Iterator<Item = (&str, &str, Record<'_>)> {
    let rows = package
        .root_record(TABLE, ROOT_CLASS)
        .and_then(|root| root.list("BasicInfo"));
    let entries = package.cached_projection(|| {
        StoryEntries((0..rows.map_or(0, |rows| rows.len())).filter_map(|index| {
            let row = rows?.table(index)?.table("Value")?;
            let kind = activity_row_type(package, row)?;
            // 2021 年的大厅活动列表通过说唱之夜的入口接入断罪者回看。
            (kind == KIND || (kind == "TYPE_ACT17D7" && row.str("Id") == Some(RAP_ACTIVITY)))
                .then_some(index)
        }).collect())
    });
    (0..entries.0.len()).filter_map(move |i| {
        let row = rows?.table(entries.0[i])?.table("Value")?;
        Some((activity_row_type(package, row)?, row.str("Id")?, row))
    })
}

pub fn needs_refresh(state: &mut PlayerState, package: &Package, now: i64) -> bool {
    activities(package).any(|(kind, id, row)| {
        if is_open(row, now) {
            state.get(&["activity", kind, id, "isOpen"]) != Some(Value::Bool(true))
        } else {
            state.contains(&["activity", kind, id])
        }
    })
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    for (kind, id, row) in activities(package) {
        if is_open(row, now) {
            state.set_value(&["activity", kind, id, "isOpen"], Value::Bool(true))?;
        } else {
            state.remove_value_with_delta(&["activity", kind, id])?;
        }
    }
    Ok(())
}

pub(crate) fn can_finish_story(package: &Package, story: Record<'_>, now: i64) -> bool {
    let Some(trigger) = story.table("Trigger") else {
        return true;
    };
    let trigger_type = trigger
        .i64("Type")
        .and_then(|value| package.enum_name("enum__Torappu_StoryData_Trigger_TriggerType", value));
    if trigger_type != Some("ACTIVITY_ANNOUNCE") {
        return true;
    }
    let Some(id) = trigger.str("Key") else {
        return true;
    };
    let Some(row) = package.record(TABLE, "BasicInfo", id) else {
        return true;
    };
    match activity_row_type(package, row) {
        Some(KIND) => {
            is_open(row, now) || (id == CONVICTION_ACTIVITY && archive_open_since_2021(package, now))
        }
        Some("TYPE_ACT17D7") if id == RAP_ACTIVITY => archive_open_since_2021(package, now),
        Some("APRIL_FOOL") => announcement_open(package, id, now).unwrap_or(true),
        _ => true,
    }
}
