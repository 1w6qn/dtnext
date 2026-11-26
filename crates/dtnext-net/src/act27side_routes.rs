use std::convert::Infallible;

use bytes::Bytes;
use http_body_util::Full;
use hyper::Response;

use dtnext_contract::{request, Handler};
use dtnext_core::Clock;
use dtnext_shard::{Act27SideCommand as Action, ShardRequest};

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
        Handler::Act27sideNextDay => (parse!(GroceryNextDayRequest).activity_id, Action::NextDay),
        Handler::Act27sideSaleStart => (parse!(GroceryStartSaleRequest).activity_id, Action::Start),
        Handler::Act27sideInquirePurchase => {
            let req = parse!(GroceryOrderInquireRequest);
            (
                req.activity_id,
                Action::InquirePurchase {
                    good_id: req.good_id,
                    shop_id: req.shop_id,
                },
            )
        }
        Handler::Act27sidePurchase => {
            let req = parse!(GroceryOrderPurchaseRequest);
            (
                req.activity_id,
                Action::Purchase {
                    strategy_ids: req.strategy_ids,
                },
            )
        }
        Handler::Act27sideInquireSell => (
            parse!(GrocerySellInquireRequest).activity_id,
            Action::InquireSell,
        ),
        Handler::Act27sideSell => {
            let req = parse!(GrocerySellRequest);
            (req.activity_id, Action::Sell { price: req.price })
        }
        Handler::Act27sideSaleSettle => {
            (parse!(GrocerySaleSettleRequest).activity_id, Action::Settle)
        }
        _ => unreachable!("non-grocery handler {handler:?}"),
    };
    let out = send_to_shard(state, uid, |reply| ShardRequest::Act27Side {
        uid: uid.to_owned(),
        now: clock.server_time_seconds(),
        activity_id,
        command,
        reply,
    })
    .await;
    Ok(shard_reply(out, status))
}
