use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use crate::server::{json_ok, send_to_shard, shard_reply};
use dtnext_contract::request;
use dtnext_shard::player_ops;
use player_ops::building::{parse_recycle_cost_items, BuildingCommand, Clue, ClueOp};

pub(crate) async fn sync(ctx: PostContext<'_>, _: ()) -> PlayerResponse {
    ctx.player()
        .execute(BuildingCommand::Sync {
            accept_gzip: ctx.accepts_gzip(),
        })
        .await
}

crate::bindings::forward_commands! {
    building => [player_ops::building] {
        boost_recycle_room(req) prepare {
            let Some(costs) = parse_recycle_cost_items(&req.cost_item_list) else {
                return bad_request();
            };
        } => BuildingCommand::BoostRecycleRoom {
            room_slot_id: req.room_slot_id,
            costs,
        };
        receive_clue_to_stock(req) prepare {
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
        change_preset_name(req) prepare {
            let slot_id = req
                .slot_id
                .or_else(|| req.solution_id.map(|value| value.to_string()));
            let name = req.name.or(req.preset_name);
        } => player_ops::building::ChangePresetName { slot_id, name };
        save_diy_preset_solution(req) =>
            player_ops::building::SaveDiyPresetSolution {
                payload: serde_json::json!({
                    "name": req.name,
                    "solutionId": req.solution_id,
                    "roomType": req.room_type,
                    "thumbnail": req.thumbnail,
                    "solution": req.solution,
                }),
            };
        complete_upgrade_specialization(_) =>
            player_ops::building::CompleteUpgradeSpecialization {
                char_inst_id: None,
                target_skill: None,
            };
    };
    manual { sync, get_others_message_board_content, }
    request {
        clean_room_slot, confirm_private_dorm_intimacy, change_diy_solution,
        upgrade_diy_level, get_assist_report,
    }
    [BuildingCommand] {
        change_manufacture_solution, accelerate_solution, delivery_order, delivery_batch_order,
        accelerate_order, change_strategy, delete_order,
        settle_manufacture, settle_recycle_room, settle_sale, change_sale_solution,
    }
    [Clue { op: ClueOp }] {
        get_daily_clue as Daily, put_clue_to_the_board as PutBoard,
        put_clue_to_the_board_auto as PutBoardAuto, take_clue_from_board as TakeBoard,
        delete_own_clue as DeleteOwn, delete_receive_clue as DeleteReceive,
        get_clue_box as Box, get_meetingroom_reward as MeetingReward,
        confirm_message_board_reward as ConfirmBoardReward,
        get_message_board_content as BoardContent,
    }
}

pub(crate) async fn get_others_message_board_content(
    ctx: PostContext<'_>,
    req: request::BuildingPayloadGetOthersMessageBoardContentRequest,
) -> PlayerResponse {
    let PostContext {
        state,
        uid,
        now,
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
    let out = send_to_shard(
        state,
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
