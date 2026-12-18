//! 纯剧情活动及 2021 年复刻入口的大厅状态。

use dtnext_data::{Package, Record};
use dtnext_rules_core::activity::{april_fool::RAP_ACTIVITY, window::ActivityPeriod};
use dtnext_state::PlayerState;
use serde_json::Value;

use super::{activity_row_type, ROOT_CLASS, TABLE};
use crate::RuleError;

const KIND: &str = "AVG_ONLY";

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
        if ActivityPeriod::Play.contains_with_positive_start(row, now) {
            state.get(&["activity", kind, id, "isOpen"]) != Some(Value::Bool(true))
        } else {
            state.contains(&["activity", kind, id])
        }
    })
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    for (kind, id, row) in activities(package) {
        if ActivityPeriod::Play.contains_with_positive_start(row, now) {
            state.set_value(&["activity", kind, id, "isOpen"], Value::Bool(true))?;
        } else {
            state.remove_value_with_delta(&["activity", kind, id])?;
        }
    }
    Ok(())
}
