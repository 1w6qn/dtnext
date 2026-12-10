use std::convert::Infallible;

use bytes::Bytes;
use dtnext_contract::{request, Handler};
use dtnext_clock::Clock;
use dtnext_shard::{Act17SideCommand as Command, Act17SideTechBranch, ShardRequest};
use http_body_util::Full;
use hyper::Response;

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
    let Some((group_id, command)) = parse(handler, body) else {
        return Ok(bad_request());
    };
    let out = send_to_shard(state, uid, |reply| ShardRequest::Act17Side {
        uid: uid.to_owned(),
        now: clock.server_time_seconds(),
        group_id,
        command,
        reply,
    })
    .await;
    Ok(shard_reply(out, status))
}

fn parse(handler: Handler, body: &[u8]) -> Option<(String, Command)> {
    Some(match handler {
        Handler::DeepSeaPlace => {
            let req = request::DeepSeaDiscoverPlaceRequest::parse(body).ok()?;
            (
                req.group_id,
                Command::Discover {
                    place: req.place_id,
                },
            )
        }
        Handler::DeepSeaNode => {
            let req = request::DeepSeaActivateNodeRequest::parse(body).ok()?;
            (
                req.group_id,
                Command::Node {
                    place: req.place_id,
                    node: req.node_id,
                },
            )
        }
        Handler::DeepSeaStory => {
            let req = request::DeepSeaCompleteStoryRequest::parse(body).ok()?;
            (
                req.group_id,
                Command::Story {
                    place: req.place_id,
                    node: req.node_id,
                    story: req.story_key,
                },
            )
        }
        Handler::DeepSeaTreasure => {
            let req = request::DeepSeaOpenTreasureRequest::parse(body).ok()?;
            (
                req.group_id,
                Command::Treasure {
                    place: req.place_id,
                    node: req.node_id,
                    treasure: req.treasure_id,
                },
            )
        }
        Handler::DeepSeaTechTreeUnlock => {
            let req = request::DeepSeaUnlockTechTreeRequest::parse(body).ok()?;
            (
                req.group_id,
                Command::UnlockTech {
                    place: req.place_id,
                    node: req.node_id,
                    tech: req.tech_tree_id,
                },
            )
        }
        Handler::DeepSeaTechTreeActive => {
            let req = request::DeepSeaActiveTechTreeRequest::parse(body).ok()?;
            (
                req.group_id,
                Command::ActivateTech {
                    tech: req.tech_tree_id,
                },
            )
        }
        Handler::DeepSeaChoice => {
            let req = request::DeepSeaSelectChoiceRequest::parse(body).ok()?;
            (
                req.group_id,
                Command::Choice {
                    place: req.place_id,
                    node: req.node_id,
                    index: usize::try_from(req.choice_idx).ok()?,
                },
            )
        }
        Handler::DeepSeaEvent => {
            let req = request::DeepSeaReadEventRequest::parse(body).ok()?;
            (
                req.group_id,
                Command::Event {
                    place: req.place_id,
                    node: req.node_id,
                    event: req.event_id,
                },
            )
        }
        Handler::DeepSeaBranch => {
            let req = request::DeepSeaChangeTechBranchRequest::parse(body).ok()?;
            let branches: Vec<Act17SideTechBranch> = serde_json::from_value(req.branches).ok()?;
            (req.group_id, Command::Branches { branches })
        }
        _ => unreachable!("non-deepSea handler {handler:?}"),
    })
}
