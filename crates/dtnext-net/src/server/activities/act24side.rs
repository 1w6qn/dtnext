use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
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
    ctx.start_battle_with_assist(&req.assist_friend, |assist| {
        Act24Side {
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
        }
    })
    .await
}

pub(crate) async fn battle_finish(
    ctx: PostContext<'_>,
    req: request::Act24sideBattleFinishRequest,
) -> PlayerResponse {
    ctx.finish_battle(
        "act24side",
        Act24Side {
            activity_id: req.activity_id,
            command: Act24SideCommand::BattleFinish {
                data: req.data,
                battle_data: (!req.battle_data.is_null()).then_some(req.battle_data),
            },
        },
    )
    .await
}
