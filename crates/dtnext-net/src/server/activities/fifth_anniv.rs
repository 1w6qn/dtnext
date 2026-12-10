use std::convert::Infallible;

use bytes::Bytes;
use dtnext_contract::{request, Handler};
use dtnext_clock::Clock;
use dtnext_rules::fifth_anniv::{ArchiveClaim, Command, ExploreCommand};
use dtnext_shard::ShardRequest;
use http_body_util::Full;
use hyper::Response;

use crate::server::{bad_request, send_to_shard, shard_reply};
use crate::state::ServerState;

fn decode(handler: Handler, body: &[u8]) -> Option<Command> {
    Some(match handler {
        Handler::FifthAnnivArchiveEnter => {
            let req = request::MissionArchiveClaimEntryRewardRequest::parse(body).ok()?;
            Command::Archive {
                topic_id: req.topic_id,
                claim: ArchiveClaim::Entry,
            }
        }
        Handler::FifthAnnivArchiveClaim => {
            let req = request::MissionArchiveClaimNodeRewardRequest::parse(body).ok()?;
            Command::Archive {
                topic_id: req.topic_id,
                claim: ArchiveClaim::Node(req.node_id),
            }
        }
        Handler::FifthAnnivExploreSingle => {
            let req = request::ExploreClaimSingleMissionRequest::parse(body).ok()?;
            Command::Explore(ExploreCommand::ClaimMission(req.id))
        }
        Handler::FifthAnnivExploreAll => {
            let req = request::ExploreClaimAllMissionRequest::parse(body).ok()?;
            Command::Explore(ExploreCommand::ClaimMissions(req.id_list))
        }
        Handler::FifthAnnivExploreInit => {
            let req = request::ExploreSelectInitGroupRequest::parse(body).ok()?;
            Command::Explore(ExploreCommand::SelectGroup {
                group_id: req.group_id,
                heritage: req.heritage,
            })
        }
        Handler::FifthAnnivExploreEvent => {
            let req = request::ExploreSelectEventOptionRequest::parse(body).ok()?;
            Command::Explore(ExploreCommand::SelectEvent {
                index: usize::try_from(req.index).ok()?,
            })
        }
        Handler::FifthAnnivExploreTarget => {
            let req = request::ExploreSelectTargetOptionRequest::parse(body).ok()?;
            Command::Explore(ExploreCommand::SelectTarget {
                index: usize::try_from(req.index).ok()?,
            })
        }
        Handler::FifthAnnivExplorePass => {
            request::ExploreConfirmPassTargetRequest::parse(body).ok()?;
            Command::Explore(ExploreCommand::ConfirmPassTarget)
        }
        Handler::FifthAnnivExploreSettle => {
            request::ExploreSettleGameRequest::parse(body).ok()?;
            Command::Explore(ExploreCommand::Settle)
        }
        Handler::FifthAnnivExploreGiveUp => {
            request::ExploreGiveUpGameRequest::parse(body).ok()?;
            Command::Explore(ExploreCommand::GiveUp)
        }
        _ => return None,
    })
}

pub(in crate::server) async fn dispatch(
    handler: Handler,
    state: &ServerState,
    uid: &str,
    body: &[u8],
    clock: Clock,
    status: u16,
) -> Result<Response<Full<Bytes>>, Infallible> {
    let Some(command) = decode(handler, body) else {
        return Ok(bad_request());
    };
    let now = clock.server_time_seconds();
    let out = send_to_shard(state, uid, |reply| ShardRequest::FifthAnniv {
        uid: uid.to_owned(),
        now,
        command,
        reply,
    })
    .await;
    Ok(shard_reply(out, status))
}
