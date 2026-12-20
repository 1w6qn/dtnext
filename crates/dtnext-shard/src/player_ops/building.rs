mod worker;
mod commands;
pub use commands::*;

use crate::{anyhow_to_shard, persist, ShardError, ShardReply, ShardResult, ShardWorker};
use crate::execution::{Operation, Periods};
use tokio::sync::oneshot;

impl Operation for BuildingCommand {
    type Output = ShardReply;
    const PERIODS: Periods = Periods::Ordinary;

    fn run(self, worker: &mut ShardWorker, uid: &str, now: i64) -> ShardResult {
        match self {
            Self::Sync { accept_gzip } => worker.building_sync(uid, now, accept_gzip),
            Self::SettleManufacture { room_slot_ids, supplement } => {
                worker.commit_timed_building_request(uid, now, persist::OP_SETTLE_MANUFACTURE, |player, resources| {
                    player.settle_manufacture_response(
                        now, &room_slot_ids, supplement,
                        resources.manufact_input_capacity, &resources.manufact_formulas,
                    ).map_err(ShardError::from)
                })
            }
            Self::ChangeManufactureSolution { room_slot_id, target_formula_id, solution_count } => {
                worker.commit_timed_building_request(uid, now, persist::OP_CHANGE_MANUFACTURE_SOLUTION, |player, resources| {
                    player.change_manufacture_solution_response(
                        &resources.manufact_formulas, &room_slot_id, &target_formula_id,
                        solution_count, resources.manufact_input_capacity, now,
                    ).map_err(ShardError::from)
                })
            }
            Self::AccelerateSolution { slot_id, cost } => {
                worker.commit_timed_building_request(uid, now, persist::OP_ACCELERATE_SOLUTION, |player, resources| {
                    let unit = resources.package.as_deref()
                        .map(dtnext_rules::manufact_reduce_time_unit)
                        .unwrap_or(dtnext_rules::DEFAULT_MANUFACT_REDUCE_TIME_UNIT);
                    player.accelerate_solution_response(now, &slot_id, cost, &resources.manufact_formulas, unit)
                })
            }
            Self::SettleRecycleRoom { room_slot_ids } => {
                worker.commit_recycle_request(uid, now, persist::OP_SETTLE_RECYCLE_ROOM, |player, package| {
                    player.settle_recycle_room_response(package, now, &room_slot_ids)
                })
            }
            Self::BoostRecycleRoom { room_slot_id, costs } => {
                worker.commit_recycle_request(uid, now, persist::OP_BOOST_RECYCLE_ROOM, |player, package| {
                    player.boost_recycle_room_response(package, now, &room_slot_id, &costs)
                })
            }
            Self::SettleSale { room_slot_ids } => {
                worker.commit_timed_building_request(uid, now, persist::OP_SETTLE_SALE, |player, resources| {
                    player.settle_sale_response(now, &room_slot_ids, &resources.trading)
                })
            }
            Self::DeliveryOrder { slot_id, order_id } => {
                worker.commit_timed_building_request(uid, now, persist::OP_DELIVERY_ORDER, |player, resources| {
                    player.delivery_order_response(now, &slot_id, order_id, &resources.trading)
                })
            }
            Self::DeliveryBatchOrder { slot_list } => {
                worker.commit_timed_building_request(uid, now, persist::OP_DELIVERY_BATCH_ORDER, |player, resources| {
                    player.delivery_batch_order_response(now, &slot_list, &resources.trading)
                })
            }
            Self::AccelerateOrder { slot_id, order_id, cost } => {
                worker.commit_timed_building_request(uid, now, persist::OP_ACCELERATE_ORDER, |player, resources| {
                    player.accelerate_order_response(now, &slot_id, order_id, cost, &resources.trading)
                })
            }
            Self::ChangeStrategy { slot_id, strategy } => {
                worker.commit_timed_building_request(uid, now, persist::OP_CHANGE_STRATEGY, |player, resources| {
                    player.change_strategy_response(now, &slot_id, &strategy, &resources.trading)
                })
            }
            Self::ChangeSaleSolution { slot_id, strategy, stock_limit } => {
                worker.commit_timed_building_request(uid, now, persist::OP_CHANGE_SALE_SOLUTION, |player, resources| {
                    player.change_sale_solution_response(now, &slot_id, strategy.as_deref(), stock_limit, &resources.trading)
                })
            }
            Self::DeleteOrder { slot_id, order_id } => {
                worker.commit_timed_building_request(uid, now, persist::OP_DELETE_ORDER, |player, resources| {
                    player.delete_order_response(now, &slot_id, order_id, &resources.trading)
                })
            }
        }
    }

