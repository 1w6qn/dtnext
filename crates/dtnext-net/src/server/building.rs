//! 基建房间、生产、线索与干员进驻的 HTTP 请求。

use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use crate::server::{json_ok, send_to_shard, shard_reply};
use dtnext_contract::request;
use dtnext_shard::player_ops;
use player_ops::building::{parse_recycle_cost_items, BuildingCommand, ClueOp};

pub(crate) async fn sync(ctx: PostContext<'_>, _: ()) -> PlayerResponse {
    ctx.player()
        .execute(BuildingCommand::Sync {
            accept_gzip: ctx.accept_gzip,
        })
        .await
}

pub(crate) async fn settle_manufacture(
    ctx: PostContext<'_>,
    req: request::BuildingSettleManufactRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(BuildingCommand::SettleManufacture {
            room_slot_ids: req.room_slot_ids.unwrap_or_default(),
            supplement: req.supplement.unwrap_or(0),
        })
        .await
}

pub(crate) async fn change_manufacture_solution(
    ctx: PostContext<'_>,
    req: request::BuildingChangeManufactRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(BuildingCommand::ChangeManufactureSolution {
            room_slot_id: req.room_slot_id,
            target_formula_id: req.target_formula_id,
            solution_count: req.solution_count,
        })
        .await
}

pub(crate) async fn accelerate_solution(
    ctx: PostContext<'_>,
    req: request::BuildingManufactLaborAccelRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(BuildingCommand::AccelerateSolution {
            slot_id: req.slot_id,
            cost: req.cost,
        })
        .await
}

pub(crate) async fn settle_recycle_room(
    ctx: PostContext<'_>,
    req: request::BuildingSettleRecycleRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(BuildingCommand::SettleRecycleRoom {
            room_slot_ids: req.room_slot_id_list,
        })
        .await
}

pub(crate) async fn boost_recycle_room(
    ctx: PostContext<'_>,
    req: request::BuildingBoostRecycleRequest,
) -> PlayerResponse {
    let Some(costs) = parse_recycle_cost_items(&req.cost_item_list) else {
        return bad_request();
    };
    ctx.player()
        .execute(BuildingCommand::BoostRecycleRoom {
            room_slot_id: req.room_slot_id,
            costs,
        })
        .await
}

pub(crate) async fn settle_sale(
    ctx: PostContext<'_>,
    req: request::BuildingSettleSaleRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(BuildingCommand::SettleSale {
            room_slot_ids: req.room_slot_id_list.unwrap_or_default(),
        })
        .await
}

pub(crate) async fn delivery_order(
    ctx: PostContext<'_>,
    req: request::BuildingTradingDeliveryRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(BuildingCommand::DeliveryOrder {
            slot_id: req.slot_id,
            order_id: req.order_id,
        })
        .await
}

pub(crate) async fn delivery_batch_order(
    ctx: PostContext<'_>,
    req: request::BuildingDeliveryBatchOrderRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(BuildingCommand::DeliveryBatchOrder {
            slot_list: req.slot_list,
        })
        .await
}

pub(crate) async fn accelerate_order(
    ctx: PostContext<'_>,
    req: request::BuildingTradingLaborAccelRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(BuildingCommand::AccelerateOrder {
            slot_id: req.slot_id,
            order_id: req.order_id,
            cost: req.cost,
        })
        .await
}

pub(crate) async fn change_strategy(
    ctx: PostContext<'_>,
    req: request::BuildingTradingChangeStrategyRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(BuildingCommand::ChangeStrategy {
            slot_id: req.slot_id,
            strategy: req.strategy,
        })
        .await
}

pub(crate) async fn change_sale_solution(
    ctx: PostContext<'_>,
    req: request::BuildingChangeShopRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(BuildingCommand::ChangeSaleSolution {
            slot_id: req.room_slot_id,
            strategy: req.target_formula_id,
            stock_limit: req.solution_count,
        })
        .await
}

pub(crate) async fn delete_order(
    ctx: PostContext<'_>,
    req: request::BuildingTradingDeleteOrderRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(BuildingCommand::DeleteOrder {
            slot_id: req.slot_id,
            order_id: req.order_id,
        })
        .await
}

pub(crate) async fn build_room(
    ctx: PostContext<'_>,
    req: request::BuildingBuildRoomRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::BuildRoom {
            room_slot_id: req.room_slot_id,
            room_id: req.room_id,
        })
        .await
}

