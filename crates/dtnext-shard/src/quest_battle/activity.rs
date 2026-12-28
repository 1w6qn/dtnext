use super::*;
use crate::activities::refresh;
use crate::resources::ShardResources;
use crate::persist::*;
use dtnext_rules::{
    act5d0, act9d0, act12side, act19side, act21side, act25side, act27side, act29side, act32side,
    act36side, act38side, act42side, act44side, act45side, act46side, act54side, act55side,
    arkodc, default_activity, interlock, story_collection,
};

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
}

pub(super) enum Phase<'a> {
    Start {
        stage: &'a str,
        retro: bool,
    },
    Finish {
        activities: &'a BattleActivities,
        outcome: &'a StandardBattleFinishOutcome,
        has_store: bool,
    },
}

pub(super) fn operation(
    phase: Phase<'_>,
    package: Option<&Package>,
    now: i64,
    aggregate: bool,
    act24: bool,
) -> u16 {
    use Phase::{Finish, Start};
    let (stage, cleared, ordinary) = match phase {
        Start { stage, .. } => (Some(stage), false, OP_QUEST_BATTLE_START),
        Finish { outcome, .. } => (
            outcome.stage_id.as_deref(),
            !outcome.is_practice && outcome.complete_state >= 2,
            OP_QUEST_BATTLE_FINISH,
        ),
    };
    let entry = |id: &str| package.filter(|_| cleared && stage == Some(id));
    match phase {
        _ if aggregate => ordinary,
        _ if act24 => OP_ACT24SIDE,
        Finish { activities, .. } if activities.default_activity_finished => OP_DEFAULT_ACTIVITY,
        _ if stage.is_some_and(interlock::stage_belongs) => OP_INTERLOCK,
        Finish { outcome, .. } if outcome.act36side_entered || stage.is_some_and(act36side::is_stage)
            => OP_ACT36SIDE,
        _ if stage.is_some_and(act12side::is_stage) => OP_ACT12SIDE,
        Finish { .. } if stage.is_some_and(act5d0::stage_belongs)
            || entry(act5d0::MAIN_ENTRY).is_some_and(|p| act5d0::edition_at(p, now, true).is_some())
            => OP_ACT5D0,
        _ if stage.is_some_and(act19side::stage_belongs)
            || entry(act19side::MAIN_ENTRY).is_some_and(|p| act19side::has_activity(p, now))
            => OP_ACT19SIDE,
        _ if stage.is_some_and(act25side::content::stage_belongs) => OP_ACT25SIDE,
        Finish { .. } if stage.is_some_and(act29side::stage_belongs) => OP_ACT29SIDE,
        _ if stage.is_some_and(act32side::stage_belongs)
            || entry(act32side::MAIN_ENTRY).is_some_and(|p| act32side::rewarding(p, now))
            => OP_ACT32SIDE,
        Start { stage, retro: false }
            if package.is_some_and(|p| default_activity::stage_open(p, stage, now) == Some(true))
            => OP_DEFAULT_ACTIVITY,
        Start { stage, .. } if package.is_some_and(|p| act9d0::stage_belongs(p, stage)) => OP_ACT9D0,
        Finish { .. } if stage.is_some_and(|id| act38side::stage_belongs(id) || id == act38side::MAIN_ENTRY)
            => OP_ACT38SIDE,
        _ if stage.is_some_and(act42side::stage_belongs) => OP_ACT42SIDE,
        _ if stage.is_some_and(act44side::stage_belongs) => OP_ACT44SIDE,
        Finish { activities, .. } if activities.outer_open.is_some() || stage.is_some_and(act46side::stage_belongs)
            => OP_ACT46SIDE,
        _ if stage.is_some_and(act45side::stage_belongs)
            || entry(act45side::MAIN_ENTRY).is_some_and(|p| act45side::active(p, now, true))
            => OP_ACT45SIDE,
        Finish { outcome, .. } if outcome.tarot.changed || stage.is_some_and(act54side::stage_belongs)
            => OP_ACT54SIDE,
        _ if stage.is_some_and(arkodc::stage_belongs)
            || entry(arkodc::MAIN_STAGE).is_some_and(|p| arkodc::rewarding(p, now))
            => OP_ARKODC,
        _ if stage.is_some_and(act55side::stage_belongs) => OP_ACT55SIDE,
        Start { stage, .. } if package.is_some_and(|p| dtnext_rules::mainss::is_stage(p, stage)) => OP_MAINSS,
        Start { .. } => ordinary,
        Finish { .. } if package.zip(stage).is_some_and(|(p, id)| {
            act9d0::stage_belongs(p, id) || (cleared && act9d0::entry_clear(p, id, now))
        }) => OP_ACT9D0,
        Finish { outcome, .. } if outcome.fifth_anniv_settled => OP_FIFTH_ANNIV,
        Finish { outcome, .. } if outcome.year5_settled || stage.is_some_and(act21side::stage_belongs) => ordinary,
        Finish { activities, .. } if activities.volcano => OP_ACT27SIDE,
        Finish { outcome, .. } if outcome.story_collection
            || package.zip(stage).is_some_and(|(p, id)| story_collection::stage_belongs(p, id))
            => OP_STORY_COLLECTION,
        Finish { outcome, activities, has_store } => match activities.entry_operation {
            Some(op) => op,
            None if outcome.mainss && has_store => OP_MAINSS,
            None if outcome.mainline_bp && has_store => OP_MAINLINE_BP,
            None if outcome.main_buff => OP_MAIN_BUFF,
            None => ordinary,
        },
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
    // 最后一次实际修改决定本次操作码，组队任务和联锁竞赛在其他解锁之后执行。
    for entry in refresh::entry_unlocks() {
        entry_operation = entry.unlock(state, package, now, outcome)?.or(entry_operation);
    }
    if outcome.stage_id.as_deref() == Some(dtnext_rules::team_quest::MAIN_ENTRY) {
        let version = state.version();
        team_quest::refresh_player(state, resources, uid, now)?;
        if has_store && state.version() != version {
            entry_operation = Some(OP_TEAM_QUEST);
        }
    }
    Ok(refresh::INTERLOCK.unlock(state, package, now, outcome)?.or(entry_operation))
}
