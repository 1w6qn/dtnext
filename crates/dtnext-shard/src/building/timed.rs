//! 计时生产与贸易：实时提交和 WAL 恢复共用领域命令及响应适配。

use std::borrow::Cow;

use dtnext_data::Package;
use serde_json::{json, Value};

use crate::resources::ShardResources;
use crate::{persist::*, PlayerWorker, ShardError, ShardResult, ShardWorker};

#[derive(Clone, Copy)]
#[repr(u16)]
pub(crate) enum Kind {
    SettleManufacture = OP_SETTLE_MANUFACTURE,
    ChangeManufactureSolution = OP_CHANGE_MANUFACTURE_SOLUTION,
    SettleSale = OP_SETTLE_SALE,
    DeliveryOrder = OP_DELIVERY_ORDER,
    DeliveryBatchOrder = OP_DELIVERY_BATCH_ORDER,
    AccelerateOrder = OP_ACCELERATE_ORDER,
    ChangeStrategy = OP_CHANGE_STRATEGY,
    ChangeSaleSolution = OP_CHANGE_SALE_SOLUTION,
    DeleteOrder = OP_DELETE_ORDER,
    AccelerateSolution = OP_ACCELERATE_SOLUTION,
}

impl Kind {
    pub(crate) fn wal_version(self) -> u64 {
        match self {
            Self::ChangeManufactureSolution => 4,
            _ => 3,
        }
    }

    pub(crate) fn from_op(op: u16) -> Option<Self> {
        Some(match op {
            OP_SETTLE_MANUFACTURE => Self::SettleManufacture,
            OP_CHANGE_MANUFACTURE_SOLUTION => Self::ChangeManufactureSolution,
            OP_SETTLE_SALE => Self::SettleSale,
            OP_DELIVERY_ORDER => Self::DeliveryOrder,
            OP_DELIVERY_BATCH_ORDER => Self::DeliveryBatchOrder,
            OP_ACCELERATE_ORDER => Self::AccelerateOrder,
            OP_CHANGE_STRATEGY => Self::ChangeStrategy,
            OP_CHANGE_SALE_SOLUTION => Self::ChangeSaleSolution,
            OP_DELETE_ORDER => Self::DeleteOrder,
            OP_ACCELERATE_SOLUTION => Self::AccelerateSolution,
            _ => return None,
        })
    }
}

pub(crate) enum TimedAction<'a> {
    SettleManufacture {
        room_slot_ids: Cow<'a, [String]>,
        supplement: i64,
    },
    ChangeManufactureSolution {
        room_slot_id: &'a str,
        target_formula_id: &'a str,
        solution_count: i64,
    },
    SettleSale {
        room_slot_ids: Cow<'a, [String]>,
    },
    DeliveryOrder {
        slot_id: &'a str,
        order_id: Option<i64>,
    },
    DeliveryBatchOrder {
        slot_list: Cow<'a, [String]>,
    },
    AccelerateOrder {
        slot_id: &'a str,
        order_id: Option<i64>,
        cost: Option<i64>,
    },
    ChangeStrategy {
        slot_id: &'a str,
        strategy: &'a str,
    },
    ChangeSaleSolution {
        slot_id: &'a str,
        strategy: Option<&'a str>,
        stock_limit: Option<i64>,
    },
    DeleteOrder {
        slot_id: &'a str,
        order_id: i64,
    },
    AccelerateSolution {
        slot_id: &'a str,
        cost: Option<i64>,
    },
}

impl<'a> TimedAction<'a> {
    fn kind(&self) -> Kind {
        match self {
            Self::SettleManufacture { .. } => Kind::SettleManufacture,
            Self::ChangeManufactureSolution { .. } => Kind::ChangeManufactureSolution,
            Self::SettleSale { .. } => Kind::SettleSale,
            Self::DeliveryOrder { .. } => Kind::DeliveryOrder,
            Self::DeliveryBatchOrder { .. } => Kind::DeliveryBatchOrder,
            Self::AccelerateOrder { .. } => Kind::AccelerateOrder,
            Self::ChangeStrategy { .. } => Kind::ChangeStrategy,
            Self::ChangeSaleSolution { .. } => Kind::ChangeSaleSolution,
            Self::DeleteOrder { .. } => Kind::DeleteOrder,
            Self::AccelerateSolution { .. } => Kind::AccelerateSolution,
        }
    }

