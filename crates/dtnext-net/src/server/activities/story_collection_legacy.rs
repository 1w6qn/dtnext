use std::convert::Infallible;

use bytes::Bytes;
use dtnext_contract::{Handler, request};
use dtnext_clock::Clock;
use dtnext_shard::{ShardRequest, StoryCollectionLegacyCommand};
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
    macro_rules! parse {
        ($request:ident) => {{
            let Ok(parsed) = request::$request::parse(body) else {
                return Ok(bad_request());
            };
            parsed
        }};
    }

    let (activity_id, command) = match handler {
        Handler::StoryCollectionLegacyGetReward => {
            let req = parse!(Act4D0MileStoneRequest);
            (
                req.activity_id,
                StoryCollectionLegacyCommand::ClaimReward {
                    reward_id: req.reward_id,
                },
            )
        }
        Handler::StoryCollectionLegacyUnlockStory => {
            let req = parse!(Act4D0UnlockStoryRequest);
            (
                req.activity_id,
                StoryCollectionLegacyCommand::UnlockStory {
                    reward_id: req.reward_id,
                },
            )
        }
        Handler::StoryCollectionLegacyFinishStory => {
            let req = parse!(Act4D0FinishStoryRequest);
            (
                req.activity_id,
                StoryCollectionLegacyCommand::FinishStory {
                    story_id: req.story_id,
                },
            )
        }
        _ => unreachable!("non-story-collection-legacy handler {handler:?}"),
    };
    let result = send_to_shard(state, uid, |reply| ShardRequest::StoryCollectionLegacy {
        uid: uid.to_owned(),
        now: clock.server_time_seconds(),
        activity_id,
        command,
        reply,
    })
    .await;
    Ok(shard_reply(result, status))
}
