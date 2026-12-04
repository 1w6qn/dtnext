use std::convert::Infallible;

use bytes::Bytes;
use http_body_util::Full;
use hyper::Response;

use dtnext_contract::{request, Handler};
use dtnext_core::Clock;
use dtnext_shard::{Act24SideCommand, ShardRequest};

use crate::server::{bad_request, resolve_battle_assist, send_to_shard, shard_reply, social};
use crate::state::ServerState;

pub(in crate::server) async fn dispatch(
    handler: Handler,
    state: &ServerState,
    uid: &str,
    body: &[u8],
    clock: Clock,
    status: u16,
) -> Result<Response<Full<Bytes>>, Infallible> {
    macro_rules! parse {
        ($request:ident) => {{
            let Ok(req) = request::$request::parse(body) else {
                return Ok(bad_request());
            };
            req
        }};
    }

    let now = clock.server_time_seconds();
    let (activity_id, command) = match handler {
        Handler::Act24sideEat => {
            let req = parse!(Act24SideEatRequest);
            (req.activity_id, Act24SideCommand::Eat { meal: req.meal })
        }
        Handler::Act24sideSetTool => {
            let req = parse!(Act24SideSetToolRequest);
            (
                req.activity_id,
                Act24SideCommand::SetTool { tools: req.tools },
            )
        }
        Handler::Act24sideAlchemy => {
            let req = parse!(Act24SideAlchemyRequest);
            let Ok(items) = serde_json::from_value(req.items) else {
                return Ok(bad_request());
            };
            (
                req.activity_id,
                Act24SideCommand::Alchemy {
                    gacha_box: req.gacha_box,
                    items,
                },
            )
        }
        Handler::Act24sideGetHuntCollectRewards => (
            parse!(Act24sideGetHuntWikiRewardRequest).activity_id,
            Act24SideCommand::GetHuntCollectRewards,
        ),
        Handler::Act24sideBattleStart => {
            let req = parse!(Act24sideBattleStartRequest);
            let assist = match resolve_battle_assist(state, uid, &req.assist_friend).await {
                Ok(assist) => assist,
                Err(response) => return Ok(response),
            };
            (
                req.activity_id,
                Act24SideCommand::BattleStart {
                    stage_id: req.stage_id,
                    use_practice_ticket: req.use_practice_ticket.unwrap_or(false),
                    squad: req.squad,
                    assist_friend: assist.assist_friend,
                    provider_uid: assist.provider_uid,
                    provider_is_friend: assist.provider_is_friend,
                    is_replay: req.is_replay.unwrap_or(false),
                },
            )
        }
        Handler::Act24sideBattleFinish => {
            let req = parse!(Act24sideBattleFinishRequest);
            (
                req.activity_id,
                Act24SideCommand::BattleFinish {
                    data: req.data,
                    battle_data: (!req.battle_data.is_null()).then_some(req.battle_data),
                },
            )
        }
        _ => unreachable!("non-act24side handler {handler:?}"),
    };

    let out = send_to_shard(state, uid, |reply| ShardRequest::Act24Side {
        uid: uid.to_owned(),
        now,
        activity_id,
        command,
        reply,
    })
    .await;

    if matches!(handler, Handler::Act24sideBattleFinish)
        && matches!(&out, Some(Ok(_)))
        && social::social_drain(state, uid, now).await.is_err()
    {
        tracing::warn!(uid, "act24side assist credit delivery deferred");
    }
    Ok(shard_reply(out, status))
}