    fn deliver(
        self,
        worker: &mut ShardWorker,
        uid: &str,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    ) {
        let accept_gzip = matches!(&self, BuildingCommand::Sync { accept_gzip: true });
        let result = self.run(worker, uid, now);
        let slot = if accept_gzip {
            worker.players.get(uid).and_then(|p| p.sync_gzip_slot(true, now))
        } else {
            None
        };
        crate::response_gzip::send(reply, result, accept_gzip, slot);
    }
}

player_operation! {
    AssignChar { room_slot_id: String, char_inst_ids: Vec<i64> }
    [Ordinary] |worker, uid, now|
        worker.commit_building_scope_request(uid, now, persist::OP_ASSIGN_CHAR, None, |player, package| {
            player.assign_char_response(now, &room_slot_id, &char_inst_ids, package).map_err(ShardError::from)
        })
}

player_operation! {
    BatchChangeWorkChar { room_slot_id: Option<String>, char_inst_ids: Option<Vec<i64>> }
    [Ordinary] |worker, uid, now|
        worker.commit_building_scope_request(uid, now, persist::OP_BATCH_CHANGE_WORK_CHAR, None, |player, package| {
            player.batch_change_work_char_response(now, room_slot_id.as_deref(), char_inst_ids.as_deref(), package)
                .map_err(ShardError::from)
        })
}

player_operation! {
    BatchRestChar { char_inst_ids: Option<Vec<i64>> }
    [Ordinary] |worker, uid, now|
        worker.commit_building_scope_request(uid, now, persist::OP_BATCH_REST_CHAR, None, |player, package| {
            player.batch_rest_char_response(now, char_inst_ids.as_deref(), package).map_err(ShardError::from)
        })
}

player_operation! {
    UseOnePresetQueue { room_slot_id: String, index: Option<i64> }
    [Ordinary] |worker, uid, now|
        worker.commit_building_scope_request(uid, now, persist::OP_USE_ONE_PRESET_QUEUE, None, |player, package| {
            player.use_one_preset_queue_response(now, &room_slot_id, index, package).map_err(ShardError::from)
        })
}

player_operation! {
    AddPresetQueue { room_slot_id: String, char_inst_ids: Option<Vec<i64>> }
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_ADD_PRESET_QUEUE, |player, _| {
            player.add_preset_queue_response(&room_slot_id, char_inst_ids.as_deref()).map_err(ShardError::from)
        })
}

player_operation! {
    DeletePresetQueue { room_slot_id: String, index: Option<i64> }
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_DELETE_PRESET_QUEUE, |player, _| {
            player.delete_preset_queue_response(&room_slot_id, index).map_err(ShardError::from)
        })
}

player_operation! {
    EditPresetQueue { room_slot_id: String, index: Option<i64>, queue: Option<Vec<i64>> }
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_EDIT_PRESET_QUEUE, |player, _| {
            player.edit_preset_queue_response(&room_slot_id, index, queue.as_deref()).map_err(ShardError::from)
        })
}

player_operation! {
    BuildRoom { room_slot_id: String, room_id: String }
    [Ordinary] |worker, uid, now| worker.build_room(uid, now, &room_slot_id, &room_id)
}

player_operation! {
    UpgradeRoom { room_slot_id: String, target_level: i64 }
    [Ordinary] |worker, uid, now| worker.upgrade_room(uid, now, &room_slot_id, target_level)
}

player_operation! {
    CompleteUpgradeRoom { room_slot_id: String, target_level: i64 }
    [Ordinary] |worker, uid, now|
        worker.complete_upgrade_room(uid, now, &room_slot_id, target_level)
}

player_operation! {
    DegradeRoom { room_slot_id: String, target_level: Option<i64> }
    [Ordinary] |worker, uid, now| worker.degrade_room(uid, now, &room_slot_id, target_level)
}

player_operation! {
    ChangeBgm { music_id: String }
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_CHANGE_BGM, |player, package| {
            player.change_bgm_response(now, &music_id, package)
        })
}

player_operation! {
    SetBuildingAssist { slot_type: i64, char_inst_id: i64 }
    [Ordinary] |worker, uid, now| worker.set_building_assist(uid, now, slot_type, char_inst_id)
}

player_operation! {
    BuyLabor { buy_count: Option<i64>, cost_ap: Option<i64> }
    [Ordinary] |worker, uid, now|
        worker.commit_timed_building_request(uid, now, persist::OP_BUY_LABOR, |player, _| {
            player.buy_labor_response(now, buy_count, cost_ap)
        })
}

player_operation! {
    SetPrivateDormOwner { slot_id: String, char_inst_id: Option<i64> }
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_SET_PRIVATE_DORM_OWNER, |player, _| {
            player.set_private_dorm_owner_response(&slot_id, char_inst_id)
        })
}

player_operation! {
    CleanRoomSlot { room_slot_id: String }
    [Ordinary] |worker, uid, now| worker.clean_room_slot(uid, now, &room_slot_id)
}

