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

crate::bindings::player_commands! {
    settle_manufacture(req: request::BuildingSettleManufactRequest) =>
        BuildingCommand::SettleManufacture {
            room_slot_ids: req.room_slot_ids.unwrap_or_default(),
            supplement: req.supplement.unwrap_or(0),
        };
    change_manufacture_solution(req: request::BuildingChangeManufactRequest) =>
        BuildingCommand::ChangeManufactureSolution {
            room_slot_id: req.room_slot_id,
            target_formula_id: req.target_formula_id,
            solution_count: req.solution_count,
        };
    accelerate_solution(req: request::BuildingManufactLaborAccelRequest) =>
        BuildingCommand::AccelerateSolution {
            slot_id: req.slot_id,
            cost: req.cost,
        };
    settle_recycle_room(req: request::BuildingSettleRecycleRequest) =>
        BuildingCommand::SettleRecycleRoom {
            room_slot_ids: req.room_slot_id_list,
        };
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

crate::bindings::player_commands! {
    settle_sale(req: request::BuildingSettleSaleRequest) => BuildingCommand::SettleSale {
        room_slot_ids: req.room_slot_id_list.unwrap_or_default(),
    };
    delivery_order(req: request::BuildingTradingDeliveryRequest) =>
        BuildingCommand::DeliveryOrder {
            slot_id: req.slot_id,
            order_id: req.order_id,
        };
    delivery_batch_order(req: request::BuildingDeliveryBatchOrderRequest) =>
        BuildingCommand::DeliveryBatchOrder {
            slot_list: req.slot_list,
        };
    accelerate_order(req: request::BuildingTradingLaborAccelRequest) =>
        BuildingCommand::AccelerateOrder {
            slot_id: req.slot_id,
            order_id: req.order_id,
            cost: req.cost,
        };
    change_strategy(req: request::BuildingTradingChangeStrategyRequest) =>
        BuildingCommand::ChangeStrategy {
            slot_id: req.slot_id,
            strategy: req.strategy,
        };
    change_sale_solution(req: request::BuildingChangeShopRequest) =>
        BuildingCommand::ChangeSaleSolution {
            slot_id: req.room_slot_id,
            strategy: req.target_formula_id,
            stock_limit: req.solution_count,
        };
    delete_order(req: request::BuildingTradingDeleteOrderRequest) => BuildingCommand::DeleteOrder {
        slot_id: req.slot_id,
        order_id: req.order_id,
    };
    build_room(req: request::BuildingBuildRoomRequest) => player_ops::building::BuildRoom {
        room_slot_id: req.room_slot_id,
        room_id: req.room_id,
    };
    upgrade_room(req: request::BuildingUpgradeRoomRequest) => player_ops::building::UpgradeRoom {
        room_slot_id: req.room_slot_id,
        target_level: req.target_level,
    };
    complete_upgrade_room(req: request::BuildingUpgradeCompleteRoomRequest) =>
        player_ops::building::CompleteUpgradeRoom {
            room_slot_id: req.room_slot_id,
            target_level: req.target_level,
        };
    degrade_room(req: request::BuildingDegradeRoomRequest) => player_ops::building::DegradeRoom {
        room_slot_id: req.room_slot_id,
        target_level: req.target_level,
    };
    change_bgm(req: request::BuildingChangeBGMRequest) => player_ops::building::ChangeBgm {
        music_id: req.music_id,
    };
    set_building_assist(req: request::BuildingSetAssistRequest) =>
        player_ops::building::SetBuildingAssist {
            slot_type: req.slot_type,
            char_inst_id: req.char_inst_id,
        };
    buy_labor(req: request::BuildingBuyLaborRequest) => player_ops::building::BuyLabor {
        buy_count: req.buy_count,
        cost_ap: req.cost_ap,
    };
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

crate::bindings::player_commands! {
    clean_room_slot(req: request::BuildingCleanRoomRequest) =>
        player_ops::building::CleanRoomSlot {
            room_slot_id: req.room_slot_id,
        };
    get_daily_clue(_: request::BuildingMeetingClueGetDailyClueRequest) =>
        player_ops::building::Clue { op: ClueOp::Daily };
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

crate::bindings::player_commands! {
    put_clue_to_the_board_auto(_: request::BuildingMeetingClueAutoEquipCluesRequest) =>
        player_ops::building::Clue {
            op: ClueOp::PutBoardAuto,
        };
    take_clue_from_board(req: request::BuildingMeetingClueTakeClueFromBoardRequest) =>
        player_ops::building::Clue {
            op: ClueOp::TakeBoard { ty: req.ty },
        };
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

crate::bindings::player_commands! {
    get_clue_box(_: request::BuildingGetClueBoxRequest) =>
        player_ops::building::Clue { op: ClueOp::Box };
    get_meetingroom_reward(_: request::BuildingGetMeetingroomRewardRequest) =>
        player_ops::building::Clue {
            op: ClueOp::MeetingReward,
        };
    gain_intimacy(req: request::CharBuildIncIntimacyRequest) =>
        player_ops::building::GainIntimacy {
            char_inst_id: req.char_inst_id,
        };
    gain_all_intimacy(_: request::BuildingGainAllIntimacyRequest) =>
        player_ops::building::GainAllIntimacy {};
    gain_assist_intimacy(req: request::CharBuildIncAssistIntimacyRequest) =>
        player_ops::building::GainAssistIntimacy {
            char_inst_id: req.char_inst_id,
        };
    confirm_private_dorm_intimacy(req: request::BuildingPayloadConfirmPrivateDormIntimacyRequest) =>
        player_ops::building::ConfirmPrivateDormIntimacy {
            char_inst_id: req.char_inst_id,
        };
    get_assist_report(_: request::BuildingGetAssistReportRequest) =>
        player_ops::building::GetAssistReport {};
    get_thumbnail_url(req: request::BuildingGetThumbnailUrlRequest) =>
        player_ops::building::GetThumbnailUrl {
            solution_ids: req.solution_ids.unwrap_or_default(),
        };
    upgrade_diy_level(_: request::BuildingUpgradeDiyLevelRequest) =>
        player_ops::building::UpgradeDiyLevel {};
    workshop_decomposition(req: request::BuildingWorkshopDecompositionRequest) =>
        player_ops::building::WorkshopDecomposition {
            furni_id: req.furni_id,
            times: req.times,
        };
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

crate::bindings::player_commands! {
    save_diy_preset_solution(req: request::BuildingDIYSavePresetSolutionRequest) =>
        player_ops::building::SaveDiyPresetSolution {
            payload: serde_json::json!({
                "name": req.name,
                "solutionId": req.solution_id,
                "roomType": req.room_type,
                "thumbnail": req.thumbnail,
                "solution": req.solution,
            }),
        };
    change_diy_solution(req: request::BuildingDIYChangeDIYSolutionRequest) =>
        player_ops::building::ChangeDiySolution {
            room_slot_id: req.room_slot_id,
            solution: req.solution,
        };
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

crate::bindings::player_commands! {
    upgrade_specialization(req: request::UpgradeSpecializationRequest) =>
        player_ops::building::UpgradeSpecialization {
            char_inst_id: req.char_inst_id,
            skill_index: req.skill_index,
            target_level: req.target_level,
        };
    complete_upgrade_specialization(_: request::CompleteUpgradeSpecializationRequest) =>
        player_ops::building::CompleteUpgradeSpecialization {
            char_inst_id: None,
            target_skill: None,
        };
    confirm_message_board_reward(_: request::BuildingPayloadConfirmMessageBoardRewardRequest) =>
        player_ops::building::Clue {
            op: ClueOp::ConfirmBoardReward,
        };
    get_message_board_content(_: request::BuildingPayloadGetMessageBoardContentRequest) =>
        player_ops::building::Clue {
            op: ClueOp::BoardContent,
        };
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

crate::bindings::player_commands! {
    workshop_synthesis(req: request::BuildingWorkshopSynthesisRequest) =>
        player_ops::building::WorkshopSynthesis {
            formula_id: req.formula_id,
            times: req.times,
        };
    assign_char(req: request::BuildingAssignCharRequest) => player_ops::building::AssignChar {
        room_slot_id: req.room_slot_id,
        char_inst_ids: req.char_inst_ids,
    };
    batch_change_work_char(req: request::BuildingBatchChangeWorkCharRequest) =>
        player_ops::building::BatchChangeWorkChar {
            room_slot_id: req.room_slot_id,
            char_inst_ids: req.char_inst_ids,
        };
    batch_rest_char(req: request::BuildingBatchChangeRestCharRequest) =>
        player_ops::building::BatchRestChar {
            char_inst_ids: req.char_inst_ids,
        };
    use_one_preset_queue(req: request::BuildingUsePresetQueueRequest) =>
        player_ops::building::UseOnePresetQueue {
            room_slot_id: req.slot_id.unwrap_or_default(),
            index: req.index,
        };
    add_preset_queue(req: request::BuildingAddPresetQueueRequest) =>
        player_ops::building::AddPresetQueue {
            room_slot_id: req.slot_id.unwrap_or_default(),
            char_inst_ids: req.char_inst_ids,
        };
    delete_preset_queue(req: request::BuildingDeletePresetQueueRequest) =>
        player_ops::building::DeletePresetQueue {
            room_slot_id: req.slot_id.unwrap_or_default(),
            index: req.index,
        };
    edit_preset_queue(req: request::BuildingEditPresetQueueRequest) =>
        player_ops::building::EditPresetQueue {
            room_slot_id: req.slot_id.unwrap_or_default(),
            index: req.index,
            queue: req.queue,
        };
}
