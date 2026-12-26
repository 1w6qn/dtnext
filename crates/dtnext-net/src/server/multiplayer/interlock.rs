use dtnext_contract::request;
use dtnext_shard::player_ops::interlock::{Interlock, InterlockCommand};
use serde_json::Value;

use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};

crate::bindings::scoped_commands! {
    contract interlock => Interlock(req) { activity_id: req.activity_id, command } {
        milestone => InterlockCommand::Claim { milestone_id: Some(req.mid) };
        milestone_batch =>
            InterlockCommand::Claim { milestone_id: None };
        refresh_squad =>
            InterlockCommand::RefreshSquad { stage_id: req.stage_id };
        set_squad =>
            InterlockCommand::SetSquad { stage_id: req.stage_id, squad: req.squad };
        set_defend =>
            InterlockCommand::SetDefend { stage_id: req.stage_id, is_defend: req.is_defend };
        battle_start => InterlockCommand::Start {
            stage_id: req.stage_id,
            use_special: req.use_special.unwrap_or_default(),
            practice: false,
            replay: false,
            final_trial: false,
        };
        final_battle_start => InterlockCommand::Start {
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
