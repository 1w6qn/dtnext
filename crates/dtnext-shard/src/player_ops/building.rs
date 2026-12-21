mod worker;
mod commands;
pub use commands::*;

use crate::{anyhow_to_shard, persist, ShardError, ShardReply, ShardResult, ShardWorker};
use dtnext_contract::response;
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
                let rewards = dtnext_rules::recycle::settle(&mut player.player, package, now, &room_slot_ids)?;
                player.json_delta_reply(&rewards, response::settle_recycle_room_body)
            });
        BoostRecycleRoom { room_slot_id: String, costs: Vec<RewardBundle> } =>
            commit_recycle_request(persist::OP_BOOST_RECYCLE_ROOM, |player, package| {
                dtnext_rules::recycle::boost(&mut player.player, package, now, &room_slot_id, &costs)?;
                Ok(player.delta_reply(response::boost_recycle_room_body))
            });
        SettleSale { room_slot_ids: Vec<String> } =>
            commit_timed_building_request(persist::OP_SETTLE_SALE, |player, resources| {
                let trading = &resources.trading;
                let delivered = player.deliver_trade(trading, now, &room_slot_ids, |state, package|
                    dtnext_rules::settle_sale(state, package, trading, &room_slot_ids, now))?;
                operation_info!("player::building::trading",
                    rooms = room_slot_ids.len(), orders = delivered.count(), "settleSale");
                Ok(player.delta_reply(response::settle_sale_body))
            });
        DeliveryOrder { slot_id: String, order_id: Option<i64> } =>
            commit_timed_building_request(persist::OP_DELIVERY_ORDER, |player, resources| {
                let delivered = player.deliver_trade(&resources.trading, now, &[&slot_id], |state, package|
                    dtnext_rules::delivery_order(state, package, now, &slot_id, order_id))?;
                operation_info!("player::building::trading",
                    slot = slot_id.as_str(), order_id, delivered = delivered.count() > 0, "deliveryOrder");
                Ok(player.delta_reply(response::delivery_order_body))
            });
        DeliveryBatchOrder { slot_list: Vec<String> } =>
            commit_timed_building_request(persist::OP_DELIVERY_BATCH_ORDER, |player, resources| {
                let delivered = player.deliver_trade(&resources.trading, now, &slot_list, |state, package|
                    dtnext_rules::delivery_batch(state, package, now, &slot_list))?;
                player.delivery_batch_reply(delivered, slot_list.len())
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
    BuildRoom { room_slot_id: String, room_id: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_BUILD_ROOM, |player, package|
            player.build_room_response(now, &room_slot_id, &room_id, package));
    UpgradeRoom { room_slot_id: String, target_level: i64 } [Ordinary] =>
        commit_building_request(persist::OP_UPGRADE_ROOM, |player, resources|
            player.upgrade_room_response(now, &room_slot_id, target_level,
                resources.package.as_deref(), &resources.furniture));
    CompleteUpgradeRoom { room_slot_id: String, target_level: i64 } [Ordinary] =>
        commit_building_request(persist::OP_COMPLETE_UPGRADE_ROOM, |player, resources|
            player.complete_upgrade_room_response(now, &room_slot_id, target_level,
                resources.package.as_deref(), &resources.furniture));
    DegradeRoom { room_slot_id: String, target_level: Option<i64> } [Ordinary] =>
        commit_building_request(persist::OP_DEGRADE_ROOM, |player, resources|
            player.degrade_room_response(now, &room_slot_id, target_level,
                resources.package.as_deref(), &resources.furniture));
    ChangeBgm { music_id: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_CHANGE_BGM, |player, package|
            player.change_bgm_response(now, &music_id, package));
    BuyLabor { buy_count: Option<i64>, cost_ap: Option<i64> } [Ordinary] =>
        commit_timed_building_request(persist::OP_BUY_LABOR, |player, _|
            player.buy_labor_response(now, buy_count, cost_ap));
    SetPrivateDormOwner { slot_id: String, char_inst_id: Option<i64> } [Ordinary] =>
        commit_user_request_checked(persist::OP_SET_PRIVATE_DORM_OWNER, |player, _|
            player.set_private_dorm_owner_response(&slot_id, char_inst_id));
    CleanRoomSlot { room_slot_id: String } [Ordinary] =>
        commit_user_request_checked(persist::OP_CLEAR_CONSTRUCTION_SLOT, |player, package|
            player.clean_room_slot_response(now, &room_slot_id, package));
    UseItem { item_id: String, inst_id: Option<String>, count: i64 } [Ordinary] =>
        commit_event_request(persist::OP_USE_ITEM, |player, _|
            player.use_item_response(now, &item_id, inst_id.as_deref(), count));
    WorkshopSynthesis { formula_id: String, times: i64 } [Ordinary] => workshop_synthesis(&formula_id, times);
    Clue { op: ClueOp } [Ordinary] =>
        commit_timed_building_request(persist::OP_CLUE, |player, resources|
            player.clue_response(now, &op, &resources.clue));
    GainIntimacy { char_inst_id: i64 } [Ordinary] =>
        commit_building_request(persist::OP_GAIN_INTIMACY, |player, resources|
            player.gain_intimacy_response(now, resources.max_favor, char_inst_id));
    GainAllIntimacy {} [Ordinary] =>
        commit_building_request(persist::OP_GAIN_ALL_INTIMACY, |player, resources|
            player.gain_all_intimacy_response(now, resources.max_favor));
    GainAssistIntimacy { char_inst_id: i64 } [Ordinary] =>
        commit_building_request(persist::OP_GAIN_ASSIST_INTIMACY, |player, resources|
            player.gain_assist_intimacy_response(now, resources.max_favor, char_inst_id));
    ConfirmPrivateDormIntimacy { char_inst_id: i64 } [Ordinary] =>
        commit_building_request(persist::OP_CONFIRM_PRIVATE_DORM_INTIMACY, |player, resources|
            player.confirm_private_dorm_intimacy_response(char_inst_id, resources.max_favor));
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
    WorkshopDecomposition { furni_id: String, times: i64 } [Ordinary] =>
        commit_building_request(persist::OP_WORKSHOP_DECOMPOSITION, |player, resources|
            player.workshop_decomposition_response(&furni_id, times, &resources.furniture));
    SaveDiyPresetSolution { payload: serde_json::Value } [Ordinary] =>
        commit_building_request(persist::OP_SAVE_DIY_PRESET_SOLUTION, |player, resources|
            player.save_diy_preset_solution_response(&payload, &resources.furniture));
    ChangeDiySolution { room_slot_id: String, solution: serde_json::Value } [Ordinary] =>
        commit_timed_building_request(persist::OP_CHANGE_DIY_SOLUTION, |player, resources|
            player.change_diy_solution_response(now, &room_slot_id, &solution, &resources.furniture));
}

player_operation! {
    BuildingVisitSnapshot {} [Skip] |worker, uid, _now| {
        let player = worker.existing_social_player(uid)?;
        let snapshot = dtnext_rules::social_profile::building_visit_snapshot(&mut player.player, uid);
        ShardReply::json(&snapshot)
    }
}
