use std::convert::Infallible;

use bytes::Bytes;
use dtnext_contract::{request, Handler};
use dtnext_clock::Clock;
use dtnext_shard::{InterlockCommand, ShardRequest};
use http_body_util::Full;
use hyper::Response;
use serde_json::Value;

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

    let (activity_id, command) = match handler {
        Handler::InterlockMilestone => {
            let req = parse!(Act1LockGetMilestoneRequest);
            (
                req.activity_id,
                InterlockCommand::Claim {
                    milestone_id: Some(req.mid),
                },
            )
        }
        Handler::InterlockMilestoneBatch => {
            let req = parse!(Act1LockGetMilestoneBatchRequest);
            (
                req.activity_id,
                InterlockCommand::Claim { milestone_id: None },
            )
        }
        Handler::InterlockRefreshSquad => {
            let req = parse!(Act1LockRefreshSquadRequest);
            (
                req.activity_id,
                InterlockCommand::RefreshSquad {
                    stage_id: req.stage_id,
                },
            )
        }
        Handler::InterlockSetSquad => {
            let req = parse!(Act1LockSetSquadRequest);
            if !req.squad.is_array() {
                return Ok(bad_request());
            }
            (
                req.activity_id,
                InterlockCommand::SetSquad {
                    stage_id: req.stage_id,
                    squad: req.squad,
                },
            )
        }
        Handler::InterlockSetDefend => {
            let req = parse!(Act1LockSetDefendRequest);
            (
                req.activity_id,
                InterlockCommand::SetDefend {
                    stage_id: req.stage_id,
                    is_defend: req.is_defend,
                },
            )
        }
        Handler::InterlockBattleStart => {
            let req = parse!(Act1LockInterlockBattleStartRequest);
            (
                req.activity_id,
                InterlockCommand::Start {
                    stage_id: req.stage_id,
                    use_special: req.use_special.unwrap_or_default(),
                    practice: false,
                    replay: false,
                    final_trial: false,
                },
            )
        }
        Handler::InterlockFinalBattleStart => {
            let req = parse!(Act1LockFinalBattleStartRequest);
            (
                req.activity_id,
                InterlockCommand::Start {
                    stage_id: req.stage_id,
                    use_special: req.use_special.unwrap_or_default(),
                    practice: req.use_practice_ticket.unwrap_or_default(),
                    replay: req.is_replay.unwrap_or_default(),
                    final_trial: true,
                },
            )
        }
        Handler::InterlockBattleFinish | Handler::InterlockFinalBattleFinish => {
            let final_trial = matches!(handler, Handler::InterlockFinalBattleFinish);
            let (activity_id, data, battle_data) = if final_trial {
                let req = parse!(Act1LockFinalBattleFinishRequest);
                (req.activity_id, req.data, req.battle_data)
            } else {
                let req = parse!(Act1LockInterlockBattleFinishRequest);
                (req.activity_id, req.data, req.battle_data)
            };
            let battle_data = match battle_data {
                Value::Null => None,
                data @ Value::Object(_) => Some(data),
                _ => return Ok(bad_request()),
            };
            (
                activity_id,
                InterlockCommand::Finish {
                    data: data.unwrap_or_default(),
                    battle_data,
                    final_trial,
                },
            )
        }
        _ => unreachable!("non-INTERLOCK handler {handler:?}"),
    };
    let out = send_to_shard(state, uid, |reply| ShardRequest::Interlock {
        uid: uid.to_owned(),
        now: clock.server_time_seconds(),
        activity_id,
        command,
        reply,
    })
    .await;
    Ok(shard_reply(out, status))
}
