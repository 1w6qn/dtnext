use dtnext_contract::request;
use dtnext_shard::player_ops::interlock::{Interlock, InterlockCommand};
use serde_json::Value;

use crate::bindings::PlayerResponse;
use crate::server::{PostContext, bad_request};

crate::bindings::scoped_commands! {
    Interlock(req) { activity_id: req.activity_id, command } {
        milestone: Act1LockGetMilestoneRequest => InterlockCommand::Claim { milestone_id: Some(req.mid) };
        milestone_batch: Act1LockGetMilestoneBatchRequest =>
            InterlockCommand::Claim { milestone_id: None };
        refresh_squad: Act1LockRefreshSquadRequest =>
            InterlockCommand::RefreshSquad { stage_id: req.stage_id };
        set_squad: Act1LockSetSquadRequest =>
            InterlockCommand::SetSquad { stage_id: req.stage_id, squad: req.squad };
        set_defend: Act1LockSetDefendRequest =>
            InterlockCommand::SetDefend { stage_id: req.stage_id, is_defend: req.is_defend };
        battle_start: Act1LockInterlockBattleStartRequest => InterlockCommand::Start {
            stage_id: req.stage_id,
            use_special: req.use_special.unwrap_or_default(),
            practice: false,
            replay: false,
            final_trial: false,
        };
        final_battle_start: Act1LockFinalBattleStartRequest => InterlockCommand::Start {
            stage_id: req.stage_id,
            use_special: req.use_special.unwrap_or_default(),
            practice: req.use_practice_ticket.unwrap_or_default(),
            replay: req.is_replay.unwrap_or_default(),
            final_trial: true,
        };
    }
}

pub(crate) async fn battle_finish(
    ctx: PostContext<'_>,
    req: request::Act1LockInterlockBattleFinishRequest,
) -> PlayerResponse {
    finish(ctx, req.activity_id, req.data, req.battle_data, false).await
}

pub(crate) async fn final_battle_finish(
    ctx: PostContext<'_>,
    req: request::Act1LockFinalBattleFinishRequest,
) -> PlayerResponse {
    finish(ctx, req.activity_id, req.data, req.battle_data, true).await
}

async fn finish(
    ctx: PostContext<'_>,
    activity_id: String,
    data: Option<String>,
    battle_data: Value,
    final_trial: bool,
) -> PlayerResponse {
    let battle_data = match battle_data {
        Value::Null => None,
        data @ Value::Object(_) => Some(data),
        _ => return bad_request(),
    };
    let command = InterlockCommand::Finish {
        data: data.unwrap_or_default(),
        battle_data,
        final_trial,
    };
    ctx.player()
        .execute(Interlock {
            activity_id,
            command,
        })
        .await
}
