use dtnext_data::{Package, Record};
use dtnext_rules_core::tables::ACTIVITY_ENUM;
use dtnext_rules_core::tables::ACTIVITY_TABLE as TABLE;
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};

use super::{RecruitData, Rng};
use crate::RuleError;

const FAMILY: &str = "RECRUIT_ONLY";

struct Phase<'a> {
    activity_id: &'a str,
    tag_id: i64,
    tag_times: i64,
    entry_start: i64,
    entry_end: i64,
    start: i64,
    end: i64,
}

fn window(row: &Record<'_>) -> Option<(i64, i64)> {
    let start = row.i64("StartTime")?;
    let end = row.i64("EndTime")?;
    (start > 0 && start <= end).then_some((start, end))
}

fn phases(package: &Package) -> impl Iterator<Item = Phase<'_>> {
    let rows = package
        .root_record(TABLE, "clz_Torappu_ActivityTable")
        .and_then(|root| root.table("Activity"))
        .and_then(|activity| activity.list("RecruitOnlyData"));
    rows.into_iter().flat_map(move |rows| {
        (0..rows.len()).filter_map(move |index| {
            let row = rows.table(index)?;
            let activity_id = row.str("Key")?;
            let basic = package.record(TABLE, "BasicInfo", activity_id)?;
            if package.enum_name(ACTIVITY_ENUM, basic.i64("Type")?) != Some(FAMILY) {
                return None;
            }
            let (activity_start, activity_end) = window(&basic)?;
            let data = row.table("Value")?.table("RecruitData")?;
            let (start, end) = window(&data)?;
            let tag_id = data.i64("TagId")?;
            let tag_times = data.i64("TagTimes")?;
            (tag_id > 0 && tag_times > 0).then_some(Phase {
                activity_id,
                tag_id,
                tag_times,
                entry_start: activity_start,
                entry_end: activity_end,
                start: start.max(activity_start),
                end: end.min(activity_end),
            })
        })
    })
}

fn used_path(activity_id: &str) -> [&str; 4] {
    ["activity", FAMILY, activity_id, "used"]
}

impl Phase<'_> {
    fn entry_open(&self, now: i64) -> bool {
        (self.entry_start..=self.entry_end).contains(&now)
    }
}

pub fn has_open_entry(package: &Package, now: i64) -> bool {
    phases(package).any(|phase| phase.entry_open(now))
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    for phase in phases(package).filter(|phase| phase.entry_open(now)) {
        let path = used_path(phase.activity_id);
        if state.get_i64(&path).is_none() {
            state.set_i64(&path, 0)?;
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GuaranteeUse {
    activity_id: String,
    tag_id: i64,
    used: i64,
}

impl GuaranteeUse {
    pub fn tag_id(&self) -> i64 {
        self.tag_id
    }

    pub(super) fn apply(&self, state: &mut PlayerState) -> Result<(), RuleError> {
        state.set_i64(&used_path(&self.activity_id), self.used)?;
        Ok(())
    }
}

pub(super) fn guarantee(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    data: &RecruitData,
    rng: &mut Rng,
    tags: &mut [i64],
) -> Option<GuaranteeUse> {
    let (phase, used) = phases(package)
        .filter(|phase| (phase.start..=phase.end).contains(&now))
        .filter(|phase| data.candidate_tags.contains(&phase.tag_id))
        .filter_map(|phase| {
            let used = state
                .get_i64(&used_path(phase.activity_id))
                .unwrap_or(0)
                .max(0);
            (used < phase.tag_times).then_some((phase, used))
        })
        .min_by_key(|(phase, _)| (phase.start, phase.activity_id))?;
    if !tags.contains(&phase.tag_id) {
        let index = rng.bounded(tags.len());
        tags[index] = phase.tag_id;
        tags.sort_unstable();
    }
    Some(GuaranteeUse {
        activity_id: phase.activity_id.to_string(),
        tag_id: phase.tag_id,
        used: used + 1,
    })
}
