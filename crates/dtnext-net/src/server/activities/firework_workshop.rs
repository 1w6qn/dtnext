use std::convert::Infallible;

use bytes::Bytes;
use dtnext_clock::Clock;
use dtnext_contract::{request, Handler};
use dtnext_shard::{FireworkWorkshopCommand, ShardRequest};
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
    let command = match handler {
        Handler::FireworkChangeAnimal => {
            let Ok(request) = request::FireworkChangeAnimalRequest::parse(body) else {
                return Ok(bad_request());
            };
            FireworkWorkshopCommand::ChangeAnimal(request.animal)
        }
        Handler::FireworkSavePlateSlots => {
            let Ok(request) = request::FireworkSavePlateSlotRequest::parse(body) else {
                return Ok(bad_request());
            };
            let Ok(slots) = serde_json::from_value(request.slots) else {
                return Ok(bad_request());
            };
            FireworkWorkshopCommand::SaveSlots(slots)
        }
        _ => unreachable!("non-workshop handler {handler:?}"),
    };
    let out = send_to_shard(state, uid, |reply| ShardRequest::FireworkWorkshop {
        uid: uid.to_owned(),
        now: clock.server_time_seconds(),
        command,
        reply,
    }).await;
    Ok(shard_reply(out, status))
}
