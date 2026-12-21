mod worker;
mod commands;
pub use commands::*;

use crate::{anyhow_to_shard, persist, ShardError, ShardReply, ShardResult, ShardWorker};
use dtnext_rules::grant::RewardBundle;
use tokio::sync::oneshot;

player_commands! {
    BuildingCommand [Ordinary] |worker, uid, now| {
        Sync { accept_gzip: bool } => building_sync(accept_gzip);
        SettleManufacture { room_slot_ids: Vec<String>, supplement: i64 } =>
            commit_timed_building_request(persist::OP_SETTLE_MANUFACTURE, |player, resources| {
                player.settle_manufacture_response(
                    now, &room_slot_ids, supplement,
                    resources.manufact_input_capacity, &resources.manufact_formulas,
                ).map_err(ShardError::from)
            });
        ChangeManufactureSolution {
            room_slot_id: String,
            target_formula_id: String,
            solution_count: i64,
        } =>
            commit_timed_building_request(persist::OP_CHANGE_MANUFACTURE_SOLUTION, |player, resources| {
                player.change_manufacture_solution_response(
                    &resources.manufact_formulas, &room_slot_id, &target_formula_id,
                    solution_count, resources.manufact_input_capacity, now,
                ).map_err(ShardError::from)
            });
        AccelerateSolution { slot_id: String, cost: Option<i64> } =>
            commit_timed_building_request(persist::OP_ACCELERATE_SOLUTION, |player, resources| {
                let unit = resources.package.as_deref()
                    .map(dtnext_rules::manufact_reduce_time_unit)
                    .unwrap_or(dtnext_rules::DEFAULT_MANUFACT_REDUCE_TIME_UNIT);
                player.accelerate_solution_response(now, &slot_id, cost, &resources.manufact_formulas, unit)
            });
        SettleRecycleRoom { room_slot_ids: Vec<String> } =>
            commit_recycle_request(persist::OP_SETTLE_RECYCLE_ROOM, |player, package| {
                player.settle_recycle_room_response(package, now, &room_slot_ids)
            });
        BoostRecycleRoom { room_slot_id: String, costs: Vec<RewardBundle> } =>
            commit_recycle_request(persist::OP_BOOST_RECYCLE_ROOM, |player, package| {
                player.boost_recycle_room_response(package, now, &room_slot_id, &costs)
            });
        SettleSale { room_slot_ids: Vec<String> } =>
            commit_timed_building_request(persist::OP_SETTLE_SALE, |player, resources| {
                player.settle_sale_response(now, &room_slot_ids, &resources.trading)
            });
        DeliveryOrder { slot_id: String, order_id: Option<i64> } =>
            commit_timed_building_request(persist::OP_DELIVERY_ORDER, |player, resources| {
                player.delivery_order_response(now, &slot_id, order_id, &resources.trading)
            });
        DeliveryBatchOrder { slot_list: Vec<String> } =>
            commit_timed_building_request(persist::OP_DELIVERY_BATCH_ORDER, |player, resources| {
                player.delivery_batch_order_response(now, &slot_list, &resources.trading)
            });
        AccelerateOrder { slot_id: String, order_id: Option<i64>, cost: Option<i64> } =>
            commit_timed_building_request(persist::OP_ACCELERATE_ORDER, |player, resources| {
                player.accelerate_order_response(now, &slot_id, order_id, cost, &resources.trading)
            });
        ChangeStrategy { slot_id: String, strategy: String } =>
            commit_timed_building_request(persist::OP_CHANGE_STRATEGY, |player, resources| {
                player.change_strategy_response(now, &slot_id, &strategy, &resources.trading)
            });
        ChangeSaleSolution {
            slot_id: String,
            strategy: Option<String>,
            stock_limit: Option<i64>,
        } =>
            commit_timed_building_request(persist::OP_CHANGE_SALE_SOLUTION, |player, resources| {
                player.change_sale_solution_response(now, &slot_id, strategy.as_deref(), stock_limit, &resources.trading)
            });
        DeleteOrder { slot_id: String, order_id: i64 } =>
            commit_timed_building_request(persist::OP_DELETE_ORDER, |player, resources| {
                player.delete_order_response(now, &slot_id, order_id, &resources.trading)
            });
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

player_operation! { |uid, now|
    AssignChar { room_slot_id: String, char_inst_ids: Vec<i64> } [Ordinary] =>
        commit_building_scope_request(persist::OP_ASSIGN_CHAR, None, |player, package| {
            player.assign_char_response(now, &room_slot_id, &char_inst_ids, package).map_err(ShardError::from)
        });
    BatchChangeWorkChar { room_slot_id: Option<String>, char_inst_ids: Option<Vec<i64>> } [Ordinary] =>
        commit_building_scope_request(persist::OP_BATCH_CHANGE_WORK_CHAR, None, |player, package| {
            player.batch_change_work_char_response(now, room_slot_id.as_deref(), char_inst_ids.as_deref(), package)
                .map_err(ShardError::from)
        });
    BatchRestChar { char_inst_ids: Option<Vec<i64>> } [Ordinary] =>
        commit_building_scope_request(persist::OP_BATCH_REST_CHAR, None, |player, package|
            player.batch_rest_char_response(now, char_inst_ids.as_deref(), package).map_err(ShardError::from));
    UseOnePresetQueue { room_slot_id: String, index: Option<i64> } [Ordinary] =>
        commit_building_scope_request(persist::OP_USE_ONE_PRESET_QUEUE, None, |player, package| {
            player.use_one_preset_queue_response(now, &room_slot_id, index, package).map_err(ShardError::from)
        });
    AddPresetQueue { room_slot_id: String, char_inst_ids: Option<Vec<i64>> } [Ordinary] =>
        commit_user_request_checked(persist::OP_ADD_PRESET_QUEUE, |player, _| {
            player.add_preset_queue_response(&room_slot_id, char_inst_ids.as_deref()).map_err(ShardError::from)
        });
    DeletePresetQueue { room_slot_id: String, index: Option<i64> } [Ordinary] =>
        commit_user_request_checked(persist::OP_DELETE_PRESET_QUEUE, |player, _|
            player.delete_preset_queue_response(&room_slot_id, index).map_err(ShardError::from));
    EditPresetQueue { room_slot_id: String, index: Option<i64>, queue: Option<Vec<i64>> } [Ordinary] =>
        commit_user_request_checked(persist::OP_EDIT_PRESET_QUEUE, |player, _| {
            player.edit_preset_queue_response(&room_slot_id, index, queue.as_deref()).map_err(ShardError::from)
        });
    BuildRoom { room_slot_id: String, room_id: String } [Ordinary] => build_room(&room_slot_id, &room_id);
    UpgradeRoom { room_slot_id: String, target_level: i64 } [Ordinary] =>
        upgrade_room(&room_slot_id, target_level);
    CompleteUpgradeRoom { room_slot_id: String, target_level: i64 } [Ordinary] =>
        complete_upgrade_room(&room_slot_id, target_level);
    DegradeRoom { room_slot_id: String, target_level: Option<i64> } [Ordinary] =>
        degrade_room(&room_slot_id, target_level);
    ChangeBgm { music_id: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_CHANGE_BGM, |player, package|
            player.change_bgm_response(now, &music_id, package));
    SetBuildingAssist { slot_type: i64, char_inst_id: i64 } [Ordinary] =>
        set_building_assist(slot_type, char_inst_id);
    BuyLabor { buy_count: Option<i64>, cost_ap: Option<i64> } [Ordinary] =>
        commit_timed_building_request(persist::OP_BUY_LABOR, |player, _|
            player.buy_labor_response(now, buy_count, cost_ap));
    SetPrivateDormOwner { slot_id: String, char_inst_id: Option<i64> } [Ordinary] =>
        commit_user_request_checked(persist::OP_SET_PRIVATE_DORM_OWNER, |player, _|
            player.set_private_dorm_owner_response(&slot_id, char_inst_id));
    CleanRoomSlot { room_slot_id: String } [Ordinary] => clean_room_slot(&room_slot_id);
    UseItem { item_id: String, inst_id: Option<String>, count: i64 } [Ordinary] =>
        commit_event_request(persist::OP_USE_ITEM, |player, _|
            player.use_item_response(now, &item_id, inst_id.as_deref(), count));
    WorkshopSynthesis { formula_id: String, times: i64 } [Ordinary] => workshop_synthesis(&formula_id, times);
    Clue { op: ClueOp } [Ordinary] =>
        commit_timed_building_request(persist::OP_CLUE, |player, resources|
            player.clue_response(now, &op, &resources.clue));
    GainIntimacy { char_inst_id: i64 } [Ordinary] => gain_intimacy(char_inst_id);
    GainAllIntimacy {} [Ordinary] => gain_all_intimacy();
    GainAssistIntimacy { char_inst_id: i64 } [Ordinary] => gain_assist_intimacy(char_inst_id);
    ConfirmPrivateDormIntimacy { char_inst_id: i64 } [Ordinary] => confirm_private_dorm_intimacy(char_inst_id);
    GetAssistReport {} [Ordinary] =>
        commit_user_request_checked(persist::OP_GET_ASSIST_REPORT, |player, _|
            player.get_assist_report_response(now));
}

player_operation! {
    GetThumbnailUrl { solution_ids: Vec<i64> }
    [Skip] |worker, uid, _now|
        worker.player_mut(uid).map_err(anyhow_to_shard)?.get_thumbnail_url_response(&solution_ids)
}

player_operation! { |uid, now|
    UpgradeDiyLevel {} [Ordinary] =>
        commit_user_request_checked(persist::OP_UPGRADE_DIY_LEVEL, |player, _|
            player.upgrade_diy_level_response(now));
    WorkshopDecomposition { furni_id: String, times: i64 } [Ordinary] => workshop_decomposition(&furni_id, times);
    ChangePresetName { slot_id: Option<String>, name: Option<String> } [Ordinary] =>
        commit_user_request_checked(persist::OP_CHANGE_PRESET_NAME, |player, _|
            player.change_preset_name_response(slot_id.as_deref(), name.as_deref()));
    SaveDiyPresetSolution { payload: serde_json::Value } [Ordinary] => save_diy_preset_solution(&payload);
    ChangeDiySolution { room_slot_id: String, solution: serde_json::Value } [Ordinary] =>
        commit_timed_building_request(persist::OP_CHANGE_DIY_SOLUTION, |player, resources|
            player.change_diy_solution_response(now, &room_slot_id, &solution, &resources.furniture));
    EditLockQueue {
        lock_pos: Option<serde_json::Value>,
        slot_id: Option<String>,
        locked: Option<bool>,
    } [Ordinary] =>
        commit_user_request_checked(persist::OP_EDIT_LOCK_QUEUE, |player, _|
            player.edit_lock_queue_response(lock_pos.as_ref(), slot_id.as_deref(), locked));
    UpgradeSpecialization {
        char_inst_id: Option<i64>,
        skill_index: Option<i64>,
        target_level: Option<i64>,
    } [Ordinary] =>
        upgrade_specialization(char_inst_id, skill_index, target_level);
    CompleteUpgradeSpecialization { char_inst_id: Option<i64>, target_skill: Option<i64> } [Ordinary] =>
        commit_user_request_checked(persist::OP_COMPLETE_UPGRADE_SPECIALIZATION, |player, package|
            player.complete_upgrade_specialization_response(now, char_inst_id, target_skill, package));
}

player_operation! {
    BuildingVisitSnapshot {} [Skip] |worker, uid, _now| {
        let player = worker.existing_social_player(uid)?;
        let snapshot = dtnext_rules::social_profile::building_visit_snapshot(&mut player.player, uid);
        ShardReply::json(&snapshot)
    }
}
