//! 计时生产与贸易：实时提交和 WAL 恢复共用领域命令及响应适配。

use std::{borrow::Cow, collections::HashMap, sync::Arc};

use dtnext_data::Package;
use dtnext_rules::{ManufactFormula, RuleError, TradingConstants};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::{persist::*, PlayerWorker, ShardError, ShardResult, ShardWorker};

#[derive(Clone, Copy)]
#[repr(u16)]
enum Kind {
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
    fn from_op(op: u16) -> Option<Self> {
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

pub(crate) fn is_timed_building(op: u16) -> bool {
    Kind::from_op(op).is_some()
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

struct Inputs<'a> {
    formulas: &'a HashMap<String, ManufactFormula>,
    trading: &'a TradingConstants,
    input_capacity: i64,
    reduce_time_unit: i64,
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

    fn decode(kind: Kind, payload: &'a Value) -> Result<Self, ShardError> {
        // 旧有 v3 的解码容错是协议的一部分，列表过滤、字段默认值和必填字段各自保留。
        let slots = |key: &str| {
            Cow::Owned(
                payload[key]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|value| value.as_str().map(str::to_owned))
                    .collect(),
            )
        };
        let missing = |key: &str| ShardError::from(RuleError::bad_request(format!("缺少 {key}")));
        let required_text = |key: &str| payload[key].as_str().ok_or_else(|| missing(key));
        Ok(match kind {
            Kind::SettleManufacture => Self::SettleManufacture {
                room_slot_ids: slots("roomSlotIdList"),
                supplement: payload["supplement"].as_i64().unwrap_or_default(),
            },
            Kind::ChangeManufactureSolution => Self::ChangeManufactureSolution {
                room_slot_id: payload["roomSlotId"].as_str().unwrap_or_default(),
                target_formula_id: payload["targetFormulaId"].as_str().unwrap_or_default(),
                solution_count: payload["solutionCount"].as_i64().unwrap_or_default(),
            },
            Kind::SettleSale => Self::SettleSale {
                room_slot_ids: slots("roomSlotIdList"),
            },
            Kind::DeliveryOrder => Self::DeliveryOrder {
                slot_id: required_text("slotId")?,
                order_id: payload["orderId"].as_i64(),
            },
            Kind::DeliveryBatchOrder => Self::DeliveryBatchOrder {
                slot_list: slots("slotList"),
            },
            Kind::AccelerateOrder => Self::AccelerateOrder {
                slot_id: required_text("slotId")?,
                order_id: payload["orderId"].as_i64(),
                cost: payload["cost"].as_i64(),
            },
            Kind::ChangeStrategy => Self::ChangeStrategy {
                slot_id: required_text("slotId")?,
                strategy: required_text("strategy")?,
            },
            Kind::ChangeSaleSolution => Self::ChangeSaleSolution {
                slot_id: required_text("slotId")?,
                strategy: payload["targetFormulaId"].as_str(),
                stock_limit: payload["solutionCount"].as_i64(),
            },
            Kind::DeleteOrder => Self::DeleteOrder {
                slot_id: required_text("slotId")?,
                order_id: payload["orderId"]
                    .as_i64()
                    .ok_or_else(|| missing("orderId"))?,
            },
            Kind::AccelerateSolution => Self::AccelerateSolution {
                slot_id: required_text("slotId")?,
                cost: payload["cost"].as_i64(),
            },
        })
    }

    fn apply(&self, player: &mut PlayerWorker, now: i64, inputs: Inputs<'_>) -> ShardResult {
        match self {
            Self::SettleManufacture {
                room_slot_ids,
                supplement,
            } => player
                .settle_manufacture_response(
                    now,
                    room_slot_ids,
                    *supplement,
                    inputs.input_capacity,
                    inputs.formulas,
                )
                .map_err(ShardError::from),
            Self::ChangeManufactureSolution {
                room_slot_id,
                target_formula_id,
                solution_count,
            } => player
                .change_manufacture_solution_response(
                    inputs.formulas,
                    room_slot_id,
                    target_formula_id,
                    *solution_count,
                    inputs.input_capacity,
                    now,
                )
                .map_err(ShardError::from),
            Self::SettleSale { room_slot_ids } => {
                player.settle_sale_response(now, room_slot_ids, inputs.trading)
            }
            Self::DeliveryOrder { slot_id, order_id } => {
                player.delivery_order_response(now, slot_id, *order_id, inputs.trading)
            }
            Self::DeliveryBatchOrder { slot_list } => {
                player.delivery_batch_order_response(now, slot_list, inputs.trading)
            }
            Self::AccelerateOrder {
                slot_id,
                order_id,
                cost,
            } => player.accelerate_order_response(now, slot_id, *order_id, *cost, inputs.trading),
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
                inputs.trading,
            ),
            Self::DeleteOrder { slot_id, order_id } => {
                player.delete_order_response(now, slot_id, *order_id, inputs.trading)
            }
            Self::AccelerateSolution { slot_id, cost } => player.accelerate_solution_response(
                now,
                slot_id,
                *cost,
                inputs.formulas,
                inputs.reduce_time_unit,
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
            |player| {
                action.apply(
                    player,
                    now,
                    Inputs {
                        formulas: &resources.manufact_formulas,
                        trading: &resources.trading,
                        input_capacity: resources.manufact_input_capacity,
                        reduce_time_unit: reduce_time_unit(resources.package.as_deref()),
                    },
                )
            },
        )
    }
}

pub(crate) fn replay(
    op: u16,
    payload: &Value,
    now: i64,
    state: &mut PlayerState,
    package: Option<Arc<Package>>,
    trading: &TradingConstants,
    formulas: &HashMap<String, ManufactFormula>,
) -> Result<(), ShardError> {
    let kind = Kind::from_op(op).expect("validated timed building operation");
    let action = TimedAction::decode(kind, payload)?;
    let inputs = Inputs {
        trading,
        formulas,
        input_capacity: package
            .as_deref()
            .map(dtnext_rules::manufact_input_capacity)
            .unwrap_or(dtnext_rules::MANUFACT_INPUT_CAPACITY),
        reduce_time_unit: reduce_time_unit(package.as_deref()),
    };
    let mut player = PlayerWorker::new(state.fork(), package);
    action.apply(&mut player, now, inputs)?;
    *state = player.player;
    Ok(())
}
