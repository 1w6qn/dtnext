use std::convert::Infallible;

use bytes::Bytes;
use http_body_util::Full;
use hyper::Response;

use dtnext_contract::{request, Handler};
use dtnext_core::Clock;
use dtnext_shard::{Act35SideCommand, ShardRequest};

use super::{bad_request, send_to_shard, shard_reply};
use crate::state::ServerState;

pub(super) async fn dispatch(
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
        Handler::Act35sideCreate => {
            let req = parse!(CarvingCreateGameRequest);
            (
                req.activity_id,
                Act35SideCommand::Create {
                    challenge_id: req.challenge_id,
                },
            )
        }
        Handler::Act35sideToBuy => (
            parse!(CarvingShopToBuyRequest).activity_id,
            Act35SideCommand::ToBuy,
        ),
        Handler::Act35sideRefreshShop => (
            parse!(CarvingRefreshShopRequest).activity_id,
            Act35SideCommand::RefreshShop,
        ),
        Handler::Act35sideBuyCard => {
            let req = parse!(CarvingShopBuyCardRequest);
            (
                req.activity_id,
                Act35SideCommand::BuyCard { slot: req.slot },
            )
        }
        Handler::Act35sideBuySlot => (
            parse!(CarvingShopBuySlotRequest).activity_id,
            Act35SideCommand::BuySlot,
        ),
        Handler::Act35sideToProcess => (
            parse!(CarvingShopToProcessRequest).activity_id,
            Act35SideCommand::ToProcess,
        ),
        Handler::Act35sideProcess => {
            let req = parse!(CarvingProcessRequest);
            (
                req.activity_id,
                Act35SideCommand::Process { cards: req.cards },
            )
        }
        Handler::Act35sideNextRound => (
            parse!(CarvingNextRoundRequest).activity_id,
            Act35SideCommand::NextRound,
        ),
        Handler::Act35sideSettle => (
            parse!(CarvingSettleRequest).activity_id,
            Act35SideCommand::Settle,
        ),
        _ => unreachable!("non-act35side handler {handler:?}"),
    };

    let out = send_to_shard(state, uid, |reply| ShardRequest::Act35Side {
        uid: uid.to_owned(),
        now: clock.server_time_seconds(),
        activity_id,
        command,
        reply,
    })
    .await;
    Ok(shard_reply(out, status))
}
