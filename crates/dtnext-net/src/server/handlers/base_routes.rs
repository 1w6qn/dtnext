use super::*;
use dtnext_shard::ClueOp;

pub(super) async fn dispatch(ctx: PostContext<'_>) -> Result<Response<Full<Bytes>>, Infallible> {
    let PostContext {
        handler,
        clock,
        state,
        uid,
        body,
        endpoint,
        accept_gzip,
        ..
    } = ctx;
    match handler {
        Handler::SendClue
        | Handler::SendClueAuto
        | Handler::StartInfoShare
        | Handler::GetClueFriendList
        | Handler::GetInfoShareReward
        | Handler::GetInfoShareVisitorsNum
        | Handler::GetRecentVisitors
        | Handler::VisitBuilding
        | Handler::SendEmoji
        | Handler::GetFriendList
        | Handler::GetFriendAndRequestSendList
        | Handler::GetFriendRequestList
        | Handler::SendFriendRequest
        | Handler::ProcessFriendRequest
        | Handler::DeleteFriend
        | Handler::SetFriendAlias
        | Handler::SetStarFriendList
        | Handler::SearchPlayer
        | Handler::GetSortListInfo
        | Handler::ReceiveSocialPoint
        | Handler::SetAssistCharList
        | Handler::SetCardShowMedal
        | Handler::BusinessCardEditNameCard
        | Handler::GetNameCardWithStatus
        | Handler::BusinessCardGetOtherPlayerNameCard
        | Handler::QuestGetAssistList => {
            social::dispatch(
                handler,
                social::Context {
                    endpoint,
                    state,
                    uid,
                    body,
                    clock,
                },
            )
            .await
        }
        Handler::BuildingSync
        | Handler::SettleManufacture
        | Handler::ChangeManufactureSolution
        | Handler::AccelerateSolution
        | Handler::SettleRecycleRoom
        | Handler::BoostRecycleRoom
        | Handler::SettleSale
        | Handler::DeliveryOrder
        | Handler::DeliveryBatchOrder
        | Handler::AccelerateOrder
        | Handler::ChangeStrategy
        | Handler::ChangeSaleSolution
        | Handler::DeleteOrder => {
            building::dispatch(
                handler,
                building::Context { state: &state, uid: &uid, body: &body, clock, status: endpoint.status, accept_gzip },
            ).await
        }
        Handler::BuildRoom => {
            let Some(req) = dtnext_contract::request::BuildingBuildRoomRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::BuildRoom {
                uid: uid_for_shard,
                now,
                room_slot_id: req.room_slot_id,
                room_id: req.room_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UpgradeRoom => {
            let Some(req) = dtnext_contract::request::BuildingUpgradeRoomRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::UpgradeRoom {
                uid: uid_for_shard,
                now,
                room_slot_id: req.room_slot_id,
                target_level: req.target_level,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CompleteUpgradeRoom => {
            let Some(req) = dtnext_contract::request::BuildingUpgradeCompleteRoomRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CompleteUpgradeRoom {
                uid: uid_for_shard,
                now,
                room_slot_id: req.room_slot_id,
                target_level: req.target_level,
                reply,
            })
            .await;
            // 参考实现 res.status(202).send(player.delta)：202 + delta（无 ts、不 gzip）。
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::DegradeRoom => {
            let Some(req) = dtnext_contract::request::BuildingDegradeRoomRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::DegradeRoom {
                uid: uid_for_shard,
                now,
                room_slot_id: req.room_slot_id,
                target_level: req.target_level,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ChangeBgm => {
            let Some(req) = dtnext_contract::request::BuildingChangeBGMRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ChangeBgm {
                uid: uid_for_shard,
                now,
                music_id: req.music_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SetBuildingAssist => {
            let Some(req) = dtnext_contract::request::BuildingSetAssistRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SetBuildingAssist {
                uid: uid_for_shard,
                now,
                slot_type: req.slot_type,
                char_inst_id: req.char_inst_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::BuyLabor => {
            let Some(req) = dtnext_contract::request::BuildingBuyLaborRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::BuyLabor {
                uid: uid_for_shard,
                now,
                buy_count: req.buy_count,
                cost_ap: req.cost_ap,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SetPrivateDormOwner => {
            let Some(req) =
                dtnext_contract::request::BuildingPayloadSetPrivateDormOwnerRequest::parse(&body)
                    .ok()
            else {
                return Ok(bad_request());
            };
            // 参考实现 charInstId ?? charInsId（兼容两种拼写），两者都缺时规则层拒绝 → 200 空 delta。
            let char_inst_id = req.char_inst_id.or(req.char_ins_id);
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SetPrivateDormOwner {
                uid: uid_for_shard,
                now,
                slot_id: req.slot_id,
                char_inst_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CleanRoomSlot => {
            let Some(req) = dtnext_contract::request::BuildingCleanRoomRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CleanRoomSlot {
                uid: uid_for_shard,
                now,
                room_slot_id: req.room_slot_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GetDailyClue => {
            let Some(_req) =
                dtnext_contract::request::BuildingMeetingClueGetDailyClueRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Clue {
                uid: uid_for_shard,
                now,
                op: ClueOp::Daily,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ReceiveClueToStock => {
            let Some(req) =
                dtnext_contract::request::BuildingMeetingClueReceiveClueToStockRequest::parse(
                    &body,
                )
                .ok()
            else {
                return Ok(bad_request());
            };
            // 参考实现收 clues 列表；兼容单数 id 拼写的旧客户端。
            let mut clue_ids = req.clues.unwrap_or_default();
            if clue_ids.is_empty() {
                if let Some(id) = req.id {
                    clue_ids.push(id);
                }
            }
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Clue {
                uid: uid_for_shard,
                now,
                op: ClueOp::Receive { clue_ids },
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::PutClueToTheBoard => {
            let Some(req) =
                dtnext_contract::request::BuildingMeetingCluePutClueToTheBoardRequest::parse(&body)
                    .ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let op = ClueOp::PutBoard {
                clue_id: req.clue_id.or(req.id).unwrap_or_default(),
            };
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Clue {
                uid: uid_for_shard,
                now,
                op,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::PutClueToTheBoardAuto => {
            let Some(_req) =
                dtnext_contract::request::BuildingMeetingClueAutoEquipCluesRequest::parse(&body)
                    .ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Clue {
                uid: uid_for_shard,
                now,
                op: ClueOp::PutBoardAuto,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TakeClueFromBoard => {
            let Some(req) =
                dtnext_contract::request::BuildingMeetingClueTakeClueFromBoardRequest::parse(&body)
                    .ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Clue {
                uid: uid_for_shard,
                now,
                op: ClueOp::TakeBoard { ty: req.ty },
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::DeleteOwnClue => {
            let Some(req) =
                dtnext_contract::request::BuildingMeetingClueDeleteOwnClueRequest::parse(&body)
                    .ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let op = ClueOp::DeleteOwn {
                clue_id: req.clue_id.or(req.id).unwrap_or_default(),
            };
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Clue {
                uid: uid_for_shard,
                now,
                op,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::DeleteReceiveClue => {
            let Some(req) =
                dtnext_contract::request::BuildingMeetingClueDeleteReceiveClueRequest::parse(&body)
                    .ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let op = ClueOp::DeleteReceive {
                clue_id: req.clue_id.or(req.id).unwrap_or_default(),
            };
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Clue {
                uid: uid_for_shard,
                now,
                op,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GetClueBox => {
            let Some(_req) = dtnext_contract::request::BuildingGetClueBoxRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Clue {
                uid: uid_for_shard,
                now,
                op: ClueOp::Box,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GetMeetingroomReward => {
            let Some(_req) =
                dtnext_contract::request::BuildingGetMeetingroomRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Clue {
                uid: uid_for_shard,
                now,
                op: ClueOp::MeetingReward,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GainIntimacy => {
            let Some(req) =
                dtnext_contract::request::CharBuildIncIntimacyRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::GainIntimacy {
                uid: uid_for_shard,
                now,
                char_inst_id: req.char_inst_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GainAllIntimacy => {
            let Some(_req) =
                dtnext_contract::request::BuildingGainAllIntimacyRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::GainAllIntimacy {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GainAssistIntimacy => {
            let Some(req) =
                dtnext_contract::request::CharBuildIncAssistIntimacyRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::GainAssistIntimacy {
                uid: uid_for_shard,
                now,
                char_inst_id: req.char_inst_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ConfirmPrivateDormIntimacy => {
            let Some(req) =
                dtnext_contract::request::BuildingPayloadConfirmPrivateDormIntimacyRequest::parse(
                    &body,
                )
                .ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::ConfirmPrivateDormIntimacy {
                    uid: uid_for_shard,
                    now,
                    char_inst_id: req.char_inst_id,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GetAssistReport => {
            let Some(_req) =
                dtnext_contract::request::BuildingGetAssistReportRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::GetAssistReport {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GetThumbnailUrl => {
            let Some(req) =
                dtnext_contract::request::BuildingGetThumbnailUrlRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::GetThumbnailUrl {
                uid: uid_for_shard,
                solution_ids: req.solution_ids.unwrap_or_default(),
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UpgradeDiyLevel => {
            let Some(_req) =
                dtnext_contract::request::BuildingUpgradeDiyLevelRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::UpgradeDiyLevel {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::WorkshopDecomposition => {
            let Some(req) =
                dtnext_contract::request::BuildingWorkshopDecompositionRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::WorkshopDecomposition {
                uid: uid_for_shard,
                now,
                furni_id: req.furni_id,
                times: req.times,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ChangePresetName => {
            let Some(req) =
                dtnext_contract::request::BuildingDIYRenamePresetSolutionRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let slot_id = req
                .slot_id
                .or_else(|| req.solution_id.map(|value| value.to_string()));
            let name = req.name.or(req.preset_name);
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ChangePresetName {
                uid: uid_for_shard,
                now,
                slot_id,
                name,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SaveDiyPresetSolution => {
            let Some(req) =
                dtnext_contract::request::BuildingDIYSavePresetSolutionRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SaveDiyPresetSolution {
                uid: uid_for_shard,
                now,
                payload: serde_json::json!({
                    "name": req.name,
                    "solutionId": req.solution_id,
                    "roomType": req.room_type,
                    "thumbnail": req.thumbnail,
                    "solution": req.solution,
                }),
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ChangeDiySolution => {
            let Some(req) =
                dtnext_contract::request::BuildingDIYChangeDIYSolutionRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ChangeDiySolution {
                uid: uid_for_shard,
                now,
                room_slot_id: req.room_slot_id,
                solution: req.solution,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::EditLockQueue => {
            let Some(req) =
                dtnext_contract::request::BuildingSaveDormLockRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let lock_pos = if req.lock_pos.is_null() {
                None
            } else {
                Some(req.lock_pos)
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::EditLockQueue {
                uid: uid_for_shard,
                now,
                lock_pos,
                slot_id: req.slot_id,
                locked: req.locked,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UpgradeSpecialization => {
            let Some(req) =
                dtnext_contract::request::UpgradeSpecializationRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::UpgradeSpecialization {
                uid: uid_for_shard,
                now,
                char_inst_id: req.char_inst_id,
                skill_index: req.skill_index,
                target_level: req.target_level,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CompleteUpgradeSpecialization => {
            let Some(_req) =
                dtnext_contract::request::CompleteUpgradeSpecializationRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::CompleteUpgradeSpecialization {
                    uid: uid_for_shard,
                    now,
                    char_inst_id: None,
                    target_skill: None,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ConfirmMessageBoardReward => {
            let Some(_req) =
                dtnext_contract::request::BuildingPayloadConfirmMessageBoardRewardRequest::parse(
                    &body,
                )
                .ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Clue {
                uid: uid_for_shard,
                now,
                op: ClueOp::ConfirmBoardReward,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GetMessageBoardContent => {
            let Some(_req) =
                dtnext_contract::request::BuildingPayloadGetMessageBoardContentRequest::parse(
                    &body,
                )
                .ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Clue {
                uid: uid_for_shard,
                now,
                op: ClueOp::BoardContent,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GetOthersMessageBoardContent => {
            let Ok(req) = dtnext_contract::request::BuildingPayloadGetOthersMessageBoardContentRequest::parse(&body) else {
                return Ok(bad_request());
            };
            if req.uid.as_ref().zip(req.friend_id.as_ref()).is_some_and(|(a,b)| a != b) {
                return Ok(bad_request());
            }
            let Some(target) = req.uid.or(req.friend_id).filter(|target| !target.is_empty() && target != &uid) else {
                return Ok(bad_request());
            };
            if !state.social().read(|graph| graph.has_friend(&uid, &target)) {
                return Ok(bad_request());
            }
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &target, |reply| {
                ShardRequest::MessageBoardSnapshot { uid: target.clone(), now, reply }
            }).await;
            match out {
                Some(Ok(reply)) => Ok(json_ok(dtnext_contract::response::get_others_message_board_content_body(
                    &reply.bytes, dtnext_contract::encode::EMPTY_DELTA,
                ))),
                out => Ok(shard_reply(out, endpoint.status)),
            }
        }
        Handler::WorkshopSynthesis => {
            let Some(req) =
                dtnext_contract::request::BuildingWorkshopSynthesisRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::WorkshopSynthesis {
                uid: uid_for_shard,
                now,
                formula_id: req.formula_id,
                times: req.times,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::AssignChar => {
            let Some(req) = dtnext_contract::request::BuildingAssignCharRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::AssignChar {
                uid: uid_for_shard,
                now,
                room_slot_id: req.room_slot_id,
                char_inst_ids: req.char_inst_ids,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::BatchChangeWorkChar => {
            let Some(req) =
                dtnext_contract::request::BuildingBatchChangeWorkCharRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::BatchChangeWorkChar {
                uid: uid_for_shard,
                now,
                room_slot_id: req.room_slot_id,
                char_inst_ids: req.char_inst_ids,
                reply,
            })
            .await;
            // 参考实现用 202 Accepted（客户端只读 body）。
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::BatchRestChar => {
            let Some(req) =
                dtnext_contract::request::BuildingBatchChangeRestCharRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::BatchRestChar {
                uid: uid_for_shard,
                now,
                char_inst_ids: req.char_inst_ids,
                reply,
            })
            .await;
            // 参考实现返回 200（/building/batchChangeWorkChar 才是 202）。
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UseOnePresetQueue => {
            let Some(req) =
                dtnext_contract::request::BuildingUsePresetQueueRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::UseOnePresetQueue {
                uid: uid_for_shard,
                now,
                room_slot_id: req.slot_id.unwrap_or_default(),
                index: req.index,
                reply,
            })
            .await;
            // 参考实现用 202 Accepted（客户端只读 body）。
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::AddPresetQueue => {
            let Some(req) =
                dtnext_contract::request::BuildingAddPresetQueueRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::AddPresetQueue {
                uid: uid_for_shard,
                now,
                room_slot_id: req.slot_id.unwrap_or_default(),
                char_inst_ids: req.char_inst_ids,
                reply,
            })
            .await;
            // 参考实现 200 + delta（routes.ts:553）。
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::DeletePresetQueue => {
            let Some(req) =
                dtnext_contract::request::BuildingDeletePresetQueueRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::DeletePresetQueue {
                uid: uid_for_shard,
                now,
                room_slot_id: req.slot_id.unwrap_or_default(),
                index: req.index,
                reply,
            })
            .await;
            // 参考实现 200 + delta（routes.ts:561）。
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::EditPresetQueue => {
            let Some(req) =
                dtnext_contract::request::BuildingEditPresetQueueRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::EditPresetQueue {
                uid: uid_for_shard,
                now,
                room_slot_id: req.slot_id.unwrap_or_default(),
                index: req.index,
                queue: req.queue,
                reply,
            })
            .await;
            // 参考实现 200 + delta（routes.ts:569）。
            Ok(shard_reply(out, endpoint.status))
        }
        _ => unreachable!("handler dispatched to the wrong domain"),
    }
}
