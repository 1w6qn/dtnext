use super::*;
use crate::resources::ShardResources;

type RefreshEntry = fn(&mut PlayerState, &Package, i64) -> Result<Vec<String>, RuleError>;

const ENTRY_UNLOCKS: &[(&str, u16, RefreshEntry)] = &[
    (
        dtnext_rules::boss_rush::MAIN_ENTRY,
        persist::OP_BOSS_RUSH,
        dtnext_rules::boss_rush::refresh,
    ),
    (
        dtnext_rules::act_dp::MAIN_ENTRY,
        persist::OP_ACT_DP,
        dtnext_rules::act_dp::refresh,
    ),
    (
        dtnext_rules::football::MAIN_ENTRY,
        persist::OP_ACT_FOOTBALL,
        dtnext_rules::football::refresh,
    ),
    (
        dtnext_rules::halfidle::MAIN_ENTRY,
        persist::OP_HALFIDLE,
        dtnext_rules::halfidle::refresh,
    ),
];

#[derive(Default)]
pub(super) struct BattleActivities {
    pub(super) checkin_counter: Option<&'static str>,
    pub(super) volcano_unlocks: Vec<Value>,
    pub(super) outer_open: Option<String>,
    volcano: bool,
    entry_operation: Option<u16>,
    default_activity_finished: bool,
}

impl BattleActivities {
    pub(super) fn settle(
        state: &mut PlayerState,
        resources: &ShardResources,
        uid: &str,
        now: i64,
        pending: Option<&Value>,
        outcome: &mut StandardBattleFinishOutcome,
        has_store: bool,
    ) -> Result<Self, ShardError> {
        let package = resources.package.as_deref();
        let started_at = pending.and_then(|row| row["ts"].as_i64()).unwrap_or(now);
        let default_activity_finished = outcome.stage_id.as_deref().is_some_and(|stage| {
            package.is_some_and(|package| {
                dtnext_rules::default_activity::stage_open(package, stage, started_at) == Some(true)
            })
        });
        let entry_operation = refresh_entries(state, resources, uid, now, outcome, has_store)?;
        let stage = outcome.stage_id.as_deref();
        let volcano = stage.is_some_and(|stage| {
            dtnext_rules::act27side::stage_belongs(stage)
                || (stage == dtnext_rules::act27side::MAIN_ENTRY
                    && package
                        .and_then(|package| dtnext_rules::act27side::reward_edition(package, now))
                        .is_some())
        });
        let volcano_unlocks = match (package, stage) {
            (Some(package), Some(stage))
                if volcano
                    && outcome.applied
                    && !outcome.is_practice
                    && outcome.complete_state >= 2 =>
            {
                dtnext_rules::act27side::refresh(state, package, now, Some(stage))?
            }
            _ => Vec::new(),
        };
        let outer_open = match (package, stage) {
            (Some(package), Some(stage))
                if (stage == dtnext_rules::act46side::MAIN_ENTRY
                    || dtnext_rules::act46side::stage_belongs(stage))
                    && outcome.applied
                    && !outcome.is_practice
                    && outcome.complete_state >= 2 =>
            {
                dtnext_rules::act46side::refresh(state, package, now, Some(stage))?
            }
            _ => None,
        };
        let checkin_counter = match (package, stage) {
            (Some(package), Some(stage_id))
                if outcome.applied && !outcome.is_practice && outcome.complete_times_delta > 0 =>
            {
                dtnext_rules::activity_checkin::all_player::record_stage_clear(
                    state,
                    package,
                    now,
                    stage_id,
                    outcome.assist_friend && !outcome.is_replay,
                )
                .map_err(ShardError::from)?
            }
            _ => None,
        };
        Ok(Self {
            checkin_counter,
            volcano_unlocks,
            outer_open,
            volcano,
            entry_operation,
            default_activity_finished,
        })
    }

