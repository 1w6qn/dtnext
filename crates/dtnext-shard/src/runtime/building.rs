//! 基建同步和产出请求在玩家所属分片执行。

use crate::{BuildingCommand, ShardResult, ShardWorker};

pub(super) fn dispatch(
    worker: &mut ShardWorker,
    uid: &str,
    now: i64,
    command: BuildingCommand,
) -> ShardResult {
    match command {
        BuildingCommand::Sync { accept_gzip } => worker.building_sync(uid, now, accept_gzip),
        BuildingCommand::SettleManufacture {
            room_slot_ids,
            supplement,
        } => worker.settle_manufacture(uid, now, &room_slot_ids, supplement),
        BuildingCommand::ChangeManufactureSolution {
            room_slot_id,
            target_formula_id,
            solution_count,
        } => worker.change_manufacture_solution(
            uid,
            now,
            &room_slot_id,
            &target_formula_id,
            solution_count,
        ),
        BuildingCommand::AccelerateSolution { slot_id, cost } => {
            worker.accelerate_solution(uid, now, &slot_id, cost)
        }
        BuildingCommand::SettleRecycleRoom { room_slot_ids } => {
            worker.settle_recycle_room(uid, now, &room_slot_ids)
        }
        BuildingCommand::BoostRecycleRoom {
            room_slot_id,
            costs,
        } => worker.boost_recycle_room(uid, now, &room_slot_id, &costs),
        BuildingCommand::SettleSale { room_slot_ids } => {
            worker.settle_sale(uid, now, &room_slot_ids)
        }
        BuildingCommand::DeliveryOrder { slot_id, order_id } => {
            worker.delivery_order(uid, now, &slot_id, order_id)
        }
        BuildingCommand::DeliveryBatchOrder { slot_list } => {
            worker.delivery_batch_order(uid, now, &slot_list)
        }
        BuildingCommand::AccelerateOrder {
            slot_id,
            order_id,
            cost,
        } => worker.accelerate_order(uid, now, &slot_id, order_id, cost),
        BuildingCommand::ChangeStrategy { slot_id, strategy } => {
            worker.change_strategy(uid, now, &slot_id, &strategy)
        }
        BuildingCommand::ChangeSaleSolution {
            slot_id,
            strategy,
            stock_limit,
        } => worker.change_sale_solution(uid, now, &slot_id, strategy.as_deref(), stock_limit),
        BuildingCommand::DeleteOrder { slot_id, order_id } => {
            worker.delete_order(uid, now, &slot_id, order_id)
        }
    }
}
