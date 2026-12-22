//! Operator, roster and faction growth facts are forwarded only on the owning mutation.

pub(super) mod events {
    use super::super::*;

    /// 分支 1 要求同时设置 Param[1] 名助战，按已达到的栏位数回算，不累计提交次数。
    pub fn on_set_assist_char_list(state: &mut PlayerState, pkg: &Package) -> RuleResult<usize> {
        MissionExecutor::new(state, pkg).apply(MissionTemplate::SetAssistCharList, |state, meta| {
            Some(ProgressUpdate::Maximum(evaluate_value(state, pkg, meta)))
        })
    }

    pub(crate) fn refresh_growth_counts(state: &mut PlayerState, pkg: &Package) -> RuleResult<usize> {
        let mut event = MissionExecutor::new(state, pkg);
        let mut touched = 0;
        for template in [MissionTemplate::EvolveChar, MissionTemplate::UpgradeChar] {
            touched += event.apply(template, |state, meta| {
                (param_at(meta, 0) == "1")
                    .then(|| ProgressUpdate::Maximum(evaluate_value(state, pkg, meta)))
            })?;
        }
        Ok(touched)
    }

    pub fn on_char_upgrade(state: &mut PlayerState, pkg: &Package, char_inst_id: i64) -> RuleResult<usize> {
        let mut touched = add_progress_branch(state, pkg, MissionTemplate::UpgradeChar, "0", 1)?;
        if char_inst_id > 0 {
            touched += refresh_growth_counts(state, pkg)?;
        }
        Ok(touched)
    }

    pub fn on_evolve_char(state: &mut PlayerState, pkg: &Package, _new_phase: i64) -> RuleResult<usize> {
        refresh_growth_counts(state, pkg)
    }
}

pub(super) mod faction {
    use dtnext_rules_core::some_or;
    use super::super::*;

    const HANDBOOK_TEAM_TABLE: &str = "handbook_team_table";
    const HANDBOOK_TEAMS_CONTAINER: &str = "HandbookTeams";

    // 干员可同时属于国家、组织和小队等多个势力。

    struct PowerIndex {
        members: HashMap<String, Vec<String>>,
    }

    pub(crate) fn power_ids_of(record: &Record<'_>) -> Vec<String> {
        ["NationId", "GroupId", "TeamId", "PowerId"].into_iter()
            .filter_map(|field| record.str(field).map(str::trim).filter(|id| !id.is_empty()))
            .map(str::to_owned)
            .collect()
    }

    fn power_index(package: &Package) -> Arc<PowerIndex> {
        package.cached_projection(|| {
            let mut members: HashMap<_, Vec<String>> = package
                .keys(HANDBOOK_TEAM_TABLE, HANDBOOK_TEAMS_CONTAINER)
                .unwrap_or_default().into_iter().map(|id| (id, Vec::new())).collect();
            for char_id in package.keys(CHARACTER_TABLE, CHARACTER_CONTAINER).unwrap_or_default() {
                let record = some_or!(package.record(CHARACTER_TABLE, CHARACTER_CONTAINER, &char_id), continue);
                let mut ids = std::iter::once(record)
                    .chain(record.table("MainPower"))
                    .chain(record.records("SubPower"))
                    .flat_map(|row| power_ids_of(&row))
                    .collect::<Vec<_>>();
                ids.sort();
                ids.dedup();
                for id in ids {
                    if let Some(list) = members.get_mut(&id) {
                        list.push(char_id.clone());
                    }
                }
            }
            members.retain(|_, list| !list.is_empty());
            PowerIndex { members }
        })
    }

    fn count_powers(state: &mut PlayerState, pkg: &Package, gained: Option<&str>) -> i64 {
        let index = power_index(pkg);
        let owned: HashSet<_> = state.object_rows(&["troop", "chars"]).into_iter().flatten()
            .filter_map(|(_, row)| Some(row.get_str("charId")?.into_owned()))
            .filter(|id| !id.is_empty())
            .collect();
        index.members.values()
            .filter(|members| gained.is_none_or(|id| members.iter().any(|member| member == id)))
            .filter(|members| members.iter().all(|id| owned.contains(id)))
            .count() as i64
    }

    pub(in super::super) fn completed_power_count(state: &mut PlayerState, pkg: &Package) -> i64 {
        count_powers(state, pkg, None)
    }

    // GainTeamChar 的目标在 Param[1]，存档 target 仍为 1，只更新 value。
    pub fn on_gain_team_char(state: &mut PlayerState, pkg: &Package, char_id: &str) -> RuleResult<usize> {
        let gained = count_powers(state, pkg, Some(char_id));
        add_progress(state, pkg, MissionTemplate::GainTeamChar, gained)
    }
}

pub(crate) mod char_growth {
    use dtnext_rules_core::prelude::*;
    use dtnext_rules_core::mission::{
        collection::{record_operator, OperatorEvent},
        mission_only::record_char_exp,
        on_collection_char_training,
    };
    use dtnext_rules_core::special_operator::is_special_operator;
    use crate::progression::mission_progress;

    pub(crate) enum CharGrowth {
        Training { exp: i64, gold: i64, previous_level: Option<i64> },
        Evolve { previous: i64, phase: i64, gold: Option<i64> },
        MaxLevelVoucher { previous: i64 },
    }

    pub(crate) fn char_created(state: &mut PlayerState, pkg: &Package, now: i64, char_id: &str) -> RuleResult {
        if is_special_operator(pkg, char_id) {
            mission_progress::sync_special_training(state, pkg)?;
            mission_progress::sync_special_weekly(state, pkg, now)?;
        }
        Ok(())
    }

    pub(crate) fn record_char_growth(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        inst: i64,
        growth: CharGrowth,
    ) -> RuleResult {
        let event = match growth {
            CharGrowth::Training { exp, gold, previous_level } => {
                mission_progress::on_char_upgrade(state, pkg, inst)?;
                record_char_exp(state, pkg, now, exp)?;
                on_collection_char_training(state, pkg, now, gold, exp)?;
                let Some(previous) = previous_level else { return Ok(()) };
                OperatorEvent::Level { previous }
            }
            CharGrowth::Evolve { previous, phase, gold } => {
                mission_progress::on_evolve_char(state, pkg, phase)?;
                // 精二直升券只推进干员达标条件，不结算养成消耗。
                if let Some(gold) = gold {
                    on_collection_char_training(state, pkg, now, gold, 0)?;
                }
                OperatorEvent::Evolve { previous }
            }
            CharGrowth::MaxLevelVoucher { previous } => {
                mission_progress::refresh_growth_counts(state, pkg)?;
                OperatorEvent::Level { previous }
            }
        };
        record_operator(state, pkg, now, inst, event)
    }
}