pub(crate) async fn upgrade_room(
    ctx: PostContext<'_>,
    req: request::BuildingUpgradeRoomRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::UpgradeRoom {
            room_slot_id: req.room_slot_id,
            target_level: req.target_level,
        })
        .await
}

pub(crate) async fn complete_upgrade_room(
    ctx: PostContext<'_>,
    req: request::BuildingUpgradeCompleteRoomRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::CompleteUpgradeRoom {
            room_slot_id: req.room_slot_id,
            target_level: req.target_level,
        })
        .await
}

pub(crate) async fn degrade_room(
    ctx: PostContext<'_>,
    req: request::BuildingDegradeRoomRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::DegradeRoom {
            room_slot_id: req.room_slot_id,
            target_level: req.target_level,
        })
        .await
}

pub(crate) async fn change_bgm(
    ctx: PostContext<'_>,
    req: request::BuildingChangeBGMRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::ChangeBgm {
            music_id: req.music_id,
        })
        .await
}

pub(crate) async fn set_building_assist(
    ctx: PostContext<'_>,
    req: request::BuildingSetAssistRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::SetBuildingAssist {
            slot_type: req.slot_type,
            char_inst_id: req.char_inst_id,
        })
        .await
}

pub(crate) async fn buy_labor(
    ctx: PostContext<'_>,
    req: request::BuildingBuyLaborRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::BuyLabor {
            buy_count: req.buy_count,
            cost_ap: req.cost_ap,
        })
        .await
}

pub(crate) async fn set_private_dorm_owner(
    ctx: PostContext<'_>,
    req: request::BuildingPayloadSetPrivateDormOwnerRequest,
) -> PlayerResponse {
    // 参考实现 charInstId ?? charInsId（兼容两种拼写），两者都缺时规则层拒绝 → 200 空 delta。
    let char_inst_id = req.char_inst_id.or(req.char_ins_id);
    ctx.player()
        .execute(player_ops::building::SetPrivateDormOwner {
            slot_id: req.slot_id,
            char_inst_id,
        })
        .await
}

pub(crate) async fn clean_room_slot(
    ctx: PostContext<'_>,
    req: request::BuildingCleanRoomRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::CleanRoomSlot {
            room_slot_id: req.room_slot_id,
        })
        .await
}

pub(crate) async fn get_daily_clue(
    ctx: PostContext<'_>,
    _: request::BuildingMeetingClueGetDailyClueRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::Clue { op: ClueOp::Daily })
        .await
}

pub(crate) async fn receive_clue_to_stock(
    ctx: PostContext<'_>,
    req: request::BuildingMeetingClueReceiveClueToStockRequest,
) -> PlayerResponse {
    // 参考实现收 clues 列表；兼容单数 id 拼写的旧客户端。
    let mut clue_ids = req.clues.unwrap_or_default();
    if clue_ids.is_empty() {
        if let Some(id) = req.id {
            clue_ids.push(id);
        }
    }
    ctx.player()
        .execute(player_ops::building::Clue {
            op: ClueOp::Receive { clue_ids },
        })
        .await
}

pub(crate) async fn put_clue_to_the_board(
    ctx: PostContext<'_>,
    req: request::BuildingMeetingCluePutClueToTheBoardRequest,
) -> PlayerResponse {
    let op = ClueOp::PutBoard {
        clue_id: req.clue_id.or(req.id).unwrap_or_default(),
    };
    ctx.player()
        .execute(player_ops::building::Clue { op })
        .await
}

pub(crate) async fn put_clue_to_the_board_auto(
    ctx: PostContext<'_>,
    _: request::BuildingMeetingClueAutoEquipCluesRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::Clue {
            op: ClueOp::PutBoardAuto,
        })
        .await
}

pub(crate) async fn take_clue_from_board(
    ctx: PostContext<'_>,
    req: request::BuildingMeetingClueTakeClueFromBoardRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::Clue {
            op: ClueOp::TakeBoard { ty: req.ty },
        })
        .await
}

pub(crate) async fn delete_own_clue(
    ctx: PostContext<'_>,
    req: request::BuildingMeetingClueDeleteOwnClueRequest,
) -> PlayerResponse {
    let op = ClueOp::DeleteOwn {
        clue_id: req.clue_id.or(req.id).unwrap_or_default(),
    };
    ctx.player()
        .execute(player_ops::building::Clue { op })
        .await
}

