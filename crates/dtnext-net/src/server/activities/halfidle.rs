use std::convert::Infallible;

use bytes::Bytes;
use dtnext_contract::{request, Handler};
use dtnext_clock::Clock;
use dtnext_rules::halfidle::{Action, Upgrade};
use dtnext_shard::ShardRequest;
use http_body_util::Full;
use hyper::Response;
use serde_json::json;

use crate::server::{bad_request, resolve_assist_snapshot, send_to_shard, shard_reply};
use crate::state::ServerState;

macro_rules! parse {
    ($request:ident, $body:expr) => {
        match request::$request::parse($body) {
            Ok(request) => request,
            Err(_) => return Ok(bad_request()),
        }
    };
}

pub(in crate::server) async fn dispatch(
    handler: Handler,
    state: &ServerState,
    uid: &str,
    body: &[u8],
    clock: Clock,
    status: u16,
) -> Result<Response<Full<Bytes>>, Infallible> {
    let (activity_id, command) = match handler {
        Handler::HalfidleBattleStart => {
            let r = parse!(Act1VHalfIdleBattleStartRequest, body);
            (
                r.activity_id,
                Action::Start {
                    stage: r.stage_id,
                    slots: r.slots,
                    traps: r.traps,
                },
            )
        }
        Handler::HalfidleBattleFinish => {
            let r = parse!(Act1VHalfIdleBattleFinishRequest, body);
            (
                r.activity_id,
                Action::Finish {
                    data: r.data,
                    stats: r.battle_data,
                    settlement: r.halfidle_data,
                },
            )
        }
        Handler::HalfidleRefreshProduct => {
            let r = parse!(Act1VHalfIdleRefreshRequest, body);
            (r.activity_id, Action::RefreshProduct)
        }
        Handler::HalfidleHarvest => {
            let r = parse!(Act1VHalfIdleHarvestRequest, body);
            (r.activity_id, Action::Harvest)
        }
        Handler::HalfidleUnlockTech => {
            let r = parse!(Act1VHalfIdleUnlockTechRequest, body);
            (r.activity_id, Action::UnlockTech(r.tech_id))
        }
        Handler::HalfidleRecruitNormal => {
            let r = parse!(Act1VHalfIdleRecruitNormalRequest, body);
            (
                r.activity_id,
                Action::RecruitNormal {
                    pool: r.pool_id,
                    count: r.count,
                },
            )
        }
        Handler::HalfidleRecruitDirect => {
            let r = parse!(Act1VHalfIdleRecruitDirectRequest, body);
            (
                r.activity_id,
                Action::RecruitDirect {
                    pool: r.pool_id,
                    character: r.char_id,
                },
            )
        }
        Handler::HalfidleUpgradeChar => {
            let r = parse!(Act1VHalfIdleCharUpgradeLevelRequest, body);
            (
                r.activity_id,
                Action::Upgrade {
                    character: r.char_id,
                    target: r.dest_lvl,
                    kind: Upgrade::Level,
                },
            )
        }
        Handler::HalfidleUpgradeSkill => {
            let r = parse!(Act1VHalfIdleCharUpgradeSkillRequest, body);
            (
                r.activity_id,
                Action::Upgrade {
                    character: r.char_id,
                    target: r.dest_lvl,
                    kind: Upgrade::Skill,
                },
            )
        }
        Handler::HalfidleEvolveChar => {
            let r = parse!(Act1VHalfIdleCharUpgradeEliteRequest, body);
            (
                r.activity_id,
                Action::Upgrade {
                    character: r.char_id,
                    target: r.dest_evolve_phase,
                    kind: Upgrade::Evolve,
                },
            )
        }
        Handler::HalfidleReplaceRate => {
            let r = parse!(Act1VHalfIdleReplaceIncomeRequest, body);
            if !matches!(r.replace, 0 | 1) {
                return Ok(bad_request());
            }
            (
                r.activity_id,
                Action::ReplaceRate {
                    stage: r.stage_id,
                    replace: r.replace == 1,
                },
            )
        }
        Handler::HalfidleSetAssistChar => {
            let r = parse!(Act1VHalfIdleSetAssistRequest, body);
            let snapshot = match resolve_assist_snapshot(state, uid, &r.assist_friend).await {
                Ok(snapshot) => snapshot,
                Err(response) => return Ok(response),
            };
            let friend = if snapshot.is_null() {
                snapshot
            } else {
                json!({"assistChar": snapshot})
            };
            (
                r.activity_id,
                Action::SetAssist {
                    index: r.index,
                    friend,
                },
            )
        }
        _ => unreachable!("non-halfidle handler {handler:?}"),
    };
    let out = send_to_shard(state, uid, |reply| ShardRequest::Halfidle {
        uid: uid.to_owned(),
        now: clock.server_time_seconds(),
        activity_id,
        command,
        reply,
    })
    .await;
    Ok(shard_reply(out, status))
}
