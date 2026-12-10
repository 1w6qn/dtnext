use std::convert::Infallible;

use bytes::Bytes;
use http_body_util::Full;
use hyper::Response;

use dtnext_contract::{request, Handler};
use dtnext_clock::Clock;
use dtnext_shard::{ArkOdcCommand, ShardRequest};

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

    let command = match handler {
        Handler::ArkOdcBattleStart => {
            let req = parse!(ArkOdcBattleStartRequest);
            ArkOdcCommand::BattleStart {
                group_id: req.group_id,
                topic_id: req.topic_id,
                stage_id: req.stage_id,
            }
        }
        Handler::ArkOdcBattleFinish => {
            let req = parse!(ArkOdcBattleFinishRequest);
            if !req.battle_data.is_object() {
                return Ok(bad_request());
            }
            ArkOdcCommand::BattleFinish {
                data: req.data,
                battle_data: req.battle_data,
                operation_id: req.operation_id.unwrap_or_default(),
                actor_id: req.actor_id.unwrap_or_default(),
            }
        }
        Handler::ArkOdcSavePosition => {
            let req = parse!(ArkOdcTaskSavePositionRequest);
            let (Some(x), Some(y), Some(z)) = (req.x.as_f64(), req.y.as_f64(), req.z.as_f64()) else {
                return Ok(bad_request());
            };
            ArkOdcCommand::SavePosition {
                group_id: req.group_id,
                topic_id: req.topic_id,
                x,
                y,
                z,
            }
        }
        Handler::ArkOdcTriggerInteraction => {
            let req = parse!(ArkOdcTriggerActionRequest);
            ArkOdcCommand::TriggerInteraction {
                group_id: req.group_id,
                topic_id: req.topic_id,
                operation_id: req.operation_id.unwrap_or_default(),
                actor_id: req.actor_id.unwrap_or_default(),
                avg_id: req.avg_id.filter(|id| !id.is_empty()),
                award_id: req.award_id.filter(|id| !id.is_empty()),
            }
        }
        Handler::ArkOdcRestart => {
            let req = parse!(ArkOdcTaskRestartRequest);
            ArkOdcCommand::Restart {
                group_id: req.group_id,
                topic_id: req.topic_id,
            }
        }
        _ => unreachable!("non-arkodc handler {handler:?}"),
    };

    let out = send_to_shard(state, uid, |reply| ShardRequest::ArkOdc {
        uid: uid.to_owned(),
        now: clock.server_time_seconds(),
        command,
        reply,
    })
    .await;
    Ok(shard_reply(out, status))
}
