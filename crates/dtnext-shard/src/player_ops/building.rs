mod commands;
pub use commands::*;

use crate::{ShardError, ShardReply, ShardResult, ShardWorker};
use crate::execution::{Operation, Periods};
use tokio::sync::oneshot;

impl Operation for BuildingCommand {
    type Output = ShardReply;
    const PERIODS: Periods = Periods::Ordinary;

    fn run(self, worker: &mut ShardWorker, uid: &str, now: i64) -> ShardResult {
        match self {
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
    [Ordinary] |worker, uid, now| worker.assign_char(uid, now, &room_slot_id, &char_inst_ids)
}

player_operation! {
    BatchChangeWorkChar { room_slot_id: Option<String>, char_inst_ids: Option<Vec<i64>> }
    [Ordinary] |worker, uid, now|
        worker.batch_change_work_char(uid, now, room_slot_id.as_deref(), char_inst_ids.as_deref())
}

player_operation! {
    BatchRestChar { char_inst_ids: Option<Vec<i64>> }
    [Ordinary] |worker, uid, now| worker.batch_rest_char(uid, now, char_inst_ids.as_deref())
}

player_operation! {
    UseOnePresetQueue { room_slot_id: String, index: Option<i64> }
    [Ordinary] |worker, uid, now| worker.use_one_preset_queue(uid, now, &room_slot_id, index)
}

player_operation! {
    AddPresetQueue { room_slot_id: String, char_inst_ids: Option<Vec<i64>> }
    [Ordinary] |worker, uid, now|
        worker.add_preset_queue(uid, now, &room_slot_id, char_inst_ids.as_deref())
}

player_operation! {
    DeletePresetQueue { room_slot_id: String, index: Option<i64> }
    [Ordinary] |worker, uid, now| worker.delete_preset_queue(uid, now, &room_slot_id, index)
}

player_operation! {
    EditPresetQueue { room_slot_id: String, index: Option<i64>, queue: Option<Vec<i64>> }
    [Ordinary] |worker, uid, now|
        worker.edit_preset_queue(uid, now, &room_slot_id, index, queue.as_deref())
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
    [Ordinary] |worker, uid, now| worker.change_bgm(uid, now, &music_id)
}

player_operation! {
    SetBuildingAssist { slot_type: i64, char_inst_id: i64 }
    [Ordinary] |worker, uid, now| worker.set_building_assist(uid, now, slot_type, char_inst_id)
}

player_operation! {
    BuyLabor { buy_count: Option<i64>, cost_ap: Option<i64> }
    [Ordinary] |worker, uid, now| worker.buy_labor(uid, now, buy_count, cost_ap)
}

player_operation! {
    SetPrivateDormOwner { slot_id: String, char_inst_id: Option<i64> }
    [Ordinary] |worker, uid, now| worker.set_private_dorm_owner(uid, now, &slot_id, char_inst_id)
}

player_operation! {
    CleanRoomSlot { room_slot_id: String }
    [Ordinary] |worker, uid, now| worker.clean_room_slot(uid, now, &room_slot_id)
}

player_operation! {
    UseItem { item_id: String, inst_id: Option<String>, count: i64 }
    [Ordinary] |worker, uid, now| worker.use_item(uid, now, &item_id, inst_id.as_deref(), count)
}

player_operation! {
    WorkshopSynthesis { formula_id: String, times: i64 }
    [Ordinary] |worker, uid, now| worker.workshop_synthesis(uid, now, &formula_id, times)
}

player_operation! {
    Clue { op: ClueOp }
    [Ordinary] |worker, uid, now| worker.clue(uid, now, &op)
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
    [Ordinary] |worker, uid, now| worker.get_assist_report(uid, now)
}

player_operation! {
    GetThumbnailUrl { solution_ids: Vec<i64> }
    [Skip] |worker, uid, _now| worker.get_thumbnail_url(uid, &solution_ids)
}

player_operation! {
    UpgradeDiyLevel {}
    [Ordinary] |worker, uid, now| worker.upgrade_diy_level(uid, now)
}

player_operation! {
    WorkshopDecomposition { furni_id: String, times: i64 }
    [Ordinary] |worker, uid, now| worker.workshop_decomposition(uid, now, &furni_id, times)
}

player_operation! {
    ChangePresetName { slot_id: Option<String>, name: Option<String> }
    [Ordinary] |worker, uid, now|
        worker.change_preset_name(uid, now, slot_id.as_deref(), name.as_deref())
}

player_operation! {
    SaveDiyPresetSolution { payload: serde_json::Value }
    [Ordinary] |worker, uid, now| worker.save_diy_preset_solution(uid, now, &payload)
}

player_operation! {
    ChangeDiySolution { room_slot_id: String, solution: serde_json::Value }
    [Ordinary] |worker, uid, now| worker.change_diy_solution(uid, now, &room_slot_id, &solution)
}

player_operation! {
    EditLockQueue {
        lock_pos: Option<serde_json::Value>,
        slot_id: Option<String>,
        locked: Option<bool>,
    }
    [Ordinary] |worker, uid, now|
        worker.edit_lock_queue(uid, now, lock_pos.as_ref(), slot_id.as_deref(), locked)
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
        worker.complete_upgrade_specialization(uid, now, char_inst_id, target_skill)
}

pub struct BuildingVisitSnapshot {}

impl Operation for BuildingVisitSnapshot {
    type Output = ShardReply;
    const PERIODS: Periods = Periods::Skip;

    fn run(self, worker: &mut ShardWorker, uid: &str, _now: i64) -> ShardResult {
        let player = worker.existing_social_player(uid)?;
        let snapshot = dtnext_rules::social_profile::building_visit_snapshot(&mut player.player, uid);
        let bytes = serde_json::to_vec(&snapshot).map_err(|error| ShardError::internal(error.to_string()))?;
        Ok(ShardReply { bytes: bytes.into(), gzip: false })
    }
}