pub(crate) async fn delete_receive_clue(
    ctx: PostContext<'_>,
    req: request::BuildingMeetingClueDeleteReceiveClueRequest,
) -> PlayerResponse {
    let op = ClueOp::DeleteReceive {
        clue_id: req.clue_id.or(req.id).unwrap_or_default(),
    };
    ctx.player()
        .execute(player_ops::building::Clue { op })
        .await
}

pub(crate) async fn get_clue_box(
    ctx: PostContext<'_>,
    _: request::BuildingGetClueBoxRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::Clue { op: ClueOp::Box })
        .await
}

pub(crate) async fn get_meetingroom_reward(
    ctx: PostContext<'_>,
    _: request::BuildingGetMeetingroomRewardRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::Clue {
            op: ClueOp::MeetingReward,
        })
        .await
}

pub(crate) async fn gain_intimacy(
    ctx: PostContext<'_>,
    req: request::CharBuildIncIntimacyRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::GainIntimacy {
            char_inst_id: req.char_inst_id,
        })
        .await
}

pub(crate) async fn gain_all_intimacy(
    ctx: PostContext<'_>,
    _: request::BuildingGainAllIntimacyRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::GainAllIntimacy {})
        .await
}

pub(crate) async fn gain_assist_intimacy(
    ctx: PostContext<'_>,
    req: request::CharBuildIncAssistIntimacyRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::GainAssistIntimacy {
            char_inst_id: req.char_inst_id,
        })
        .await
}

pub(crate) async fn confirm_private_dorm_intimacy(
    ctx: PostContext<'_>,
    req: request::BuildingPayloadConfirmPrivateDormIntimacyRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::ConfirmPrivateDormIntimacy {
            char_inst_id: req.char_inst_id,
        })
        .await
}

pub(crate) async fn get_assist_report(
    ctx: PostContext<'_>,
    _: request::BuildingGetAssistReportRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::GetAssistReport {})
        .await
}

pub(crate) async fn get_thumbnail_url(
    ctx: PostContext<'_>,
    req: request::BuildingGetThumbnailUrlRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::GetThumbnailUrl {
            solution_ids: req.solution_ids.unwrap_or_default(),
        })
        .await
}

pub(crate) async fn upgrade_diy_level(
    ctx: PostContext<'_>,
    _: request::BuildingUpgradeDiyLevelRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::UpgradeDiyLevel {})
        .await
}

pub(crate) async fn workshop_decomposition(
    ctx: PostContext<'_>,
    req: request::BuildingWorkshopDecompositionRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::WorkshopDecomposition {
            furni_id: req.furni_id,
            times: req.times,
        })
        .await
}

pub(crate) async fn change_preset_name(
    ctx: PostContext<'_>,
    req: request::BuildingDIYRenamePresetSolutionRequest,
) -> PlayerResponse {
    let slot_id = req
        .slot_id
        .or_else(|| req.solution_id.map(|value| value.to_string()));
    let name = req.name.or(req.preset_name);
    ctx.player()
        .execute(player_ops::building::ChangePresetName { slot_id, name })
        .await
}

pub(crate) async fn save_diy_preset_solution(
    ctx: PostContext<'_>,
    req: request::BuildingDIYSavePresetSolutionRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::SaveDiyPresetSolution {
            payload: serde_json::json!({
                "name": req.name,
                "solutionId": req.solution_id,
                "roomType": req.room_type,
                "thumbnail": req.thumbnail,
                "solution": req.solution,
            }),
        })
        .await
}

pub(crate) async fn change_diy_solution(
    ctx: PostContext<'_>,
    req: request::BuildingDIYChangeDIYSolutionRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::ChangeDiySolution {
            room_slot_id: req.room_slot_id,
            solution: req.solution,
        })
        .await
}

pub(crate) async fn edit_lock_queue(
    ctx: PostContext<'_>,
    req: request::BuildingSaveDormLockRequest,
) -> PlayerResponse {
    let lock_pos = if req.lock_pos.is_null() {
        None
    } else {
        Some(req.lock_pos)
    };
    ctx.player()
        .execute(player_ops::building::EditLockQueue {
            lock_pos,
            slot_id: req.slot_id,
            locked: req.locked,
        })
        .await
}

