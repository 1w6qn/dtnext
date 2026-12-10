use dtnext_contract::request;
use dtnext_shard::player_ops::interlock::{Interlock, InterlockCommand};
use serde_json::Value;

use crate::bindings::PlayerResponse;
use crate::server::{PostContext, bad_request};

pub(crate) async fn milestone(
    ctx: PostContext<'_>,
    req: request::Act1LockGetMilestoneRequest,
) -> PlayerResponse {
    let command = InterlockCommand::Claim {
        milestone_id: Some(req.mid),
    };
    ctx.player()
        .execute(Interlock {
            activity_id: req.activity_id,
            command,
        })
        .await
}

pub(crate) async fn milestone_batch(
    ctx: PostContext<'_>,
    req: request::Act1LockGetMilestoneBatchRequest,
) -> PlayerResponse {
    let command = InterlockCommand::Claim { milestone_id: None };
    ctx.player()
        .execute(Interlock {
            activity_id: req.activity_id,
            command,
        })
        .await
}

pub(crate) async fn refresh_squad(
    ctx: PostContext<'_>,
    req: request::Act1LockRefreshSquadRequest,
) -> PlayerResponse {
    let command = InterlockCommand::RefreshSquad {
        stage_id: req.stage_id,
    };
    ctx.player()
        .execute(Interlock {
            activity_id: req.activity_id,
            command,
        })
        .await
}

pub(crate) async fn set_squad(
    ctx: PostContext<'_>,
    req: request::Act1LockSetSquadRequest,
) -> PlayerResponse {
    if !req.squad.is_array() {
        return bad_request();
    }
    let command = InterlockCommand::SetSquad {
        stage_id: req.stage_id,
        squad: req.squad,
    };
    ctx.player()
        .execute(Interlock {
            activity_id: req.activity_id,
            command,
        })
        .await
}

pub(crate) async fn set_defend(
    ctx: PostContext<'_>,
    req: request::Act1LockSetDefendRequest,
) -> PlayerResponse {
    let command = InterlockCommand::SetDefend {
        stage_id: req.stage_id,
        is_defend: req.is_defend,
    };
    ctx.player()
        .execute(Interlock {
            activity_id: req.activity_id,
            command,
        })
        .await
}

pub(crate) async fn battle_start(
    ctx: PostContext<'_>,
    req: request::Act1LockInterlockBattleStartRequest,
) -> PlayerResponse {
    let command = InterlockCommand::Start {
        stage_id: req.stage_id,
        use_special: req.use_special.unwrap_or_default(),
        practice: false,
        replay: false,
        final_trial: false,
    };
    ctx.player()
        .execute(Interlock {
            activity_id: req.activity_id,
            command,
        })
        .await
}

pub(crate) async fn final_battle_start(
    ctx: PostContext<'_>,
    req: request::Act1LockFinalBattleStartRequest,
) -> PlayerResponse {
    let command = InterlockCommand::Start {
        stage_id: req.stage_id,
        use_special: req.use_special.unwrap_or_default(),
        practice: req.use_practice_ticket.unwrap_or_default(),
        replay: req.is_replay.unwrap_or_default(),
        final_trial: true,
    };
    ctx.player()
        .execute(Interlock {
            activity_id: req.activity_id,
            command,
        })
        .await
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
