use crate::ext::{ext_get, ext_set};
use dtnext_rules_core::prelude::*;

const FIELDS: [&str; 3] = ["modeCnt", "endingCnt", "modeGrade"];

pub struct ExplorationCounts(Value);

impl ExplorationCounts {
    pub fn validate_record(record: &Value) -> RuleResult {
        fn valid(value: &Value, depth: usize) -> bool {
            if depth == 0 { return value.as_i64().is_some_and(|n| n >= 0); }
            value.as_object().is_some_and(|rows| rows.values().all(|child| valid(child, depth - 1)))
        }
        for field in FIELDS {
            if let Some(value) = record.get(field) {
                let depth = if field == "modeCnt" { 1 } else { 2 };
                if !valid(value, depth) {
                    return Err(RuleError::bad_request(format!("集成战略累计记录 {field} 格式无效")));
                }
            }
        }
        Ok(())
    }

    pub fn load(state: &mut PlayerState, theme: &str) -> Self {
        let mut counts = ext_get(state, &["rlv2", "progress", theme, "records"]).unwrap_or_default();
        for field in FIELDS {
            if let Some(saved) = state.get(&["rlv2", "outer", theme, "record", field]) {
                merge_counts(&mut counts[field], saved);
            }
        }
        Self(counts)
    }

    pub(crate) fn record(
        state: &mut PlayerState, theme: &str, mode: &str, grade: Option<i64>, ending: Option<&str>,
    ) -> RuleResult<Self> {
        let mut counts = Self::load(state, theme);
        crate::common::increment(&mut counts.0["modeCnt"][mode], 1);
        if let Some(grade) = grade {
            crate::common::increment(&mut counts.0["modeGrade"][mode][grade.to_string()], 1);
        }
        if let Some(ending) = ending {
            crate::common::increment(&mut counts.0["endingCnt"][mode][ending], 1);
        }
        ext_set(state, &["rlv2", "progress", theme, "records"], counts.0.clone())?;
        Ok(counts)
    }

    pub(crate) fn played_normal(&self) -> bool {
        self.0["modeCnt"]["NORMAL"].i64_or_zero() > 0
            || self.normal_grade().is_some()
            || self.endings("NORMAL").next().is_some()
    }

    pub(crate) fn has_normal_ending(
        state: &mut PlayerState, theme: &str, matches: impl Fn(&str) -> bool,
    ) -> bool {
        if Self::load(state, theme).endings("NORMAL").any(&matches) {
            return true;
        }
        state.get(&["rlv2", "outer", theme, "record", "bandCnt"]).is_some_and(|bands| {
            bands.object_values().any(|row| {
                row.object_entries().any(|(id, count)| matches(id) && count.i64_or_zero() > 0)
            })
        })
    }

    pub(crate) fn normal_grade(&self) -> Option<i64> {
        self.0["modeGrade"]["NORMAL"].object_entries()
            .filter(|(_, count)| count.i64_or_zero() > 0)
            .filter_map(|(grade, _)| grade.parse().ok())
            .max()
    }

    pub fn endings(&self, mode: &str) -> impl Iterator<Item = &str> {
        self.0["endingCnt"][mode].object_entries()
            .filter(|(_, count)| count.i64_or_zero() > 0)
            .map(|(id, _)| id.as_str())
    }

    pub(crate) fn ending_count(&self, mode: &str, ending: &str) -> i64 {
        self.0["endingCnt"][mode][ending].i64_or_zero()
    }

    pub(crate) fn cleared(&self, outer: &Value, ending: &str) -> bool {
        let recorded = outer["record"]["bandCnt"].object_values()
            .any(|row| row[ending].i64_or_zero() > 0);
        let archived = outer["record"]["history"].array_items()
            .any(|row| row["ending"].as_str() == Some(ending)
                && row["result"].as_i64() == Some(1)
                && matches!(row["mode"].as_str(), Some("NORMAL" | "HARD")));
        recorded || archived || ["NORMAL", "HARD"].into_iter().any(|mode| self.ending_count(mode, ending) > 0)
    }

    pub(crate) fn total_clears(&self, ending: &str) -> i64 {
        self.0["endingCnt"].object_values().map(|counts| counts[ending].i64_or_zero())
            .fold(0_i64, i64::saturating_add)
    }
}

// 导入存档可能同时带有客户端记录和服务端累计值，同一计数取较大值，不能相加。
fn merge_counts(target: &mut Value, saved: Value) {
    if let Value::Object(rows) = saved {
        for (id, child) in rows {
            merge_counts(&mut target[id], child);
        }
    } else if saved.i64_or_zero() > target.i64_or_zero() {
        *target = saved;
    }
}

pub(crate) fn import_counts(state: &mut PlayerState, theme: &str) -> RuleResult {
    if FIELDS.iter().any(|field| state.contains(&["rlv2", "outer", theme, "record", field])) {
        let record = state.get(&["rlv2", "outer", theme, "record"]).or_internal("集成战略记录缺失")?;
        ExplorationCounts::validate_record(&record)?;
        let counts = ExplorationCounts::load(state, theme);
        ext_set(state, &["rlv2", "progress", theme, "records"], counts.0)?;
        for field in FIELDS {
            state.remove_value(&["rlv2", "outer", theme, "record", field])?;
        }
    }
    Ok(())
}

pub fn sync_private_records(state: &mut PlayerState) -> RuleResult {
    for theme in state.object_keys(&["rlv2", "outer"]).unwrap_or_default() {
        import_counts(state, &theme)?;
    }
    Ok(())
}