    pub(super) fn operation(
        &self,
        package: Option<&Package>,
        now: i64,
        outcome: &StandardBattleFinishOutcome,
        aggregate: bool,
        act24: bool,
        has_store: bool,
    ) -> u16 {
        let stage_id = outcome.stage_id.as_deref();
        if aggregate {
            OP_QUEST_BATTLE_FINISH
        } else if act24 {
            persist::OP_ACT24SIDE
        } else if self.default_activity_finished {
            persist::OP_DEFAULT_ACTIVITY
        } else if stage_id.is_some_and(dtnext_rules::interlock::stage_belongs) {
            persist::OP_INTERLOCK
        } else if outcome.act36side_entered
            || stage_id.is_some_and(dtnext_rules::act36side::is_stage)
        {
            persist::OP_ACT36SIDE
        } else if stage_id.is_some_and(dtnext_rules::act12side::is_stage) {
            persist::OP_ACT12SIDE
        } else if stage_id.is_some_and(dtnext_rules::act5d0::stage_belongs)
            || (stage_id == Some(dtnext_rules::act5d0::MAIN_ENTRY)
                && !outcome.is_practice
                && outcome.complete_state >= 2
                && package.is_some_and(|package| {
                    dtnext_rules::act5d0::edition_at(package, now, true).is_some()
                }))
        {
            persist::OP_ACT5D0
        } else if stage_id.is_some_and(|stage| {
            dtnext_rules::act19side::stage_belongs(stage)
                || (stage == dtnext_rules::act19side::MAIN_ENTRY
                    && !outcome.is_practice
                    && outcome.complete_state >= 2
                    && package
                        .is_some_and(|package| dtnext_rules::act19side::has_activity(package, now)))
        }) {
            persist::OP_ACT19SIDE
        } else if stage_id.is_some_and(dtnext_rules::act25side::content::stage_belongs) {
            persist::OP_ACT25SIDE
        } else if stage_id.is_some_and(dtnext_rules::act29side::stage_belongs) {
            persist::OP_ACT29SIDE
        } else if stage_id.is_some_and(dtnext_rules::act32side::stage_belongs)
            || (stage_id == Some(dtnext_rules::act32side::MAIN_ENTRY)
                && !outcome.is_practice
                && outcome.complete_state >= 2
                && package.is_some_and(|package| dtnext_rules::act32side::rewarding(package, now)))
        {
            persist::OP_ACT32SIDE
        } else if stage_id.is_some_and(dtnext_rules::act38side::stage_belongs)
            || stage_id == Some(dtnext_rules::act38side::MAIN_ENTRY)
        {
            persist::OP_ACT38SIDE
        } else if stage_id.is_some_and(dtnext_rules::act42side::stage_belongs) {
            persist::OP_ACT42SIDE
        } else if stage_id.is_some_and(dtnext_rules::act44side::stage_belongs) {
            persist::OP_ACT44SIDE
        } else if self.outer_open.is_some()
            || stage_id.is_some_and(dtnext_rules::act46side::stage_belongs)
        {
            persist::OP_ACT46SIDE
        } else if stage_id.is_some_and(dtnext_rules::act45side::stage_belongs)
            || (stage_id == Some(dtnext_rules::act45side::MAIN_ENTRY)
                && outcome.complete_state >= 2
                && !outcome.is_practice
                && package
                    .is_some_and(|package| dtnext_rules::act45side::active(package, now, true)))
        {
            persist::OP_ACT45SIDE
        } else if outcome.tarot.changed
            || stage_id.is_some_and(dtnext_rules::act54side::stage_belongs)
        {
            persist::OP_ACT54SIDE
        } else if stage_id.is_some_and(dtnext_rules::arkodc::stage_belongs)
            || (stage_id == Some(dtnext_rules::arkodc::MAIN_STAGE)
                && !outcome.is_practice
                && outcome.complete_state >= 2
                && package.is_some_and(|package| dtnext_rules::arkodc::rewarding(package, now)))
        {
            persist::OP_ARKODC
        } else if stage_id.is_some_and(dtnext_rules::act55side::stage_belongs) {
            persist::OP_ACT55SIDE
        } else if stage_id.is_some_and(|stage| {
            package.is_some_and(|package| {
                dtnext_rules::act9d0::stage_belongs(package, stage)
                    || (!outcome.is_practice
                        && outcome.complete_state >= 2
                        && dtnext_rules::act9d0::entry_clear(package, stage, now))
            })
        }) {
            persist::OP_ACT9D0
        } else if outcome.fifth_anniv_settled {
            persist::OP_FIFTH_ANNIV
        } else if outcome.year5_settled
            || stage_id.is_some_and(dtnext_rules::act21side::stage_belongs)
        {
            OP_QUEST_BATTLE_FINISH
        } else if self.volcano {
            persist::OP_ACT27SIDE
        } else if outcome.story_collection
            || stage_id.is_some_and(|stage| {
                package.is_some_and(|package| {
                    dtnext_rules::story_collection::stage_belongs(package, stage)
                })
            })
        {
            persist::OP_STORY_COLLECTION
        } else if let Some(operation) = self.entry_operation {
            operation
        } else if outcome.mainss && has_store {
            persist::OP_MAINSS
        } else if outcome.mainline_bp && has_store {
            persist::OP_MAINLINE_BP
        } else if outcome.main_buff {
            persist::OP_MAIN_BUFF
        } else {
            OP_QUEST_BATTLE_FINISH
        }
    }
}

