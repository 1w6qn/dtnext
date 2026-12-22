//! Recruit slot access and activity-tag overlays do not share refresh or expiry state.

pub(super) mod slot_rules {
    use dtnext_data::Package;
    use dtnext_rules_core::character::{GAME_DATA_CLASS, GAME_DATA_TABLE};
    use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE};
    use dtnext_rules_core::tables::BUILDING_TABLE;

    pub(in super::super) enum Gate {
        StagePassed { id: String },
        OfficeCompletedLevel { level: i64 },
    }

    fn main_stage(package: &Package, code: &str) -> Option<String> {
        const KIND: &str = "enum__Torappu_StageType";
        const DIFFICULTY: &str = "enum__Torappu_LevelData_Difficulty";
        let main = package.enum_value(KIND, "MAIN")?;
        let normal = package.enum_value(DIFFICULTY, "NORMAL")?;
        let mut ids = package.keys(STAGE_TABLE, STAGES_CONTAINER)?.into_iter().filter(|id| {
            package.record(STAGE_TABLE, STAGES_CONTAINER, id).is_some_and(|stage| {
                stage.str("Code") == Some(code)
                    && stage.i64_or_zero("StageType") == main
                    && stage.i64("Difficulty") == Some(normal)
            })
        });
        let first = ids.next()?;
        ids.next().is_none().then_some(first)
    }

    fn load(package: &Package) -> Option<Vec<Gate>> {
        let constants = package.root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)?;
        let labels = constants.list("NormalRecruitLockedString")?;
        // 旧字段仍由客户端用来确定招募槽位数量，不是购买价格。
        let slots = constants.list("NormalGachaUnlockPrice")?.len();
        if slots == 0 || slots != labels.len() { return None }
        (0..slots).map(|i| {
            let text = labels.str(i)?.trim();
            let requirement = text.strip_suffix("后解锁")?;
            if let Some(code) = requirement.strip_prefix("通关").filter(|code| !code.is_empty()) {
                return Some(Gate::StagePassed { id: main_stage(package, code)? });
            }
            let office = requirement.strip_prefix("人力办公室")?.strip_suffix("级")?;
            let level = office.parse::<i64>().ok()?;
            let phases = package.record(BUILDING_TABLE, "Rooms", "HIRE")?.list("Phases")?;
            (level > 0 && usize::try_from(level).ok()? <= phases.len())
                .then_some(Gate::OfficeCompletedLevel { level })
        }).collect()
    }

    pub(in super::super) fn rules(package: &Package) -> std::sync::Arc<Option<Vec<Gate>>> {
        package.cached_projection(|| load(package))
    }
}

pub(super) mod recruit_only {
    use dtnext_rules_core::prelude::*;
    use dtnext_rules_core::tables::ACTIVITY_ENUM;
    use dtnext_rules_core::tables::ACTIVITY_TABLE as TABLE;
    use super::super::{RecruitData, Rng};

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

    pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
        for phase in phases(package).filter(|phase| phase.entry_open(now)) {
            let path = used_path(phase.activity_id);
            if state.get_i64(&path).is_none() {
                state.set_i64(&path, 0)?;
            }
        }
        Ok(())
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct GuaranteeUse {
        activity_id: String,
        tag_id: i64,
        used: i64,
    }

    impl GuaranteeUse {
        pub fn tag_id(&self) -> i64 {
            self.tag_id
        }

        pub(in super::super) fn apply(&self, state: &mut PlayerState) -> RuleResult {
            state.set_i64(&used_path(&self.activity_id), self.used)?;
            Ok(())
        }
    }

    pub(in super::super) fn guarantee(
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
                let used = state.get_i64_or_zero(&used_path(phase.activity_id))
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
}
