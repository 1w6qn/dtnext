//! 基建同步、制造站、贸易站和回收站的 HTTP 请求。

use std::convert::Infallible;

use bytes::Bytes;
use http_body_util::Full;
use hyper::Response;

use dtnext_contract::{request, Handler};
use dtnext_clock::Clock;
use dtnext_shard::{BuildingCommand, ShardRequest};

use super::{bad_request, send_to_shard, shard_reply};
use crate::state::ServerState;

pub(super) struct Context<'a> {
    pub(super) state: &'a ServerState,
    pub(super) uid: &'a str,
    pub(super) body: &'a [u8],
    pub(super) clock: Clock,
    pub(super) status: u16,
    pub(super) accept_gzip: bool,
}

pub(super) async fn dispatch(
    handler: Handler,
    context: Context<'_>,
) -> Result<Response<Full<Bytes>>, Infallible> {
    let Context {
        state,
        uid,
        body,
        clock,
        status,
        accept_gzip,
    } = context;

    macro_rules! parse {
        ($request:ident) => {{
            let Ok(parsed) = request::$request::parse(body) else {
                return Ok(bad_request());
            };
            parsed
        }};
    }

    let command = match handler {
        Handler::BuildingSync => BuildingCommand::Sync { accept_gzip },
        Handler::SettleManufacture => {
            let req = parse!(BuildingSettleManufactRequest);
            BuildingCommand::SettleManufacture {
                room_slot_ids: req.room_slot_ids.unwrap_or_default(),
                supplement: req.supplement.unwrap_or(0),
            }
        }
        Handler::ChangeManufactureSolution => {
            let req = parse!(BuildingChangeManufactRequest);
            BuildingCommand::ChangeManufactureSolution {
                room_slot_id: req.room_slot_id,
                target_formula_id: req.target_formula_id,
                solution_count: req.solution_count,
            }
        }
        Handler::AccelerateSolution => {
            let req = parse!(BuildingManufactLaborAccelRequest);
            BuildingCommand::AccelerateSolution {
                slot_id: req.slot_id,
                cost: req.cost,
            }
        }
        Handler::SettleRecycleRoom => {
            let req = parse!(BuildingSettleRecycleRequest);
            BuildingCommand::SettleRecycleRoom {
                room_slot_ids: req.room_slot_id_list,
            }
        }
        Handler::BoostRecycleRoom => {
            let req = parse!(BuildingBoostRecycleRequest);
            let Some(costs) = dtnext_shard::parse_recycle_cost_items(&req.cost_item_list) else {
                return Ok(bad_request());
            };
            BuildingCommand::BoostRecycleRoom {
                room_slot_id: req.room_slot_id,
                costs,
            }
        }
        Handler::SettleSale => {
            let req = parse!(BuildingSettleSaleRequest);
            BuildingCommand::SettleSale {
                room_slot_ids: req.room_slot_id_list.unwrap_or_default(),
            }
        }
        Handler::DeliveryOrder => {
            let req = parse!(BuildingTradingDeliveryRequest);
            BuildingCommand::DeliveryOrder {
                slot_id: req.slot_id,
                order_id: req.order_id,
            }
        }
        Handler::DeliveryBatchOrder => {
            let req = parse!(BuildingDeliveryBatchOrderRequest);
            BuildingCommand::DeliveryBatchOrder {
                slot_list: req.slot_list,
            }
        }
        Handler::AccelerateOrder => {
            let req = parse!(BuildingTradingLaborAccelRequest);
            BuildingCommand::AccelerateOrder {
                slot_id: req.slot_id,
                order_id: req.order_id,
                cost: req.cost,
            }
        }
        Handler::ChangeStrategy => {
            let req = parse!(BuildingTradingChangeStrategyRequest);
            BuildingCommand::ChangeStrategy {
                slot_id: req.slot_id,
                strategy: req.strategy,
            }
        }
        Handler::ChangeSaleSolution => {
            let req = parse!(BuildingChangeShopRequest);
            BuildingCommand::ChangeSaleSolution {
                slot_id: req.room_slot_id,
                strategy: req.target_formula_id,
                stock_limit: req.solution_count,
            }
        }
        Handler::DeleteOrder => {
            let req = parse!(BuildingTradingDeleteOrderRequest);
            BuildingCommand::DeleteOrder {
                slot_id: req.slot_id,
                order_id: req.order_id,
            }
        }
        _ => unreachable!("non-production handler routed to building routes"),
    };

    let now = clock.server_time_seconds();
    let out = send_to_shard(state, uid, |reply| ShardRequest::Building {
        uid: uid.to_owned(),
        now,
        command,
        reply,
    })
    .await;
    Ok(shard_reply(out, status))
}