fn refresh_entries(
    state: &mut PlayerState,
    resources: &ShardResources,
    uid: &str,
    now: i64,
    outcome: &mut StandardBattleFinishOutcome,
    has_store: bool,
) -> Result<Option<u16>, ShardError> {
    let Some(package) = resources
        .package
        .as_deref()
        .filter(|_| outcome.applied && !outcome.is_practice && outcome.complete_state >= 2)
    else {
        return Ok(None);
    };
    let stage = outcome.stage_id.as_deref();
    let mut entry_operation = (stage == Some(dtnext_rules::default_activity::MAIN_ENTRY)
        && dtnext_rules::default_activity::rewarding(package, now))
    .then_some(persist::OP_DEFAULT_ACTIVITY);
    for &(entry, operation, refresh) in ENTRY_UNLOCKS {
        if stage == Some(entry) {
            let before = state.version();
            outcome.unlock_stages.extend(refresh(state, package, now)?);
            if state.version() != before {
                entry_operation = Some(operation);
            }
        }
    }
    if stage == Some(dtnext_rules::act42d0::MAIN_ENTRY) {
        let version = state.version();
        dtnext_rules::act42d0::refresh(state, package, now)?;
        if state.version() != version {
            entry_operation = Some(persist::OP_ACT42D0);
        }
    }
    if matches!(stage, Some("main_03-08" | "act12d0_01")) {
        let version = state.version();
        dtnext_rules::act12d6::refresh(state, package, now)?;
        if state.version() != version {
            entry_operation = Some(persist::OP_ACT12D6);
        }
    }
    if stage == Some(dtnext_rules::team_quest::MAIN_ENTRY) {
        let version = state.version();
        team_quest::refresh_player(state, resources, uid, now)?;
        if has_store && state.version() != version {
            entry_operation = Some(persist::OP_TEAM_QUEST);
        }
    }
    if stage == Some(dtnext_rules::interlock::MAIN_ENTRY)
        && dtnext_rules::interlock::needs_refresh(state, package, now)
    {
        let version = state.version();
        dtnext_rules::interlock::refresh(state, package, now)?;
        if state.version() != version {
            entry_operation = Some(persist::OP_INTERLOCK);
        }
    }
    Ok(entry_operation)
}

pub(super) fn take_notices(state: &mut PlayerState, take: bool) -> Result<Vec<Value>, ShardError> {
    if !take {
        return Ok(Vec::new());
    }
    Ok(dtnext_rules::system_push::take_activity(state, |path| {
        path.starts_with("act1halfidle")
            || path.starts_with("siracusaMap")
            || path.starts_with("mainlineClue")
            || matches!(
                path,
                "exploreUnlock"
                    | "exploreUnlockNewStage"
                    | "act24sideUnlockHuntInfoBook"
                    | "act29sideUnlockToken"
                    | "unlockCarFactory"
            )
    })?)
}

pub(super) fn start_operation(
    stage: &str,
    package: Option<&Package>,
    now: i64,
    is_retro: bool,
    continuous: bool,
    act24: bool,
) -> u16 {
    if continuous {
        OP_QUEST_BATTLE_START
    } else if act24 {
        persist::OP_ACT24SIDE
    } else if dtnext_rules::interlock::stage_belongs(stage) {
        persist::OP_INTERLOCK
    } else if dtnext_rules::act12side::is_stage(stage) {
        persist::OP_ACT12SIDE
    } else if dtnext_rules::act19side::stage_belongs(stage) {
        persist::OP_ACT19SIDE
    } else if dtnext_rules::act25side::content::stage_belongs(stage) {
        persist::OP_ACT25SIDE
    } else if dtnext_rules::act32side::stage_belongs(stage) {
        persist::OP_ACT32SIDE
    } else if !is_retro
        && package.is_some_and(|package| {
            dtnext_rules::default_activity::stage_open(package, stage, now) == Some(true)
        })
    {
        persist::OP_DEFAULT_ACTIVITY
    } else if package.is_some_and(|package| dtnext_rules::act9d0::stage_belongs(package, stage)) {
        persist::OP_ACT9D0
    } else if dtnext_rules::act42side::stage_belongs(stage) {
        persist::OP_ACT42SIDE
    } else if dtnext_rules::act44side::stage_belongs(stage) {
        persist::OP_ACT44SIDE
    } else if dtnext_rules::act45side::stage_belongs(stage) {
        persist::OP_ACT45SIDE
    } else if dtnext_rules::arkodc::stage_belongs(stage) {
        persist::OP_ARKODC
    } else if dtnext_rules::act55side::stage_belongs(stage) {
        persist::OP_ACT55SIDE
    } else if package.is_some_and(|package| dtnext_rules::mainss::is_stage(package, stage)) {
        persist::OP_MAINSS
    } else {
        OP_QUEST_BATTLE_START
    }
}

impl ShardWorker {
    pub(super) fn refresh_after_quest_finish(
        &mut self,
        uid: &str,
        now: i64,
        outcome: &StandardBattleFinishOutcome,
    ) {
        if outcome.applied && !outcome.is_practice && outcome.complete_state >= 2 {
            if outcome.stage_id.as_deref() == Some(dtnext_rules::act24side::MAIN_ENTRY) {
                if let Err(error) = self.refresh_act24side(uid, now) {
                    tracing::warn!(
                        uid,
                        ?error,
                        "refresh monster hunt activity after quest battle failed"
                    );
                }
            }
            if outcome.stage_id.as_deref() == Some(dtnext_rules::arcade::MAIN_ENTRY) {
                if let Err(error) = self.refresh_arcade(uid, now) {
                    tracing::warn!(uid, ?error, "refresh arcade after quest battle failed");
                }
            }
        }
    }
}
