use std::convert::Infallible;

use bytes::Bytes;
use http_body_util::Full;
use hyper::Response;

use dtnext_contract::{Handler, request};
use dtnext_clock::Clock;
use dtnext_shard::{Act21SideCommand, ShardRequest};

use crate::server::{bad_request, send_to_shard, shard_reply};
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
            let Ok(parsed) = request::$request::parse(body) else {
                return Ok(bad_request());
            };
            parsed
        }};
    }

    let (group_id, command) = match handler {
        Handler::SiracusaMapAvgItemCardGain => {
            let req = parse!(SiracusaMapAvgItemCardGainRequest);
            (
                req.group_id,
                Act21SideCommand::AvgItemCardGain {
                    task_id: req.task_id,
                    item_card_id: req.item_card_id,
                },
            )
        }
        Handler::SiracusaMapAvgOptionSelect => {
            let req = parse!(SiracusaMapAvgOptionSelectRequest);
            (
                req.group_id,
                Act21SideCommand::AvgOptionSelect {
                    task_id: req.task_id,
                    option_id: req.option_id,
                },
            )
        }
        Handler::SiracusaMapAvgTaskFinish => {
            let req = parse!(SiracusaMapAvgTaskFinishRequest);
            (
                req.group_id,
                Act21SideCommand::AvgTaskFinish {
                    task_id: req.task_id,
                },
            )
        }
        Handler::SiracusaMapCardSelect => {
            let req = parse!(SiracusaMapCharCardSelectRequest);
            (
                req.group_id,
                Act21SideCommand::CardSelect {
                    card_id: req.card_id.unwrap_or_default(),
                },
            )
        }
        Handler::SiracusaMapOperaCommentLike => {
            let req = parse!(SiracusaMapOperaCommentLikeRequest);
            (
                req.group_id,
                Act21SideCommand::OperaCommentLike {
                    opera_id: req.opera_id,
                    comment_id: req.comment_id,
                },
            )
        }
        Handler::SiracusaMapTaskRingGainReward => {
            let req = parse!(SiracusaTaskRingGainRewardRequest);
            (
                req.group_id,
                Act21SideCommand::TaskRingGainReward {
                    task_ring_id: req.task_ring_id,
                },
            )
        }
        _ => unreachable!("non-siracusa-map handler {handler:?}"),
    };
    let out = send_to_shard(state, uid, |reply| ShardRequest::Act21Side {
        uid: uid.to_owned(),
        now: clock.server_time_seconds(),
        group_id,
        command,
        reply,
    })
    .await;
    Ok(shard_reply(out, status))
}
