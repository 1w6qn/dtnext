use crate::bindings::PlayerResponse;
use crate::server::{
    bad_request, finish_battle_reply, resolve_battle_assist, send_to_shard, PostContext,
};
use dtnext_contract::request;
use dtnext_shard::player_ops::side_story::{Act24Side, Act24SideCommand};

crate::bindings::player_commands! {
    eat(req: request::Act24SideEatRequest) => Act24Side {
        activity_id: req.activity_id,
        command: Act24SideCommand::Eat { meal: req.meal },
    };
    set_tool(req: request::Act24SideSetToolRequest) => Act24Side {
        activity_id: req.activity_id,
        command: Act24SideCommand::SetTool { tools: req.tools },
    };
}

pub(crate) async fn alchemy(
    ctx: PostContext<'_>,
    req: request::Act24SideAlchemyRequest,
) -> PlayerResponse {
    let Ok(items) = serde_json::from_value(req.items) else {
        return bad_request();
    };
    ctx.player()
        .execute(Act24Side {
            activity_id: req.activity_id,
            command: Act24SideCommand::Alchemy { gacha_box: req.gacha_box, items },
        })
        .await
}

crate::bindings::player_commands! {
    get_hunt_collect_rewards(req: request::Act24sideGetHuntWikiRewardRequest) => Act24Side {
        activity_id: req.activity_id,
        command: Act24SideCommand::GetHuntCollectRewards,
    };
}

pub(crate) async fn battle_start(
    ctx: PostContext<'_>,
    req: request::Act24sideBattleStartRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let assist = match resolve_battle_assist(&ctx.state, &ctx.uid, player.now, &req.assist_friend).await
    {
        Ok(assist) => assist,
        Err(response) => return response,
    };
    if assist.native_assist.as_ref().is_some_and(|a| a.stale) { return bad_request(); }
    player
        .execute(Act24Side {
            activity_id: req.activity_id,
            command: Act24SideCommand::BattleStart {
                stage_id: req.stage_id,
                use_practice_ticket: req.use_practice_ticket.unwrap_or(false),
                squad: req.squad,
                assist_friend: assist.assist_friend,
                provider_uid: assist.provider_uid,
                provider_is_friend: assist.provider_is_friend,
                is_replay: req.is_replay.unwrap_or(false),
            },
        })
        .await
}

pub(crate) async fn battle_finish(
    ctx: PostContext<'_>,
    req: request::Act24sideBattleFinishRequest,
) -> PlayerResponse {
    let now = ctx.clock.server_time_seconds();
    let out = send_to_shard(
        &ctx.state,
        &ctx.uid,
        now,
        Act24Side {
            activity_id: req.activity_id,
            command: Act24SideCommand::BattleFinish {
                data: req.data,
                battle_data: (!req.battle_data.is_null()).then_some(req.battle_data),
            },
        },
    )
    .await;
    finish_battle_reply(&ctx.state, &ctx.uid, now, out, ctx.endpoint.status, "act24side").await
}
