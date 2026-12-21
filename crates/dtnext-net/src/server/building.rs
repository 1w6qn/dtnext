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

crate::bindings::forward_commands! {
    building;
    [BuildingCommand] {
        change_manufacture_solution, accelerate_solution, delivery_order, delivery_batch_order,
        accelerate_order, change_strategy, delete_order,
    }
    [player_ops::building] {
        build_room, upgrade_room, complete_upgrade_room, degrade_room, change_bgm,
        set_building_assist, clean_room_slot, gain_intimacy, gain_assist_intimacy,
        confirm_private_dorm_intimacy, workshop_decomposition, change_diy_solution,
        upgrade_specialization, workshop_synthesis, assign_char, batch_change_work_char,
        batch_rest_char,
    }
}

crate::bindings::player_commands! {
    settle_manufacture(req: request::BuildingSettleManufactRequest) =>
        BuildingCommand::SettleManufacture {
            room_slot_ids: req.room_slot_ids.unwrap_or_default(),
            supplement: req.supplement.unwrap_or(0),
        };
    settle_recycle_room(req: request::BuildingSettleRecycleRequest) =>
        BuildingCommand::SettleRecycleRoom {
            room_slot_ids: req.room_slot_id_list,
        };
    boost_recycle_room(req: request::BuildingBoostRecycleRequest) prepare {
        let Some(costs) = parse_recycle_cost_items(&req.cost_item_list) else {
            return bad_request();
        };
    } => BuildingCommand::BoostRecycleRoom {
        room_slot_id: req.room_slot_id,
        costs,
    };
    settle_sale(req: request::BuildingSettleSaleRequest) => BuildingCommand::SettleSale {
        room_slot_ids: req.room_slot_id_list.unwrap_or_default(),
    };
    change_sale_solution(req: request::BuildingChangeShopRequest) =>
        BuildingCommand::ChangeSaleSolution {
            slot_id: req.room_slot_id,
            strategy: req.target_formula_id,
            stock_limit: req.solution_count,
        };
    buy_labor(request::BuildingBuyLaborRequest => player_ops::building::BuyLabor { buy_count, cost_ap });
    set_private_dorm_owner(req: request::BuildingPayloadSetPrivateDormOwnerRequest) prepare {
        // 客户端存在 charInstId 和 charInsId 两种拼写。
        let char_inst_id = req.char_inst_id.or(req.char_ins_id);
    } => player_ops::building::SetPrivateDormOwner {
        slot_id: req.slot_id,
        char_inst_id,
    };
    get_daily_clue(_: request::BuildingMeetingClueGetDailyClueRequest) =>
        player_ops::building::Clue { op: ClueOp::Daily };
    receive_clue_to_stock(req: request::BuildingMeetingClueReceiveClueToStockRequest) prepare {
        // 旧客户端可能用单个 id 代替 clues 列表。
        let mut clue_ids = req.clues.unwrap_or_default();
        if clue_ids.is_empty() {
            if let Some(id) = req.id {
                clue_ids.push(id);
            }
        }
    } => player_ops::building::Clue {
        op: ClueOp::Receive { clue_ids },
    };
    put_clue_to_the_board(req: request::BuildingMeetingCluePutClueToTheBoardRequest) prepare {
        let op = ClueOp::PutBoard {
            clue_id: req.clue_id.or(req.id).unwrap_or_default(),
        };
    } => player_ops::building::Clue { op };
    put_clue_to_the_board_auto(_: request::BuildingMeetingClueAutoEquipCluesRequest) =>
        player_ops::building::Clue {
            op: ClueOp::PutBoardAuto,
        };
    take_clue_from_board(req: request::BuildingMeetingClueTakeClueFromBoardRequest) =>
        player_ops::building::Clue {
            op: ClueOp::TakeBoard { ty: req.ty },
        };
    delete_own_clue(req: request::BuildingMeetingClueDeleteOwnClueRequest) prepare {
        let op = ClueOp::DeleteOwn {
            clue_id: req.clue_id.or(req.id).unwrap_or_default(),
        };
    } => player_ops::building::Clue { op };
    delete_receive_clue(req: request::BuildingMeetingClueDeleteReceiveClueRequest) prepare {
        let op = ClueOp::DeleteReceive {
            clue_id: req.clue_id.or(req.id).unwrap_or_default(),
        };
    } => player_ops::building::Clue { op };
    get_clue_box(_: request::BuildingGetClueBoxRequest) =>
        player_ops::building::Clue { op: ClueOp::Box };
    get_meetingroom_reward(_: request::BuildingGetMeetingroomRewardRequest) =>
        player_ops::building::Clue {
            op: ClueOp::MeetingReward,
        };
    gain_all_intimacy(_: request::BuildingGainAllIntimacyRequest) =>
        player_ops::building::GainAllIntimacy {};
    get_assist_report(_: request::BuildingGetAssistReportRequest) =>
        player_ops::building::GetAssistReport {};
    get_thumbnail_url(req: request::BuildingGetThumbnailUrlRequest) =>
        player_ops::building::GetThumbnailUrl {
            solution_ids: req.solution_ids.unwrap_or_default(),
        };
    upgrade_diy_level(_: request::BuildingUpgradeDiyLevelRequest) =>
        player_ops::building::UpgradeDiyLevel {};
    change_preset_name(req: request::BuildingDIYRenamePresetSolutionRequest) prepare {
        let slot_id = req
            .slot_id
            .or_else(|| req.solution_id.map(|value| value.to_string()));
        let name = req.name.or(req.preset_name);
    } => player_ops::building::ChangePresetName { slot_id, name };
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
    edit_lock_queue(req: request::BuildingSaveDormLockRequest) prepare {
        let lock_pos = if req.lock_pos.is_null() {
            None
        } else {
            Some(req.lock_pos)
        };
    } => player_ops::building::EditLockQueue {
        lock_pos,
        slot_id: req.slot_id,
        locked: req.locked,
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
    if !state.social.read(|graph| graph.has_friend(&uid, &target)) {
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