    fn payload(&self) -> Value {
        match self {
            Self::SettleManufacture {
                room_slot_ids,
                supplement,
            } => json!({"roomSlotIdList": room_slot_ids, "supplement": supplement}),
            Self::ChangeManufactureSolution {
                room_slot_id,
                target_formula_id,
                solution_count,
            } => {
                json!({"roomSlotId": room_slot_id, "targetFormulaId": target_formula_id, "solutionCount": solution_count})
            }
            Self::SettleSale { room_slot_ids } => json!({"roomSlotIdList": room_slot_ids}),
            Self::DeliveryOrder { slot_id, order_id } => {
                json!({"slotId": slot_id, "orderId": order_id})
            }
            Self::DeliveryBatchOrder { slot_list } => json!({"slotList": slot_list}),
            Self::AccelerateOrder {
                slot_id,
                order_id,
                cost,
            } => json!({"slotId": slot_id, "orderId": order_id, "cost": cost}),
            Self::ChangeStrategy { slot_id, strategy } => {
                json!({"slotId": slot_id, "strategy": strategy})
            }
            Self::ChangeSaleSolution {
                slot_id,
                strategy,
                stock_limit,
            } => {
                json!({"slotId": slot_id, "targetFormulaId": strategy, "solutionCount": stock_limit})
            }
            Self::DeleteOrder { slot_id, order_id } => {
                json!({"slotId": slot_id, "orderId": order_id})
            }
            Self::AccelerateSolution { slot_id, cost } => json!({"slotId": slot_id, "cost": cost}),
        }
    }

    pub(crate) fn apply(
        &self,
        player: &mut PlayerWorker,
        now: i64,
        resources: &ShardResources,
    ) -> ShardResult {
        match self {
            Self::SettleManufacture {
                room_slot_ids,
                supplement,
            } => player
                .settle_manufacture_response(
                    now,
                    room_slot_ids,
                    *supplement,
                    resources.manufact_input_capacity,
                    &resources.manufact_formulas,
                )
                .map_err(ShardError::from),
            Self::ChangeManufactureSolution {
                room_slot_id,
                target_formula_id,
                solution_count,
            } => player
                .change_manufacture_solution_response(
                    &resources.manufact_formulas,
                    room_slot_id,
                    target_formula_id,
                    *solution_count,
                    resources.manufact_input_capacity,
                    now,
                )
                .map_err(ShardError::from),
            Self::SettleSale { room_slot_ids } => {
                player.settle_sale_response(now, room_slot_ids, &resources.trading)
            }
            Self::DeliveryOrder { slot_id, order_id } => {
                player.delivery_order_response(now, slot_id, *order_id, &resources.trading)
            }
            Self::DeliveryBatchOrder { slot_list } => {
                player.delivery_batch_order_response(now, slot_list, &resources.trading)
            }
            Self::AccelerateOrder {
                slot_id,
                order_id,
                cost,
            } => {
                player.accelerate_order_response(now, slot_id, *order_id, *cost, &resources.trading)
            }
            Self::ChangeStrategy { slot_id, strategy } => {
                player.change_strategy_response(now, slot_id, strategy)
            }
            Self::ChangeSaleSolution {
                slot_id,
                strategy,
                stock_limit,
            } => player.change_sale_solution_response(
                now,
                slot_id,
                *strategy,
                *stock_limit,
                &resources.trading,
            ),
            Self::DeleteOrder { slot_id, order_id } => {
                player.delete_order_response(now, slot_id, *order_id, &resources.trading)
            }
            Self::AccelerateSolution { slot_id, cost } => player.accelerate_solution_response(
                now,
                slot_id,
                *cost,
                &resources.manufact_formulas,
                reduce_time_unit(resources.package.as_deref()),
            ),
        }
    }
}

fn reduce_time_unit(package: Option<&Package>) -> i64 {
    package
        .map(dtnext_rules::manufact_reduce_time_unit)
        .unwrap_or(dtnext_rules::DEFAULT_MANUFACT_REDUCE_TIME_UNIT)
}

impl ShardWorker {
    pub(crate) fn commit_timed_action(
        &mut self,
        uid: &str,
        now: i64,
        action: TimedAction<'_>,
    ) -> ShardResult {
        let resources = self.resources.clone();
        self.commit_timed_building_request(
            uid,
            now,
            action.kind() as u16,
            action.payload(),
            |player| action.apply(player, now, &resources),
        )
    }
}
