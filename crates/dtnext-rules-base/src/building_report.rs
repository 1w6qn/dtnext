use std::collections::BTreeMap;

use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::RuleError;

/// 官服实测副手报告日内冻结。cur 只累计，跨过 04:00 后以结束日界为键写入 days。
const ASSIST_REPORT_CUR: [&str; 3] = ["building", "assistReport", "cur"];
const ASSIST_REPORT_DAYS: [&str; 3] = ["building", "assistReport", "days"];
const ASSIST_REPORT_DAY_SPAN: i64 = 4;
const DAY_SECONDS: i64 = 86_400;

fn report_day(key: &str) -> [&str; 4] {
    ["building", "assistReport", "days", key]
}

/// 跨多日只结算已有记录的游戏日，中间的空档不补报。
fn assist_report_advance(
    state: &mut PlayerState,
    now: i64,
    previous_roster: Option<&[(i64, f64)]>,
) -> Result<i64, RuleError> {
    let boundary = crate::reset::latest_game_day_start(now);
    let start = crate::ext::ext_get_i64(state, &["building", "assistReport", "cur", "dayStart"]);
    if let Some(start) = start.filter(|start| *start < boundary) {
        let current_roster;
        let roster = match previous_roster {
            Some(roster) => roster,
            None => {
                current_roster = assist_report_favor_snapshot(state);
                &current_roster
            }
        };
        let mut current = |field: &str| {
            crate::ext_get(state, &["building", "assistReport", "cur", field])
                .unwrap_or_else(|| json!({}))
        };
        let bucket = json!({
            "manufacture": current("manufacture"),
            "trading": current("trading"),
            "favor": assist_report_final_favor(current("favor"), roster),
            // 后续换岗不能改写已完成的简报。
            "favorRoster": roster.iter().map(|&(id, _)| id).collect::<Vec<_>>(),
        });
        let ts = (start + DAY_SECONDS).to_string();
        crate::ext_set(state, &report_day(&ts), bucket)?;
    }
    if start != Some(boundary) {
        let fresh = json!({ "manufacture": {}, "trading": {}, "favor": {}, "dayStart": boundary });
        crate::ext_set(state, &ASSIST_REPORT_CUR, fresh)?;
    }
    let oldest = boundary - (ASSIST_REPORT_DAY_SPAN - 1) * DAY_SECONDS;
    for key in crate::ext_object_keys(state, &ASSIST_REPORT_DAYS) {
        if key.parse::<i64>().is_ok_and(|day| day < oldest) {
            crate::ext_remove(state, &report_day(&key))?;
        }
    }
    Ok(boundary)
}

fn assist_report_final_favor(entries: Value, roster: &[(i64, f64)]) -> Value {
    let mut favor = match entries {
        Value::Object(entries) => entries,
        _ => Default::default(),
    };
    for &(id, value) in roster {
        let inst = id.to_string();
        favor
            .entry(inst)
            .or_insert_with(|| json!({ "before": value, "after": value }));
    }
    Value::Object(favor)
}

pub(crate) fn assist_report_add_manufacture(
    state: &mut PlayerState,
    now: i64,
    item_id: &str,
    count: i64,
    seconds: i64,
) -> Result<(), RuleError> {
    if count <= 0 {
        return Ok(());
    }
    assist_report_advance(state, now, None)?;
    let path = ["building", "assistReport", "cur", "manufacture", item_id];
    let previous = crate::ext_get(state, &path).unwrap_or_default();
    let count_total = count + previous["count"].as_i64().unwrap_or(0);
    let time_total = seconds.max(0) + previous["time"].as_i64().unwrap_or(0);
    let value = json!({ "count": count_total, "time": time_total });
    crate::ext_set(state, &path, value)?;
    Ok(())
}

pub(crate) fn assist_report_add_trading(
    state: &mut PlayerState,
    now: i64,
    totals: BTreeMap<&str, (i64, i64)>,
) -> Result<(), RuleError> {
    if totals.is_empty() {
        return Ok(());
    }
    assist_report_advance(state, now, None)?;
    for (item_id, (count, orders)) in totals {
        let path = ["building", "assistReport", "cur", "trading", item_id];
        let previous = crate::ext_get(state, &path).unwrap_or_default();
        let count_total = count.saturating_add(previous["count"].as_i64().unwrap_or(0));
        let order_total = orders.saturating_add(previous["order"].as_i64().unwrap_or(0));
        let value = json!({ "count": count_total, "order": order_total });
        crate::ext_set(state, &path, value)?;
    }
    Ok(())
}

/// 日内累加后的 favorPoint 可能含小数，用整数读取会丢失信赖。
pub fn assist_report_favor_snapshot(state: &mut PlayerState) -> Vec<(i64, f64)> {
    let ids = crate::intimacy::assist_slots(state).map(|(_, id)| id);
    assist_report_favor_for(state, ids)
}

