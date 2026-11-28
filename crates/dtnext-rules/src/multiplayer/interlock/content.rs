use dtnext_data::{List, Package, Record};
use dtnext_state::PlayerState;

use super::ID;
use crate::battle::{self, StandardBattleStage};

const TABLE: &str = "activity_table";

pub const MAIN_ENTRY: &str = "main_01-10";
pub const POINT: &str = "act1lock_point_reward";

pub(super) struct Activity<'a> {
    detail: Record<'a>,
    start: i64,
    end: i64,
    reward_end: i64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Training,
    Outpost,
    Final,
}

pub(super) struct Progress {
    pub ap: i64,
    pub favor: i64,
    pub exp: i64,
    pub gold: i64,
}

pub(super) fn rows(list: Option<List<'_>>) -> impl Iterator<Item = Record<'_>> {
    list.into_iter()
        .flat_map(|list| (0..list.len()).filter_map(move |index| list.table(index)))
}

impl<'a> Activity<'a> {
    pub fn load(package: &'a Package) -> Option<Self> {
        let basic = package.record(TABLE, "BasicInfo", ID)?;
        let start = basic.i64("StartTime")?;
        let end = basic.i64("EndTime")?;
        let reward_end = basic.i64("RewardEndTime")?;
        let kind = package.enum_name("enum__Torappu_ActivityType", basic.i64("Type")?)?;
        if kind != "INTERLOCK" || start <= 0 || start > end || end > reward_end {
            return None;
        }
        let detail = package
            .root_record(TABLE, "clz_Torappu_ActivityTable")?
            .table("Activity")?
            .list("DefaultInterlockData")?;
        let detail = rows(Some(detail))
            .find(|entry| entry.str("Key") == Some(ID))?
            .table("Value")?;
        Some(Self {
            detail,
            start,
            end,
            reward_end,
        })
    }

    pub fn playing(&self, now: i64) -> bool {
        (self.start..=self.end).contains(&now)
    }

    pub fn rewarding(&self, now: i64) -> bool {
        (self.start..=self.reward_end).contains(&now)
    }

    pub fn ended(&self, now: i64) -> bool {
        now > self.reward_end
    }

    pub fn stage_kind(&self, id: &str) -> Option<Kind> {
        let row = self
            .dict_entry("StageAdditionInfoMap", id)?
            .table("Value")?;
        match row.i64("StageType")? {
            1 => Some(Kind::Training),
            2 => Some(Kind::Outpost),
            3 => Some(Kind::Final),
            _ => None,
        }
    }

    pub fn outposts(&self) -> impl Iterator<Item = (&'a str, &'a str)> + use<'a> {
        let mut outposts: Vec<_> = rows(self.detail.list("StageAdditionInfoMap"))
            .filter_map(|entry| {
                let row = entry.table("Value")?;
                (row.i64("StageType")? == 2).then_some((
                    row.i64("LockSortIndex")?,
                    entry.str("Key")?,
                    row.str("LockStageKey")?,
                ))
            })
            .collect();
        outposts.sort_unstable();
        outposts.into_iter().map(|(_, stage, key)| (stage, key))
    }

    pub fn final_stages(&self) -> impl Iterator<Item = &'a str> + use<'a> {
        rows(self.detail.list("FinalStageProgressMap")).filter_map(|row| row.str("Key"))
    }

    pub fn special_char(&self) -> Option<&'a str> {
        self.detail.table("SpecialAssistData")?.str("CharId")
    }

    pub fn milestones(&self) -> impl Iterator<Item = Record<'a>> + use<'a> {
        rows(self.detail.list("MileStoneItemList"))
    }

    pub fn progress(&self, stage: &str, count: usize) -> Option<Progress> {
        let progress = self
            .dict_entry("FinalStageProgressMap", stage)?
            .list("Value")?;
        let row =
            rows(Some(progress)).find(|row| row.i64("KillCnt").unwrap_or(0) == count as i64)?;
        Some(Progress {
            ap: row.i64("ApCost").unwrap_or(0),
            favor: row.i64("Favor").unwrap_or(0),
            exp: row.i64("Exp").unwrap_or(0),
            gold: row.i64("Gold").unwrap_or(0),
        })
    }

    pub fn enemy(&self, key: &str) -> Option<&'a str> {
        self.dict_entry("TreasureMonsterMap", key)?
            .table("Value")?
            .str("EnemyId")
    }

    fn dict_entry(&self, field: &str, key: &str) -> Option<Record<'a>> {
        rows(self.detail.list(field)).find(|row| row.str("Key") == Some(key))
    }
}

pub(super) fn unlocked(state: &mut PlayerState) -> bool {
    rank(state, MAIN_ENTRY) >= 2
}

pub(super) fn rank(state: &mut PlayerState, stage: &str) -> i64 {
    state
        .get_i64(&["dungeon", "stages", stage, "state"])
        .unwrap_or(0)
}

pub(super) fn available_stage(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
) -> Option<StandardBattleStage> {
    let stage = battle::resolve_stage_at(package, stage_id, now)?;
    (unlocked(state) && battle::stage_conditions_satisfied(state, &stage.unlock_conditions))
        .then_some(stage)
}
