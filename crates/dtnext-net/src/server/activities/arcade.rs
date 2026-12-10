use std::convert::Infallible;

use bytes::Bytes;
use http_body_util::Full;
use hyper::Response;

use dtnext_contract::{request, Handler};
use dtnext_clock::Clock;
use dtnext_shard::{Act12SideCommand, ArcadeCommand, ShardRequest};

use super::act12side;
use crate::server::{bad_request, send_to_shard, shard_reply, start_battle_assist};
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

    let command = match handler {
        Handler::ActivityArcadeBattleStart => {
            let req = parse!(ArcadeStartBattleRequest);
            let assist_friend = start_battle_assist(&req.assist_friend);
            if !req.assist_friend.is_null() && assist_friend.is_none() {
                return Ok(bad_request());
            }
            ArcadeCommand::Start {
                activity_id: req.activity_id,
                stage_id: req.stage_id,
                squad: req.squad,
                assist_friend,
            }
        }
        Handler::ActivityArcadeBattleFinish => {
            let req = parse!(ArcadeFinishBattleRequest);
            ArcadeCommand::Finish {
                activity_id: req.activity_id,
                data: req.data,
                battle_data: req.battle_data,
            }
        }
        Handler::ActivityRewardMilestone => {
            let req = parse!(ActivityRewardMilestoneRequest);
            ArcadeCommand::Claim {
                activity_id: req.activity_id,
                milestone_id: Some(req.milestone_id),
            }
        }
        Handler::ActivityRewardAllMilestone => {
            let req = parse!(ActivityRewardAllMilestoneRequest);
            ArcadeCommand::Claim {
                activity_id: req.activity_id,
                milestone_id: None,
            }
        }
        _ => unreachable!("non-arcade handler {handler:?}"),
    };

    let command = match command {
        ArcadeCommand::Claim {
            activity_id,
            milestone_id,
        } if matches!(activity_id.as_str(), "act12side" | "act12sre") => {
            return act12side::send_command(
                state,
                uid,
                clock,
                status,
                Act12SideCommand::ClaimMilestone {
                    activity_id,
                    milestone_id,
                },
            )
            .await;
        }
        command => command,
    };
    let out = send_to_shard(state, uid, |reply| ShardRequest::Arcade {
        uid: uid.to_owned(),
        now: clock.server_time_seconds(),
        command,
        reply,
    })
    .await;
    Ok(shard_reply(out, status))
}