pub(crate) async fn upgrade_specialization(
    ctx: PostContext<'_>,
    req: request::UpgradeSpecializationRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::UpgradeSpecialization {
            char_inst_id: req.char_inst_id,
            skill_index: req.skill_index,
            target_level: req.target_level,
        })
        .await
}

pub(crate) async fn complete_upgrade_specialization(
    ctx: PostContext<'_>,
    _: request::CompleteUpgradeSpecializationRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::CompleteUpgradeSpecialization {
            char_inst_id: None,
            target_skill: None,
        })
        .await
}

pub(crate) async fn confirm_message_board_reward(
    ctx: PostContext<'_>,
    _: request::BuildingPayloadConfirmMessageBoardRewardRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::Clue {
            op: ClueOp::ConfirmBoardReward,
        })
        .await
}

pub(crate) async fn get_message_board_content(
    ctx: PostContext<'_>,
    _: request::BuildingPayloadGetMessageBoardContentRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::Clue {
            op: ClueOp::BoardContent,
        })
        .await
}

pub(crate) async fn get_others_message_board_content(
    ctx: PostContext<'_>,
    req: request::BuildingPayloadGetOthersMessageBoardContentRequest,
) -> PlayerResponse {
    let PostContext {
        state,
        uid,
        clock,
        endpoint,
        ..
    } = ctx;
    if req
        .uid
        .as_ref()
        .zip(req.friend_id.as_ref())
        .is_some_and(|(a, b)| a != b)
    {
        return bad_request();
    }
    let Some(target) = req
        .uid
        .or(req.friend_id)
        .filter(|target| !target.is_empty() && target != &uid)
    else {
        return bad_request();
    };
    if !state.social().read(|graph| graph.has_friend(&uid, &target)) {
        return bad_request();
    }
    let now = clock.server_time_seconds();
    let out = send_to_shard(
        &state,
        &target,
        now,
        player_ops::social::MessageBoardSnapshot {},
    )
    .await;
    match out {
        Some(Ok(reply)) => json_ok(
            dtnext_contract::response::get_others_message_board_content_body(
                &reply.bytes,
                dtnext_contract::encode::EMPTY_DELTA,
            ),
        ),
        out => shard_reply(out, endpoint.status),
    }
}

pub(crate) async fn workshop_synthesis(
    ctx: PostContext<'_>,
    req: request::BuildingWorkshopSynthesisRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::WorkshopSynthesis {
            formula_id: req.formula_id,
            times: req.times,
        })
        .await
}

pub(crate) async fn assign_char(
    ctx: PostContext<'_>,
    req: request::BuildingAssignCharRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::AssignChar {
            room_slot_id: req.room_slot_id,
            char_inst_ids: req.char_inst_ids,
        })
        .await
}

pub(crate) async fn batch_change_work_char(
    ctx: PostContext<'_>,
    req: request::BuildingBatchChangeWorkCharRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::BatchChangeWorkChar {
            room_slot_id: req.room_slot_id,
            char_inst_ids: req.char_inst_ids,
        })
        .await
}

pub(crate) async fn batch_rest_char(
    ctx: PostContext<'_>,
    req: request::BuildingBatchChangeRestCharRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::BatchRestChar {
            char_inst_ids: req.char_inst_ids,
        })
        .await
}

pub(crate) async fn use_one_preset_queue(
    ctx: PostContext<'_>,
    req: request::BuildingUsePresetQueueRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::UseOnePresetQueue {
            room_slot_id: req.slot_id.unwrap_or_default(),
            index: req.index,
        })
        .await
}

pub(crate) async fn add_preset_queue(
    ctx: PostContext<'_>,
    req: request::BuildingAddPresetQueueRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::AddPresetQueue {
            room_slot_id: req.slot_id.unwrap_or_default(),
            char_inst_ids: req.char_inst_ids,
        })
        .await
}

pub(crate) async fn delete_preset_queue(
    ctx: PostContext<'_>,
    req: request::BuildingDeletePresetQueueRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::DeletePresetQueue {
            room_slot_id: req.slot_id.unwrap_or_default(),
            index: req.index,
        })
        .await
}

pub(crate) async fn edit_preset_queue(
    ctx: PostContext<'_>,
    req: request::BuildingEditPresetQueueRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(player_ops::building::EditPresetQueue {
            room_slot_id: req.slot_id.unwrap_or_default(),
            index: req.index,
            queue: req.queue,
        })
        .await
}