player_operation! {
    UseItem { item_id: String, inst_id: Option<String>, count: i64 }
    [Ordinary] |worker, uid, now|
        worker.commit_event_request(uid, now, persist::OP_USE_ITEM, |player, _| {
            player.use_item_response(now, &item_id, inst_id.as_deref(), count)
        })
}

player_operation! {
    WorkshopSynthesis { formula_id: String, times: i64 }
    [Ordinary] |worker, uid, now| worker.workshop_synthesis(uid, now, &formula_id, times)
}

player_operation! {
    Clue { op: ClueOp }
    [Ordinary] |worker, uid, now|
        worker.commit_timed_building_request(uid, now, persist::OP_CLUE, |player, resources| {
            player.clue_response(now, &op, &resources.clue)
        })
}

player_operation! {
    GainIntimacy { char_inst_id: i64 }
    [Ordinary] |worker, uid, now| worker.gain_intimacy(uid, now, char_inst_id)
}

player_operation! {
    GainAllIntimacy {}
    [Ordinary] |worker, uid, now| worker.gain_all_intimacy(uid, now)
}

player_operation! {
    GainAssistIntimacy { char_inst_id: i64 }
    [Ordinary] |worker, uid, now| worker.gain_assist_intimacy(uid, now, char_inst_id)
}

player_operation! {
    ConfirmPrivateDormIntimacy { char_inst_id: i64 }
    [Ordinary] |worker, uid, now| worker.confirm_private_dorm_intimacy(uid, now, char_inst_id)
}

player_operation! {
    GetAssistReport {}
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_GET_ASSIST_REPORT, |player, _| {
            player.get_assist_report_response(now)
        })
}

player_operation! {
    GetThumbnailUrl { solution_ids: Vec<i64> }
    [Skip] |worker, uid, _now|
        worker.player_mut(uid).map_err(anyhow_to_shard)?.get_thumbnail_url_response(&solution_ids)
}

player_operation! {
    UpgradeDiyLevel {}
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_UPGRADE_DIY_LEVEL, |player, _| {
            player.upgrade_diy_level_response(now)
        })
}

player_operation! {
    WorkshopDecomposition { furni_id: String, times: i64 }
    [Ordinary] |worker, uid, now| worker.workshop_decomposition(uid, now, &furni_id, times)
}

player_operation! {
    ChangePresetName { slot_id: Option<String>, name: Option<String> }
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_CHANGE_PRESET_NAME, |player, _| {
            player.change_preset_name_response(slot_id.as_deref(), name.as_deref())
        })
}

player_operation! {
    SaveDiyPresetSolution { payload: serde_json::Value }
    [Ordinary] |worker, uid, now| worker.save_diy_preset_solution(uid, now, &payload)
}

player_operation! {
    ChangeDiySolution { room_slot_id: String, solution: serde_json::Value }
    [Ordinary] |worker, uid, now|
        worker.commit_timed_building_request(uid, now, persist::OP_CHANGE_DIY_SOLUTION, |player, resources| {
            player.change_diy_solution_response(now, &room_slot_id, &solution, &resources.furniture)
        })
}

player_operation! {
    EditLockQueue {
        lock_pos: Option<serde_json::Value>,
        slot_id: Option<String>,
        locked: Option<bool>,
    }
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_EDIT_LOCK_QUEUE, |player, _| {
            player.edit_lock_queue_response(lock_pos.as_ref(), slot_id.as_deref(), locked)
        })
}

player_operation! {
    UpgradeSpecialization {
        char_inst_id: Option<i64>,
        skill_index: Option<i64>,
        target_level: Option<i64>,
    }
    [Ordinary] |worker, uid, now|
        worker.upgrade_specialization(uid, now, char_inst_id, skill_index, target_level)
}

player_operation! {
    CompleteUpgradeSpecialization { char_inst_id: Option<i64>, target_skill: Option<i64> }
    [Ordinary] |worker, uid, now|
        worker.commit_user_request_checked(uid, now, persist::OP_COMPLETE_UPGRADE_SPECIALIZATION, |player, package| {
            player.complete_upgrade_specialization_response(now, char_inst_id, target_skill, package)
        })
}

pub struct BuildingVisitSnapshot {}

impl Operation for BuildingVisitSnapshot {
    type Output = ShardReply;
    const PERIODS: Periods = Periods::Skip;

    fn run(self, worker: &mut ShardWorker, uid: &str, _now: i64) -> ShardResult {
        let player = worker.existing_social_player(uid)?;
        let snapshot = dtnext_rules::social_profile::building_visit_snapshot(&mut player.player, uid);
        let bytes = serde_json::to_vec(&snapshot)?;
        Ok(ShardReply::plain(bytes))
    }
}
