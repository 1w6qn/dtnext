use crate::bindings::PlayerResponse;
use crate::server::{bad_request, resolve_assist_snapshot, PostContext};
use dtnext_contract::request;
use dtnext_shard::player_ops::activity::{Act42D0, Act42D0Command};

pub(crate) async fn battle_start(
    ctx: PostContext<'_>,
    req: request::Act42D0NormalBattleStartRequest,
) -> PlayerResponse {
    if !req.squad.is_null() && !req.squad.is_object() {
        return bad_request();
    }
    let assist_friend = match resolve_assist_snapshot(
        &ctx.state,
        &ctx.uid,
        ctx.clock.server_time_seconds(),
        &req.assist_friend,
    )
    .await
    {
        Ok(snapshot) => snapshot,
        Err(response) => return response,
    };
    ctx.player()
        .execute(Act42D0 {
            activity_id: req.act_id,
            command: Act42D0Command::Start {
                stage_id: req.stage_id,
                challenge: false,
                buffs: req.buffs.unwrap_or_default(),
                squad: req.squad,
                assist_friend,
            },
        })
        .await
}

pub(crate) async fn challenge_start(
    ctx: PostContext<'_>,
    req: request::Act42D0ChallengeBattleStartRequest,
) -> PlayerResponse {
    if !req.squad.is_null() && !req.squad.is_object() {
        return bad_request();
    }
    let assist_friend = match resolve_assist_snapshot(
        &ctx.state,
        &ctx.uid,
        ctx.clock.server_time_seconds(),
        &req.assist_friend,
    )
    .await
    {
        Ok(snapshot) => snapshot,
        Err(response) => return response,
    };
    ctx.player()
        .execute(Act42D0 {
            activity_id: req.act_id,
            command: Act42D0Command::Start {
                stage_id: req.stage_id,
                challenge: true,
                buffs: Vec::new(),
                squad: req.squad,
                assist_friend,
            },
        })
        .await
}

pub(crate) async fn battle_finish(
    ctx: PostContext<'_>,
    req: request::Act42D0NormalBattleFinishRequest,
) -> PlayerResponse {
    if !req.battle_data.is_object() {
        return bad_request();
    }
    ctx.player()
        .execute(Act42D0 {
            activity_id: req.act_id,
            command: Act42D0Command::Finish {
                challenge: false,
                data: req.data,
                battle_data: req.battle_data,
            },
        })
        .await
}

pub(crate) async fn challenge_finish(
    ctx: PostContext<'_>,
    req: request::Act42D0ChallengeBattleFinishRequest,
) -> PlayerResponse {
    if !req.battle_data.is_object() {
        return bad_request();
    }
    ctx.player()
        .execute(Act42D0 {
            activity_id: req.act_id,
            command: Act42D0Command::Finish {
                challenge: true,
                data: req.data,
                battle_data: req.battle_data,
            },
        })
        .await
}

pub(crate) async fn recv_milestone(
    ctx: PostContext<'_>,
    req: request::Act42D0RecvMilestoneRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(Act42D0 {
            activity_id: req.act_id,
            command: Act42D0Command::Claim { milestones: req.milestones },
        })
        .await
}
