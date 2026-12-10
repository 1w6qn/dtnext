use std::convert::Infallible;

use bytes::Bytes;
use dtnext_contract::{request, Handler};
use dtnext_clock::Clock;
use dtnext_shard::{BossRushCommand, ShardRequest};
use http_body_util::Full;
use hyper::Response;

use crate::server::{bad_request, resolve_assist_snapshot, send_to_shard, shard_reply};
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
        Handler::BossRushBattleStart => {
            let req = parse!(BossRushStartBattleRequest);
            if !req.own_slots.is_array() {
                return Ok(bad_request());
            }
            let assist_friend = match resolve_assist_snapshot(state, uid, &req.assist_friend).await
            {
                Ok(assist_friend) => assist_friend,
                Err(response) => return Ok(response),
            };
            (
                req.activity_id,
                BossRushCommand::Start {
                    stage_id: req.stage_id,
                    team_id: req.team_id.unwrap_or_default(),
                    own_slots: req.own_slots,
                    assist_friend,
                },
            )
        }
        Handler::BossRushBattleFinish => {
            let req = parse!(BossRushFinishBattleRequest);
            if !req.battle_data.is_object() {
                return Ok(bad_request());
            }
            (
                req.activity_id,
                BossRushCommand::Finish {
                    data: req.data,
                    battle_data: req.battle_data,
                },
            )
        }
        Handler::BossRushRelicSelect => {
            let req = parse!(BossRushRelicSelectRequest);
            (
                req.activity_id,
                BossRushCommand::SelectRelic {
                    relic_id: req.relic_id,
                },
            )
        }
        Handler::BossRushRelicUpgrade => {
            let req = parse!(BossRushRelicUpgradeRequest);
            (
                req.activity_id,
                BossRushCommand::UpgradeRelic {
                    relic_id: req.relic_id,
                },
            )
        }
        _ => unreachable!("non-BossRush handler {handler:?}"),
    };
    let out = send_to_shard(state, uid, |reply| ShardRequest::BossRush {
        uid: uid.to_owned(),
        now: clock.server_time_seconds(),
        activity_id,
        command,
        reply,
    })
    .await;
    Ok(shard_reply(out, status))
}
