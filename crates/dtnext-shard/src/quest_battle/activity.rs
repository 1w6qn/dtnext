use super::*;
use crate::resources::ShardResources;
use crate::persist::*;
use dtnext_rules::{
    act5d0, act9d0, act12side, act19side, act21side, act25side, act27side, act29side, act32side,
    act36side, act38side, act42side, act44side, act45side, act46side, act54side, act55side,
    act_dp, arkodc, boss_rush, default_activity, football, halfidle, interlock, story_collection,
};

type RefreshEntry = fn(&mut PlayerState, &Package, i64) -> Result<Vec<String>, RuleError>;

const ENTRY_UNLOCKS: &[(&str, u16, RefreshEntry)] = &[
    (boss_rush::MAIN_ENTRY, OP_BOSS_RUSH, boss_rush::refresh),
    (act_dp::MAIN_ENTRY, OP_ACT_DP, act_dp::refresh),
    (football::MAIN_ENTRY, OP_ACT_FOOTBALL, football::refresh),
    (halfidle::MAIN_ENTRY, OP_HALFIDLE, halfidle::refresh),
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
                default_activity::stage_open(package, stage, started_at) == Some(true)
            })
        });
        let entry_operation = refresh_entries(state, resources, uid, now, outcome, has_store)?;
        let stage = outcome.stage_id.as_deref();
        let volcano = stage.is_some_and(|stage| {
            act27side::stage_belongs(stage)
                || (stage == act27side::MAIN_ENTRY
                    && package
                        .and_then(|package| act27side::reward_edition(package, now))
                        .is_some())
        });
        let played = package.zip(stage).filter(|_| outcome.applied && !outcome.is_practice);
        let cleared = played.filter(|_| outcome.complete_state >= 2);
        let volcano_unlocks = match cleared {
            Some((package, stage)) if volcano => act27side::refresh(state, package, now, Some(stage))?,
            _ => Vec::new(),
        };
        let outer_open = match cleared {
            Some((package, stage)) if stage == act46side::MAIN_ENTRY || act46side::stage_belongs(stage) =>
                act46side::refresh(state, package, now, Some(stage))?,
            _ => None,
        };
        let checkin_counter = match played {
            Some((package, stage)) if outcome.complete_times_delta > 0 =>
                dtnext_rules::activity_checkin::all_player::record_stage_clear(
                    state, package, now, stage, outcome.assist_friend && !outcome.is_replay,
                )?,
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
        let stage = outcome.stage_id.as_deref();
        let cleared = !outcome.is_practice && outcome.complete_state >= 2;
        let entry = |id: &str| package.filter(|_| cleared && stage == Some(id));
        match stage {
            _ if aggregate => OP_QUEST_BATTLE_FINISH,
            _ if act24 => OP_ACT24SIDE,
            _ if self.default_activity_finished => OP_DEFAULT_ACTIVITY,
            Some(id) if interlock::stage_belongs(id) => OP_INTERLOCK,
            _ if outcome.act36side_entered || stage.is_some_and(act36side::is_stage) => OP_ACT36SIDE,
            Some(id) if act12side::is_stage(id) => OP_ACT12SIDE,
            Some(id) if act5d0::stage_belongs(id)
                || entry(act5d0::MAIN_ENTRY).is_some_and(|p| act5d0::edition_at(p, now, true).is_some())
                => OP_ACT5D0,
            Some(id) if act19side::stage_belongs(id)
                || entry(act19side::MAIN_ENTRY).is_some_and(|p| act19side::has_activity(p, now))
                => OP_ACT19SIDE,
            Some(id) if act25side::content::stage_belongs(id) => OP_ACT25SIDE,
            Some(id) if act29side::stage_belongs(id) => OP_ACT29SIDE,
            Some(id) if act32side::stage_belongs(id)
                || entry(act32side::MAIN_ENTRY).is_some_and(|p| act32side::rewarding(p, now))
                => OP_ACT32SIDE,
            Some(id) if act38side::stage_belongs(id) || id == act38side::MAIN_ENTRY => OP_ACT38SIDE,
            Some(id) if act42side::stage_belongs(id) => OP_ACT42SIDE,
            Some(id) if act44side::stage_belongs(id) => OP_ACT44SIDE,
            _ if self.outer_open.is_some() || stage.is_some_and(act46side::stage_belongs) => OP_ACT46SIDE,
            Some(id) if act45side::stage_belongs(id)
                || entry(act45side::MAIN_ENTRY).is_some_and(|p| act45side::active(p, now, true))
                => OP_ACT45SIDE,
            _ if outcome.tarot.changed || stage.is_some_and(act54side::stage_belongs) => OP_ACT54SIDE,
            Some(id) if arkodc::stage_belongs(id)
                || entry(arkodc::MAIN_STAGE).is_some_and(|p| arkodc::rewarding(p, now))
                => OP_ARKODC,
            Some(id) if act55side::stage_belongs(id) => OP_ACT55SIDE,
            Some(id) if package.is_some_and(|p| {
                act9d0::stage_belongs(p, id) || (cleared && act9d0::entry_clear(p, id, now))
            }) => OP_ACT9D0,
            _ if outcome.fifth_anniv_settled => OP_FIFTH_ANNIV,
            _ if outcome.year5_settled || stage.is_some_and(act21side::stage_belongs) => OP_QUEST_BATTLE_FINISH,
            _ if self.volcano => OP_ACT27SIDE,
            _ if outcome.story_collection || package.zip(stage).is_some_and(|(p, id)| story_collection::stage_belongs(p, id))
                => OP_STORY_COLLECTION,
            _ => match self.entry_operation {
                Some(op) => op,
                None if outcome.mainss && has_store => OP_MAINSS,
                None if outcome.mainline_bp && has_store => OP_MAINLINE_BP,
                None if outcome.main_buff => OP_MAIN_BUFF,
                None => OP_QUEST_BATTLE_FINISH,
            },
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
    let mut entry_operation = (stage == Some(default_activity::MAIN_ENTRY)
        && default_activity::rewarding(package, now))
    .then_some(OP_DEFAULT_ACTIVITY);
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
            entry_operation = Some(OP_ACT42D0);
        }
    }
    if matches!(stage, Some("main_03-08" | "act12d0_01")) {
        let version = state.version();
        dtnext_rules::act12d6::refresh(state, package, now)?;
        if state.version() != version {
            entry_operation = Some(OP_ACT12D6);
        }
    }
    if stage == Some(dtnext_rules::team_quest::MAIN_ENTRY) {
        let version = state.version();
        team_quest::refresh_player(state, resources, uid, now)?;
        if has_store && state.version() != version {
            entry_operation = Some(OP_TEAM_QUEST);
        }
    }
    if stage == Some(interlock::MAIN_ENTRY)
        && interlock::needs_refresh(state, package, now)
    {
        let version = state.version();
        interlock::refresh(state, package, now)?;
        if state.version() != version {
            entry_operation = Some(OP_INTERLOCK);
        }
    }
    Ok(entry_operation)
}

