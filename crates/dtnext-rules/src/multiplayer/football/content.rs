pub(super) use dtnext_data::record::{rows, key_values as entries};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::stage::{STAGE_TABLE, STAGE_VALID_INFO_CONTAINER};
use crate::activities::shared::stages::unlocked_stage;

pub(super) use dtnext_rules_core::tables::ACTIVITY_TABLE as TABLE;
pub(super) const TYPE: &str = "ACT_FOOTBALL";

pub(super) struct Cup<'a> {
    pub id: &'a str,
    pub detail: Record<'a>,
    pub start: i64,
    pub end: i64,
    pub reward_end: i64,
    pub trap_domain: &'a str,
}

pub fn is_activity(package: &Package, id: &str) -> bool {
    package
        .record(TABLE, "BasicInfo", id)
        .and_then(|row| package.enum_name(dtnext_data::enums::ACTIVITY_TYPE, row.i64("Type")?))
        == Some(TYPE)
}

pub(super) fn cups(package: &Package) -> impl Iterator<Item = Cup<'_>> {
    let detail = package
        .root(TABLE)
        .and_then(|root| root.table("Activity"))
        .and_then(|activity| activity.list("ActFootballData"));
    entries(detail).filter_map(|(id, detail)| {
        let basic = package.record(TABLE, "BasicInfo", id)?;
        if package.enum_name(dtnext_data::enums::ACTIVITY_TYPE, basic.i64("Type")?) != Some(TYPE) {
            return None;
        }
        let start = basic.i64("StartTime")?;
        let end = basic.i64("EndTime")?;
        let reward_end = basic.i64("RewardEndTime")?;
        (start > 0 && start <= end && end <= reward_end).then_some(Cup {
            id,
            detail,
            start,
            end,
            reward_end,
            trap_domain: basic.nonempty_str("TrapDomainId")?,
        })
    })
}

impl<'a> Cup<'a> {
    pub fn stages(&self) -> impl Iterator<Item = (&'a str, Record<'a>)> + use<'a> {
        entries(self.detail.list("StageAdditionDataMap"))
    }

    pub fn stage(&self, id: &str) -> Option<Record<'a>> {
        self.stages()
            .find_map(|(stage, data)| (stage == id).then_some(data))
    }

    pub fn milestones(&self, now: i64) -> RuleResult<Vec<(i64, Record<'a>)>> {
        let list = self.detail.list("MilestoneList").or_internal("阵地足球奖杯列表缺失")?;
        let mut active = Vec::new();
        for index in 0..list.len() {
            let row = list.table(index).or_internal("阵地足球奖杯档位无效")?;
            if row.require_i64("AvailTime")? <= now {
                active.push((row.require_i64("TokenNum")?, row));
            }
        }
        Ok(active)
    }

    pub fn points_id(&self) -> Option<&'a str> {
        self.detail.table("ConstData")?.str("MilestonePointId")
    }

    pub fn playing(&self, now: i64) -> bool {
        (self.start..=self.end).contains(&now)
    }

    pub fn rewarding(&self, now: i64) -> bool {
        (self.start..=self.reward_end).contains(&now)
    }
}

pub(super) fn stage_open(
    state: &mut PlayerState,
    package: &Package,
    stage_id: &str,
    now: i64,
) -> bool {
    package
        .record(STAGE_TABLE, STAGE_VALID_INFO_CONTAINER, stage_id)
        .is_none_or(|window| {
            window.i64("StartTs").zip(window.i64("EndTs"))
                .is_some_and(|(start, end)| now >= start && (end <= 0 || now <= end))
        })
        && unlocked_stage(state, package, stage_id, now).is_some()
}