fn assist_report_favor_for(
    state: &mut PlayerState,
    ids: impl IntoIterator<Item = i64>,
) -> Vec<(i64, f64)> {
    ids.into_iter()
        .map(|id| {
            let inst = id.to_string();
            let favor = state
                .get_f64(&["troop", "chars", inst.as_str(), "favorPoint"])
                .unwrap_or(0.0);
            (id, favor)
        })
        .collect()
}

/// 信赖没有变化也保留前后值，以便列出当天全部副手。
pub fn assist_report_record_favor(
    state: &mut PlayerState,
    now: i64,
    before: &[(i64, f64)],
    after: &[(i64, f64)],
) -> Result<(), RuleError> {
    assist_report_advance(state, now, None)?;
    assist_report_write_favor(state, before, after)
}

/// 换人后仍用换人前的名单补齐旧日桶，不能把新副手记入昨天。
pub fn assist_report_record_assist_change(
    state: &mut PlayerState,
    now: i64,
    before: &[(i64, f64)],
) -> Result<(), RuleError> {
    assist_report_advance(state, now, Some(before))?;
    let after = assist_report_favor_for(state, before.iter().map(|&(id, _)| id));
    assist_report_write_favor(state, before, &after)
}

fn assist_report_write_favor(
    state: &mut PlayerState,
    before: &[(i64, f64)],
    after: &[(i64, f64)],
) -> Result<(), RuleError> {
    for ((id, before_favor), (_, after_favor)) in before.iter().zip(after.iter()) {
        let inst = id.to_string();
        let path = ["building", "assistReport", "cur", "favor", inst.as_str()];
        let existing = crate::ext_get(state, &path).unwrap_or_default();
        let day_before = existing["before"].as_f64().unwrap_or(*before_favor);
        let day_after = existing["after"].as_f64().unwrap_or(*before_favor);
        let after_value = after_favor.max(day_after);
        if after_value < day_before {
            continue;
        }
        let value = json!({ "before": day_before, "after": after_value });
        crate::ext_set(state, &path, value)?;
    }
    Ok(())
}

fn assist_report_clamp_favor(value: i64, max_favor: i64) -> i64 {
    if max_favor > 0 {
        value.min(max_favor)
    } else {
        value
    }
}

fn assist_report_favor_row(
    id: i64,
    entry: &Value,
    max_favor: i64,
) -> Option<Value> {
    let id = i32::try_from(id).ok().filter(|id| *id > 0)?;
    let before = entry.get("before")?.as_f64()?;
    let after = entry.get("after")?.as_f64()?;
    if !before.is_finite() || !after.is_finite() || before < 0.0 || after < before {
        return None;
    }
    Some(json!({
        "charInstId": id,
        "favorChange": [
            assist_report_clamp_favor(before.round() as i64, max_favor),
            assist_report_clamp_favor(after.round() as i64, max_favor),
        ],
    }))
}

/// 按闭日快照投影，不从今天的名单或信赖值回填。旧版只有无序映射；
/// 单条完整记录才有无歧义的显示，缺失/多条无法复原名单顺序，保留原桶不改。
fn assist_report_closed_favor(
    bucket: &Value,
    max_favor: i64,
) -> Vec<Value> {
    let Some(favor) = bucket["favor"].as_object() else {
        return Vec::new();
    };
    match bucket.get("favorRoster") {
        Some(Value::Array(roster)) => {
            let mut seen = std::collections::BTreeSet::new();
            roster
                .iter()
                .filter_map(Value::as_i64)
                .filter(|id| seen.insert(*id))
                .filter_map(|id| {
                    let entry = favor.get(&id.to_string())?;
                    assist_report_favor_row(id, entry, max_favor)
                })
                .collect()
        }
        None if favor.len() == 1 => favor
            .iter()
            .filter_map(|(id, entry)| assist_report_favor_row(id.parse().ok()?, entry, max_favor))
            .collect(),
        _ => Vec::new(),
    }
}

pub fn assist_report_read(
    state: &mut PlayerState,
    now: i64,
    max_favor: i64,
) -> Result<Vec<Value>, RuleError> {
    let boundary = assist_report_advance(state, now, None)?;
    let mut reports = Vec::with_capacity(ASSIST_REPORT_DAY_SPAN as usize);
    for offset in 0..ASSIST_REPORT_DAY_SPAN {
        let day = boundary - offset * DAY_SECONDS;
        let bucket = crate::ext_get(state, &report_day(&day.to_string())).unwrap_or_default();
        let items = |field: &str| bucket.get(field).cloned().unwrap_or_else(|| json!({}));
        reports.push(json!({
            "ts": day,
            "manufacture": items("manufacture"),
            "trading": items("trading"),
            "favor": assist_report_closed_favor(&bucket, max_favor),
        }));
    }
    Ok(reports)
}