pub(super) fn start_operation(
    stage: &str,
    package: Option<&Package>,
    now: i64,
    is_retro: bool,
    continuous: bool,
    act24: bool,
) -> u16 {
    match stage {
        _ if continuous => OP_QUEST_BATTLE_START,
        _ if act24 => OP_ACT24SIDE,
        id if interlock::stage_belongs(id) => OP_INTERLOCK,
        id if act12side::is_stage(id) => OP_ACT12SIDE,
        id if act19side::stage_belongs(id) => OP_ACT19SIDE,
        id if act25side::content::stage_belongs(id) => OP_ACT25SIDE,
        id if act32side::stage_belongs(id) => OP_ACT32SIDE,
        id if !is_retro && package.is_some_and(|p| default_activity::stage_open(p, id, now) == Some(true))
            => OP_DEFAULT_ACTIVITY,
        id if package.is_some_and(|p| act9d0::stage_belongs(p, id)) => OP_ACT9D0,
        id if act42side::stage_belongs(id) => OP_ACT42SIDE,
        id if act44side::stage_belongs(id) => OP_ACT44SIDE,
        id if act45side::stage_belongs(id) => OP_ACT45SIDE,
        id if arkodc::stage_belongs(id) => OP_ARKODC,
        id if act55side::stage_belongs(id) => OP_ACT55SIDE,
        id if package.is_some_and(|p| dtnext_rules::mainss::is_stage(p, id)) => OP_MAINSS,
        _ => OP_QUEST_BATTLE_START,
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
