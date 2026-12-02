//! 每个分片线程的玩家优先事件循环与控制队列调度。

use super::*;
use crate::resources::{ShardResources, ShardSettings};
use dtnext_rules::vec_break::BattleMode;

mod rlv2;

pub(super) fn run_shard(
    id: usize,
    shards: usize,
    seed: PlayerSeed,
    rx: Receiver<ShardRequest>,
    ctx_rx: Receiver<ControlRequest>,
    resources: Arc<ShardResources>,
    settings: ShardSettings,
    opened: Option<ShardStore>,
) {
    // 空闲分片也要按间隔落快照：`recv` 只在有请求时返回，若一直静默就不会触发
    // maybe_snapshot，进程被 kill -9 时状态库还停留在旧快照。用带超时的 recv 轮询。
    let poll_interval = Duration::from_millis((settings.snapshot_interval_ms / 2).clamp(50, 1_000));
    let mut worker = ShardWorker::new(id, seed, resources, settings, opened);
    worker.recover_arkhub_exchanges(id, shards);
    let mut requested_shutdown = false;
    loop {
        let req = match rx.recv_timeout(poll_interval) {
            Ok(req) => req,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                // 空闲轮询档期：先把管理面控制命令处理掉，再落快照。
                drain_control(&mut worker, &ctx_rx, 8);
                worker.recover_arkhub_exchanges(id, shards);
                worker.maybe_snapshot();
                continue;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        };
        // 必须早于业务与 delta 编码：部分结算先执行后记业务 WAL，不能在 log_record 中刷新。
        if let Some((uid, now)) = req.mission_period_context() {
            if let Err(err) = worker.prepare_social_period(uid, now) {
                tracing::error!(uid,error=?err,"prepare social period failed");
                continue;
            }
            if let Err(err) = worker.prepare_mission_period(uid, now) {
                tracing::error!(uid, error = %err, "prepare mission period failed; rejecting request");
                continue;
            }
        }
        match req {
            ShardRequest::AutoChess { uid, now, action, args, reply } => {
                let _ = reply.send(worker.autochess_command(&uid, now, action, &args));
            }
            ShardRequest::AutoChessVerify1 { uid, now, action, args, reply } => {
                let _ = reply.send(worker.autochess_verify1_command(&uid, now, action, &args));
            }
            ShardRequest::EnemyDuelCommand { uid, now, action, args, reply } => {
                let _ = reply.send(worker.enemy_duel_command(&uid, now, &action, &args));
            }
            ShardRequest::MultiplayV3 { uid, now, action, args, reply } => {
                let _ = reply.send(worker.multiplay_v3_command(&uid, now, action, &args));
            }
            ShardRequest::Multiplay { uid, now, action, args, reply } => {
                let _ = reply.send(worker.multiplay_command(&uid, now, action, &args));
            }
            ShardRequest::MultiplayVerify2 { uid, now, action, args, reply } => {
                let _ = reply.send(worker.multiplay_verify2_command(&uid, now, action, &args));
            }
            ShardRequest::Arkhub { uid, now, command, reply } => {
                let _ = reply.send(worker.arkhub_command(&uid, now, command));
            }
            ShardRequest::SandboxV2 { uid, now, action, args, reply } => {
                let _ = reply.send(worker.sandbox_v2_command(&uid, now, action, &args));
            }
            ShardRequest::SandboxV3 { uid, now, action, args, reply } => {
                let _ = reply.send(worker.sandbox_v3_command(&uid, now, action, &args));
            }
            ShardRequest::Rlv2 {
                uid,
                now,
                command,
                reply,
            } => {
                let out = rlv2::dispatch(&mut worker, &uid, now, command);
                let _ = reply.send(out);
            }
            ShardRequest::SyncData {
                uid,
                ts,
                accept_gzip,
                reply,
            } => {
                let out = worker.sync_data(&uid, ts, accept_gzip);
                let _ = reply.send(out);
            }
            ShardRequest::SyncStatus { uid, ts, reply } => {
                let out = worker.sync_status(&uid, ts);
                let _ = reply.send(out);
            }
            ShardRequest::SyncPushMessage { uid, ts, reply } => {
                let out = worker.sync_push_message(&uid, ts);
                let _ = reply.send(out);
            }
            ShardRequest::BuildingSync {
                uid,
                ts,
                accept_gzip,
                reply,
            } => {
                let out = worker.building_sync(&uid, ts, accept_gzip);
                let _ = reply.send(out);
            }
            ShardRequest::SettleManufacture {
                uid,
                now,
                room_slot_ids,
                supplement,
                reply,
            } => {
                let out = worker.settle_manufacture(&uid, now, &room_slot_ids, supplement);
                let _ = reply.send(out);
            }
            ShardRequest::SettleRecycleRoom {
                uid,
                now,
                room_slot_ids,
                reply,
            } => {
                let out = worker.settle_recycle_room(&uid, now, &room_slot_ids);
                let _ = reply.send(out);
            }
            ShardRequest::BoostRecycleRoom {
                uid,
                now,
                room_slot_id,
                costs,
                reply,
            } => {
                let out = worker.boost_recycle_room(&uid, now, &room_slot_id, &costs);
                let _ = reply.send(out);
            }
            ShardRequest::AssignChar {
                uid,
                now,
                room_slot_id,
                char_inst_ids,
                reply,
            } => {
                let out = worker.assign_char(&uid, now, &room_slot_id, &char_inst_ids);
                let _ = reply.send(out);
            }
            ShardRequest::BatchChangeWorkChar {
                uid,
                now,
                room_slot_id,
                char_inst_ids,
                reply,
            } => {
                let out = worker.batch_change_work_char(
                    &uid,
                    now,
                    room_slot_id.as_deref(),
                    char_inst_ids.as_deref(),
                );
                let _ = reply.send(out);
            }
            ShardRequest::BatchRestChar {
                uid,
                now,
                char_inst_ids,
                reply,
            } => {
                let out = worker.batch_rest_char(&uid, now, char_inst_ids.as_deref());
                let _ = reply.send(out);
            }
            ShardRequest::UseOnePresetQueue {
                uid,
                now,
                room_slot_id,
                index,
                reply,
            } => {
                let out = worker.use_one_preset_queue(&uid, now, &room_slot_id, index);
                let _ = reply.send(out);
            }
            ShardRequest::AddPresetQueue {
                uid,
                now,
                room_slot_id,
                char_inst_ids,
                reply,
            } => {
                let out =
                    worker.add_preset_queue(&uid, now, &room_slot_id, char_inst_ids.as_deref());
                let _ = reply.send(out);
            }
            ShardRequest::DeletePresetQueue {
                uid,
                now,
                room_slot_id,
                index,
                reply,
            } => {
                let out = worker.delete_preset_queue(&uid, now, &room_slot_id, index);
                let _ = reply.send(out);
            }
            ShardRequest::EditPresetQueue {
                uid,
                now,
                room_slot_id,
                index,
                queue,
                reply,
            } => {
                let out =
                    worker.edit_preset_queue(&uid, now, &room_slot_id, index, queue.as_deref());
                let _ = reply.send(out);
            }
            ShardRequest::ChangeManufactureSolution {
                uid,
                now,
                room_slot_id,
                target_formula_id,
                solution_count,
                reply,
            } => {
                let out = worker.change_manufacture_solution(
                    &uid,
                    now,
                    &room_slot_id,
                    &target_formula_id,
                    solution_count,
                );
                let _ = reply.send(out);
            }
            ShardRequest::BuildRoom {
                uid,
                now,
                room_slot_id,
                room_id,
                reply,
            } => {
                let out = worker.build_room(&uid, now, &room_slot_id, &room_id);
                let _ = reply.send(out);
            }
            ShardRequest::UpgradeRoom {
                uid,
                now,
                room_slot_id,
                target_level,
                reply,
            } => {
                let out = worker.upgrade_room(&uid, now, &room_slot_id, target_level);
                let _ = reply.send(out);
            }
            ShardRequest::CompleteUpgradeRoom {
                uid,
                now,
                room_slot_id,
                target_level,
                reply,
            } => {
                let out = worker.complete_upgrade_room(&uid, now, &room_slot_id, target_level);
                let _ = reply.send(out);
            }
            ShardRequest::DegradeRoom {
                uid,
                now,
                room_slot_id,
                target_level,
                reply,
            } => {
                let out = worker.degrade_room(&uid, now, &room_slot_id, target_level);
                let _ = reply.send(out);
            }
            ShardRequest::ChangeBgm {
                uid,
                now,
                music_id,
                reply,
            } => {
                let out = worker.change_bgm(&uid, now, &music_id);
                let _ = reply.send(out);
            }
            ShardRequest::SetBuildingAssist {
                uid,
                now,
                slot_type,
                char_inst_id,
                reply,
            } => {
                let out = worker.set_building_assist(&uid, now, slot_type, char_inst_id);
                let _ = reply.send(out);
            }
            ShardRequest::BuyLabor {
                uid,
                now,
                buy_count,
                cost_ap,
                reply,
            } => {
                let out = worker.buy_labor(&uid, now, buy_count, cost_ap);
                let _ = reply.send(out);
            }
            ShardRequest::SetPrivateDormOwner {
                uid,
                now,
                slot_id,
                char_inst_id,
                reply,
            } => {
                let out = worker.set_private_dorm_owner(&uid, now, &slot_id, char_inst_id);
                let _ = reply.send(out);
            }
            ShardRequest::CleanRoomSlot {
                uid,
                now,
                room_slot_id,
                reply,
            } => {
                let out = worker.clean_room_slot(&uid, now, &room_slot_id);
                let _ = reply.send(out);
            }
            ShardRequest::UseItem {
                uid,
                now,
                item_id,
                inst_id,
                count,
                reply,
            } => {
                let out = worker.use_item(&uid, now, &item_id, inst_id.as_deref(), count);
                let _ = reply.send(out);
            }
            ShardRequest::WorkshopSynthesis {
                uid,
                now,
                formula_id,
                times,
                reply,
            } => {
                let out = worker.workshop_synthesis(&uid, now, &formula_id, times);
                let _ = reply.send(out);
            }
            ShardRequest::SettleSale {
                uid,
                now,
                room_slot_ids,
                reply,
            } => {
                let out = worker.settle_sale(&uid, now, &room_slot_ids);
                let _ = reply.send(out);
            }
            ShardRequest::DeliveryOrder {
                uid,
                now,
                slot_id,
                order_id,
                reply,
            } => {
                let out = worker.delivery_order(&uid, now, &slot_id, order_id);
                let _ = reply.send(out);
            }
            ShardRequest::DeliveryBatchOrder {
                uid,
                now,
                slot_list,
                reply,
            } => {
                let out = worker.delivery_batch_order(&uid, now, &slot_list);
                let _ = reply.send(out);
            }
            ShardRequest::AccelerateOrder {
                uid,
                now,
                slot_id,
                order_id,
                cost,
                reply,
            } => {
                let out = worker.accelerate_order(&uid, now, &slot_id, order_id, cost);
                let _ = reply.send(out);
            }
            ShardRequest::Clue {
                uid,
                now,
                op,
                reply,
            } => {
                let out = worker.clue(&uid, now, &op);
                let _ = reply.send(out);
            }
            ShardRequest::GainIntimacy {
                uid,
                now,
                char_inst_id,
                reply,
            } => {
                let out = worker.gain_intimacy(&uid, now, char_inst_id);
                let _ = reply.send(out);
            }
            ShardRequest::GainAllIntimacy { uid, now, reply } => {
                let out = worker.gain_all_intimacy(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::GainAssistIntimacy {
                uid,
                now,
                char_inst_id,
                reply,
            } => {
                let out = worker.gain_assist_intimacy(&uid, now, char_inst_id);
                let _ = reply.send(out);
            }
            ShardRequest::ConfirmPrivateDormIntimacy {
                uid,
                now,
                char_inst_id,
                reply,
            } => {
                let out = worker.confirm_private_dorm_intimacy(&uid, now, char_inst_id);
                let _ = reply.send(out);
            }
            ShardRequest::GetAssistReport { uid, now, reply } => {
                let out = worker.get_assist_report(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::GetThumbnailUrl { uid, solution_ids, reply } => {
                let out = worker.get_thumbnail_url(&uid, &solution_ids);
                let _ = reply.send(out);
            }
            ShardRequest::UpgradeDiyLevel { uid, now, reply } => {
                let out = worker.upgrade_diy_level(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::ChangeStrategy {
                uid,
                now,
                slot_id,
                strategy,
                reply,
            } => {
                let out = worker.change_strategy(&uid, now, &slot_id, &strategy);
                let _ = reply.send(out);
            }
            ShardRequest::ChangeSaleSolution {
                uid,
                now,
                slot_id,
                strategy,
                stock_limit,
                reply,
            } => {
                let out = worker.change_sale_solution(
                    &uid,
                    now,
                    &slot_id,
                    strategy.as_deref(),
                    stock_limit,
                );
                let _ = reply.send(out);
            }
            ShardRequest::DeleteOrder {
                uid,
                now,
                slot_id,
                order_id,
                reply,
            } => {
                let out = worker.delete_order(&uid, now, &slot_id, order_id);
                let _ = reply.send(out);
            }
            ShardRequest::WorkshopDecomposition {
                uid,
                now,
                furni_id,
                times,
                reply,
            } => {
                let out = worker.workshop_decomposition(&uid, now, &furni_id, times);
                let _ = reply.send(out);
            }
            ShardRequest::ChangePresetName {
                uid,
                now,
                slot_id,
                name,
                reply,
            } => {
                let out = worker.change_preset_name(&uid, now, slot_id.as_deref(), name.as_deref());
                let _ = reply.send(out);
            }
            ShardRequest::SaveDiyPresetSolution {
                uid,
                now,
                payload,
                reply,
            } => {
                let out = worker.save_diy_preset_solution(&uid, now, &payload);
                let _ = reply.send(out);
            }
            ShardRequest::ChangeDiySolution {
                uid,
                now,
                room_slot_id,
                solution,
                reply,
            } => {
                let out = worker.change_diy_solution(&uid, now, &room_slot_id, &solution);
                let _ = reply.send(out);
            }
            ShardRequest::EditLockQueue {
                uid,
                now,
                lock_pos,
                slot_id,
                locked,
                reply,
            } => {
                let out = worker.edit_lock_queue(
                    &uid,
                    now,
                    lock_pos.as_ref(),
                    slot_id.as_deref(),
                    locked,
                );
                let _ = reply.send(out);
            }
            ShardRequest::AccelerateSolution {
                uid,
                now,
                slot_id,
                cost,
                reply,
            } => {
                let out = worker.accelerate_solution(&uid, now, &slot_id, cost);
                let _ = reply.send(out);
            }
            ShardRequest::UpgradeSpecialization {
                uid,
                now,
                char_inst_id,
                skill_index,
                target_level,
                reply,
            } => {
                let out = worker.upgrade_specialization(&uid, now, char_inst_id, skill_index, target_level);
                let _ = reply.send(out);
            }
            ShardRequest::CompleteUpgradeSpecialization {
                uid,
                now,
                char_inst_id,
                target_skill,
                reply,
            } => {
                let out =
                    worker.complete_upgrade_specialization(&uid, now, char_inst_id, target_skill);
                let _ = reply.send(out);
            }
            ShardRequest::SocialPlayerIds { reply } => {
                let out = worker.social_player_ids();
                let _ = reply.send(out);
            }
            ShardRequest::BuildingVisitSnapshot { uid, reply } => {
                let out = (|| -> crate::ShardResult {
                    if !worker.players.contains_key(&uid) {
                        let known = worker.store.as_ref().map(|s| s.has_player(&uid))
                            .transpose().map_err(crate::anyhow_to_shard)?.unwrap_or(false);
                        if !known {
                            return Err(dtnext_rules::RuleError::bad_request("玩家不存在").into());
                        }
                    }
                    let player = worker.player_mut(&uid).map_err(crate::anyhow_to_shard)?;
                    let snapshot = dtnext_rules::social_profile::building_visit_snapshot(&mut player.player, &uid);
                    let bytes = serde_json::to_vec(&snapshot).map_err(|e| crate::ShardError::internal(e.to_string()))?;
                    Ok(crate::ShardReply { bytes: bytes::Bytes::from(bytes), gzip: false })
                })();
                let _ = reply.send(out);
            }
            ShardRequest::SocialRead { uid, now, reply } => {
                let out = worker.social_read(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::SocialCommand {
                uid,
                now,
                action,
                args,
                take_delta,
                reply,
            } => {
                let out = worker.social_command(&uid, now, &action, &args, take_delta);
                let _ = reply.send(out);
            }
            ShardRequest::SocialProfile {
                uid,
                require_existing,
                context,
                sort_keys,
                reply,
            } => {
                let out =
                    worker.social_profile(&uid, require_existing, context.as_ref(), &sort_keys);
                let _ = reply.send(out);
            }
            ShardRequest::SocialFriendLimit { uid, reply } => {
                let _ = reply.send(worker.social_friend_limit(&uid));
            }
            ShardRequest::SetPushFlag {
                uid,
                now,
                key,
                value,
                reply,
            } => {
                let out = worker.set_push_flag(&uid, now, &key, value);
                let _ = reply.send(out);
            }
            ShardRequest::MessageBoardSnapshot { uid, now, reply } => {
                let out = worker.message_board_snapshot(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::VisitBuilding {
                uid,
                now,
                friend_id,
                reply,
            } => {
                let out = worker.visit_building(&uid, now, &friend_id);
                let _ = reply.send(out);
            }
            ShardRequest::SetAssistCharList {
                uid,
                now,
                assist_char_list,
                reply,
            } => {
                let out = worker.set_assist_char_list(&uid, now, &assist_char_list);
                let _ = reply.send(out);
            }
            ShardRequest::SetCardShowMedal {
                uid,
                now,
                boards,
                reply,
            } => {
                let out = worker.set_card_show_medal(&uid, now, &boards);
                let _ = reply.send(out);
            }
            ShardRequest::ReceiveSocialPoint { uid, now, reply } => {
                let out = worker.receive_social_point(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::ChangeSecretary {
                uid,
                now,
                char_inst_id,
                skin_id,
                reply,
            } => {
                let out = worker.change_secretary(&uid, now, char_inst_id, skin_id.as_deref());
                let _ = reply.send(out);
            }
            ShardRequest::ChangeAvatar {
                uid,
                now,
                avatar_type,
                avatar_id,
                reply,
            } => {
                let out = worker.change_avatar(&uid, now, &avatar_type, &avatar_id);
                let _ = reply.send(out);
            }
            ShardRequest::ChangeResume {
                uid,
                now,
                resume,
                reply,
            } => {
                let out = worker.change_resume(&uid, now, &resume);
                let _ = reply.send(out);
            }
            ShardRequest::BindNickName {
                uid,
                now,
                nick_name,
                reply,
            } => {
                let out = worker.bind_nick_name(&uid, now, &nick_name);
                let _ = reply.send(out);
            }
            ShardRequest::UseRenameCard {
                uid,
                now,
                item_id,
                inst_id,
                nick_name,
                reply,
            } => {
                let out = worker.use_rename_card(&uid, now, &item_id, inst_id, &nick_name);
                let _ = reply.send(out);
            }
            ShardRequest::BuyAp { uid, now, reply } => {
                let out = worker.buy_ap(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::ExchangeDiamondShard {
                uid,
                now,
                count,
                reply,
            } => {
                let out = worker.exchange_diamond_shard(&uid, now, count);
                let _ = reply.send(out);
            }
            ShardRequest::UseItems {
                uid,
                now,
                items,
                reply,
            } => {
                let out = worker.use_items(&uid, now, &items);
                let _ = reply.send(out);
            }
            ShardRequest::ConfirmActivityMission {
                uid,
                now,
                activity_id,
                claim,
                reply,
            } => {
                let result = worker.confirm_activity_mission(&uid, now, &activity_id, claim);
                let _ = reply.send(result);
            }
            ShardRequest::ClaimCollectionRewards {
                uid,
                now,
                activity_id,
                index,
                reply,
            } => {
                let _ = reply.send(worker.claim_collection_rewards(&uid, now, &activity_id, index));
            }
            ShardRequest::DefaultActivityShopInfo {
                uid,
                now,
                activity_id,
                reply,
            } => {
                let _ = reply.send(worker.default_activity_shop_info(&uid, now, &activity_id));
            }
            ShardRequest::DefaultActivityExchangeShop {
                uid,
                now,
                activity_id,
                good_id,
                count,
                reply,
            } => {
                let _ = reply.send(worker.default_activity_exchange_shop(
                    &uid, now, &activity_id, &good_id, count,
                ));
            }
            ShardRequest::MainlineBp {
                uid,
                now,
                activity_id,
                claim,
                reply,
            } => {
                let _ = reply.send(worker.claim_mainline_bp(&uid, now, &activity_id, claim));
            }
            ShardRequest::FifthAnniv { uid, now, path, body, reply } => {
                let _ = reply.send(worker.fifth_anniv(&uid, now, &path, &body));
            }
            ShardRequest::ConfirmMission {
                uid,
                now,
                mission_id,
                reply,
            } => {
                let out = worker.confirm_mission(&uid, now, &mission_id);
                let _ = reply.send(out);
            }
            ShardRequest::ConfirmMissionList {
                uid,
                now,
                mission_ids,
                reply,
            } => {
                let out = worker.confirm_mission_list(&uid, now, &mission_ids);
                let _ = reply.send(out);
            }
            ShardRequest::AutoConfirmMissions {
                uid,
                now,
                mission_type,
                reply,
            } => {
                let out = worker.auto_confirm_missions(&uid, now, &mission_type);
                let _ = reply.send(out);
            }
            ShardRequest::ConfirmMissionGroup {
                uid,
                now,
                mission_group_id,
                reply,
            } => {
                let out = worker.confirm_mission_group(&uid, now, &mission_group_id);
                let _ = reply.send(out);
            }
            ShardRequest::ConfirmMultiGroupMissionList {
                uid,
                now,
                mission_ids,
                mission_group_ids,
                reply,
            } => {
                let out = worker.confirm_multi_group_mission_list(
                    &uid,
                    now,
                    &mission_ids,
                    &mission_group_ids,
                );
                let _ = reply.send(out);
            }
            ShardRequest::ExchangeMissionRewards {
                uid,
                now,
                target_rewards_id,
                reply,
            } => {
                let out = worker.exchange_mission_rewards(&uid, now, &target_rewards_id);
                let _ = reply.send(out);
            }
            ShardRequest::SetDefaultSkill {
                uid,
                now,
                char_inst_id,
                default_skill_index,
                reply,
            } => {
                let out = worker.set_default_skill(&uid, now, char_inst_id, default_skill_index);
                let _ = reply.send(out);
            }
            ShardRequest::UpgradeSkill {
                uid,
                now,
                char_inst_id,
                target_level,
                reply,
            } => {
                let out = worker.upgrade_skill(&uid, now, char_inst_id, target_level);
                let _ = reply.send(out);
            }
            ShardRequest::ChangeCharSkin {
                uid,
                now,
                char_inst_id,
                skin_id,
                reply,
            } => {
                let out = worker.change_char_skin(&uid, now, char_inst_id, &skin_id);
                let _ = reply.send(out);
            }
            ShardRequest::ChangeCharTemplate {
                uid,
                now,
                char_inst_id,
                template_id,
                reply,
            } => {
                let out = worker.change_char_template(&uid, now, char_inst_id, &template_id);
                let _ = reply.send(out);
            }
            ShardRequest::ChangeSkinSpState {
                uid,
                now,
                skin_id,
                is_special,
                reply,
            } => {
                let out = worker.change_skin_sp_state(&uid, now, &skin_id, is_special);
                let _ = reply.send(out);
            }
            ShardRequest::BoostPotential {
                uid,
                now,
                char_inst_id,
                item_id,
                target_rank,
                reply,
            } => {
                let out = worker.boost_potential(&uid, now, char_inst_id, &item_id, target_rank);
                let _ = reply.send(out);
            }
            ShardRequest::SetCharVoiceLan {
                uid,
                now,
                char_list,
                voice_lan,
                reply,
            } => {
                let out = worker.set_char_voice_lan(&uid, now, &char_list, &voice_lan);
                let _ = reply.send(out);
            }
            ShardRequest::BatchSetCharVoiceLan {
                uid,
                now,
                voice_lan,
                reply,
            } => {
                let out = worker.batch_set_char_voice_lan(&uid, now, &voice_lan);
                let _ = reply.send(out);
            }
            ShardRequest::ChangeMarkStar {
                uid,
                now,
                marks,
                reply,
            } => {
                let out = worker.change_mark_star(&uid, now, &marks);
                let _ = reply.send(out);
            }
            ShardRequest::UpgradeChar {
                uid,
                now,
                char_inst_id,
                exp_mats,
                reply,
            } => {
                let out = worker.upgrade_char(&uid, now, char_inst_id, &exp_mats);
                let _ = reply.send(out);
            }
            ShardRequest::EvolveChar {
                uid,
                now,
                char_inst_id,
                dest_evolve_phase,
                reply,
            } => {
                let out = worker.evolve_char(&uid, now, char_inst_id, dest_evolve_phase);
                let _ = reply.send(out);
            }
            ShardRequest::EvolveCharUseItem {
                uid,
                now,
                char_inst_id,
                item_id,
                inst_id,
                reply,
            } => {
                let out = worker.evolve_char_use_item(&uid, now, char_inst_id, &item_id, &inst_id);
                let _ = reply.send(out);
            }
            ShardRequest::UpgradeCharLevelMaxUseItem {
                uid,
                now,
                char_inst_id,
                item_id,
                inst_id,
                reply,
            } => {
                let out = worker.upgrade_char_level_max_use_item(
                    &uid,
                    now,
                    char_inst_id,
                    &item_id,
                    &inst_id,
                );
                let _ = reply.send(out);
            }
            ShardRequest::UpgradeSpecializedSkillUseItem {
                uid,
                now,
                char_inst_id,
                skill_index,
                item_id,
                inst_id,
                reply,
            } => {
                let out = worker.upgrade_specialized_skill_use_item(
                    &uid,
                    now,
                    char_inst_id,
                    skill_index,
                    &item_id,
                    &inst_id,
                );
                let _ = reply.send(out);
            }
            ShardRequest::SetEquipment {
                uid,
                now,
                char_inst_id,
                template_id,
                equip_id,
                reply,
            } => {
                let out = worker.set_equipment(
                    &uid,
                    now,
                    char_inst_id,
                    template_id.as_deref(),
                    &equip_id,
                );
                let _ = reply.send(out);
            }
            ShardRequest::UnlockEquipment {
                uid,
                now,
                char_inst_id,
                template_id,
                equip_id,
                reply,
            } => {
                let out = worker.unlock_equipment(
                    &uid,
                    now,
                    char_inst_id,
                    template_id.as_deref(),
                    &equip_id,
                );
                let _ = reply.send(out);
            }
            ShardRequest::UpgradeEquipment {
                uid,
                now,
                char_inst_id,
                template_id,
                equip_id,
                target_level,
                reply,
            } => {
                let out = worker.upgrade_equipment(
                    &uid,
                    now,
                    char_inst_id,
                    template_id.as_deref(),
                    &equip_id,
                    target_level,
                );
                let _ = reply.send(out);
            }
            ShardRequest::SetHomeTheme {
                uid,
                now,
                theme_id,
                reply,
            } => {
                let out = worker.set_home_theme(&uid, now, &theme_id);
                let _ = reply.send(out);
            }
            ShardRequest::SetBackground {
                uid,
                now,
                bg_id,
                reply,
            } => {
                let out = worker.set_background(&uid, now, &bg_id);
                let _ = reply.send(out);
            }
            ShardRequest::BindBirthday { uid, now, month, day, reply } => {
                let _ = reply.send(worker.bind_birthday(&uid, now, month, day));
            }
            ShardRequest::ConfirmShareMission { uid, now, share_mission_id, reply } => {
                let _ = reply.send(worker.confirm_share_mission(&uid, now, &share_mission_id));
            }
            ShardRequest::SetFriendPrivate { uid, now, enabled, reply } => {
                let _ = reply.send(worker.set_friend_private(&uid, now, enabled));
            }
            ShardRequest::SetLowPower {
                uid,
                now,
                new_value,
                reply,
            } => {
                let out = worker.set_low_power(&uid, now, new_value);
                let _ = reply.send(out);
            }
            ShardRequest::NpcAudioChangeLan {
                uid,
                now,
                char_id,
                voice_lan,
                reply,
            } => {
                let out = worker.npc_audio_change_lan(&uid, now, &char_id, &voice_lan);
                let _ = reply.send(out);
            }
            ShardRequest::CharRotationSetPresetRandom { uid, now, enabled, preset_id, reply } => {
                let out = worker.char_rotation_set_preset_random(&uid, now, enabled, &preset_id);
                let _ = reply.send(out);
            }
            ShardRequest::CharRotationSetCurrent {
                uid,
                now,
                preset_id,
                reply,
            } => {
                let out = worker.char_rotation_set_current(&uid, now, &preset_id);
                let _ = reply.send(out);
            }
            ShardRequest::CharRotationCreatePreset { uid, now, reply } => {
                let out = worker.char_rotation_create_preset(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::CharRotationDeletePreset {
                uid,
                now,
                preset_id,
                reply,
            } => {
                let out = worker.char_rotation_delete_preset(&uid, now, &preset_id);
                let _ = reply.send(out);
            }
            ShardRequest::CharRotationUpdatePreset {
                uid,
                now,
                preset_id,
                flag,
                data,
                reply,
            } => {
                let out = worker.char_rotation_update_preset(&uid, now, &preset_id, flag, &data);
                let _ = reply.send(out);
            }
            ShardRequest::MailGrantItems {
                uid,
                now,
                items,
                all,
                reply,
            } => {
                let out = worker.mail_grant_items(&uid, now, &items, all);
                let _ = reply.send(out);
            }
            ShardRequest::MailMeta { uid, now, reply } => {
                let out = worker.mail_meta(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::MailList {
                uid,
                now,
                mail_ids,
                sys_mail_ids,
                survey_mail_ids,
                reply,
            } => {
                let out = worker.mail_list(&uid, now, &mail_ids, &sys_mail_ids, &survey_mail_ids);
                let _ = reply.send(out);
            }
            ShardRequest::MailReceive {
                uid,
                now,
                mail_id,
                mail_type,
                reply,
            } => {
                let out = worker.mail_receive(&uid, now, mail_id, mail_type.as_deref());
                let _ = reply.send(out);
            }
            ShardRequest::MailReceiveAll {
                uid,
                now,
                mail_ids,
                sys_mail_ids,
                survey_mail_ids,
                reply,
            } => {
                let out =
                    worker.mail_receive_all(&uid, now, &mail_ids, &sys_mail_ids, &survey_mail_ids);
                let _ = reply.send(out);
            }
            ShardRequest::MailRemoveAll {
                uid,
                now,
                mail_ids,
                sys_mail_ids,
                survey_mail_ids,
                reply,
            } => {
                let out =
                    worker.mail_remove_all(&uid, now, &mail_ids, &sys_mail_ids, &survey_mail_ids);
                let _ = reply.send(out);
            }
            ShardRequest::LockChar {
                uid,
                char_inst_ids,
                reply,
            } => {
                let out = worker.lock_char(&uid, &char_inst_ids);
                let _ = reply.send(out);
            }
            ShardRequest::SellChar {
                uid,
                char_inst_ids,
                reply,
            } => {
                let out = worker.sell_char(&uid, &char_inst_ids);
                let _ = reply.send(out);
            }
            ShardRequest::SquadFormation {
                uid,
                now,
                squad_id,
                slots,
                reply,
            } => {
                let out = worker.squad_formation(&uid, now, squad_id, &slots);
                let _ = reply.send(out);
            }
            ShardRequest::ChangeSquadName {
                uid,
                now,
                squad_id,
                name,
                reply,
            } => {
                let out = worker.change_squad_name(&uid, now, squad_id, &name);
                let _ = reply.send(out);
            }
            ShardRequest::UnlockStageFog {
                uid,
                now,
                stage_id,
                reply,
            } => {
                let out = worker.unlock_stage_fog(&uid, now, &stage_id);
                let _ = reply.send(out);
            }
            ShardRequest::UnlockHideStage {
                uid,
                now,
                stage_id,
                reply,
            } => {
                let out = worker.unlock_hide_stage(&uid, now, &stage_id);
                let _ = reply.send(out);
            }
            ShardRequest::EditStageSixStarTag {
                uid,
                now,
                stage_id,
                selected,
                reply,
            } => {
                let out = worker.edit_stage_six_star_tag(&uid, now, &stage_id, &selected);
                let _ = reply.send(out);
            }
            ShardRequest::ConfirmSixStarReward {
                uid,
                now,
                group_id,
                reward_ids,
                reply,
            } => {
                let out = worker.confirm_six_star_reward(&uid, now, &group_id, &reward_ids);
                let _ = reply.send(out);
            }
            ShardRequest::FinishStoryStage {
                uid,
                now,
                stage_id,
                reply,
            } => {
                let out = worker.finish_story_stage(&uid, now, &stage_id);
                let _ = reply.send(out);
            }
            ShardRequest::GetMainlineCache { uid, now, reply } => {
                let out = worker.get_mainline_cache(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::GetCowLevelReward {
                uid,
                now,
                stage_id,
                reply,
            } => {
                let out = worker.get_cow_level_reward(&uid, now, &stage_id);
                let _ = reply.send(out);
            }
            ShardRequest::GetMainlineRecordRewards {
                uid,
                now,
                stage_ids,
                reply,
            } => {
                let out = worker.get_mainline_record_rewards(&uid, now, &stage_ids);
                let _ = reply.send(out);
            }
            ShardRequest::QuestAssistContext { uid, squad_id, reply } => {
                let out = worker.quest_assist_context(&uid, squad_id.as_deref());
                let _ = reply.send(out);
            }
            ShardRequest::QuestCharProfessions { char_ids, reply } => {
                let out = worker.quest_char_professions(&char_ids);
                let _ = reply.send(out);
            }

            ShardRequest::Reslock {
                uid,
                now,
                kind,
                item_id,
                inst_id,
                count,
                reply,
            } => {
                let out = worker.reslock(&uid, now, kind, &item_id, inst_id.as_deref(), count);
                let _ = reply.send(out);
            }
            ShardRequest::MedalReward {
                uid,
                now,
                medal_id,
                group,
                reply,
            } => {
                let out = worker.medal_reward(&uid, now, &medal_id, &group);
                let _ = reply.send(out);
            }
            ShardRequest::MedalSetCustomData {
                uid,
                index,
                data,
                reply,
            } => {
                let out = worker.medal_set_custom_data(&uid, index.as_deref(), &data);
                let _ = reply.send(out);
            }
            ShardRequest::EditNameCard {
                uid,
                now,
                flag,
                content,
                reply,
            } => {
                let out = worker.edit_name_card(&uid, now, flag, &content);
                let _ = reply.send(out);
            }
            ShardRequest::CheckIn { uid, now, reply } => {
                let out = worker.check_in(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::UserRecvLongTermCheckInReward {
                uid,
                now,
                group_id,
                reply,
            } => {
                let out = worker.long_term_check_in_reward(&uid, now, &group_id);
                let _ = reply.send(out);
            }
            ShardRequest::CgGetCollection { uid, reply } => {
                let out = worker.cg_get_collection(&uid);
                let _ = reply.send(out);
            }
            ShardRequest::CgAddCollection {
                uid,
                now,
                cg_id,
                reply,
            } => {
                let out = worker.cg_add_collection(&uid, now, &cg_id);
                let _ = reply.send(out);
            }
            ShardRequest::CgRemoveCollection {
                uid,
                now,
                cg_id,
                reply,
            } => {
                let out = worker.cg_remove_collection(&uid, now, &cg_id);
                let _ = reply.send(out);
            }
            ShardRequest::MainlineClueUnlock {
                uid,
                now,
                clue_id,
                reply,
            } => {
                let out = worker.mainline_clue_mark(&uid, now, &clue_id, false);
                let _ = reply.send(out);
            }
            ShardRequest::MainlineClueRead {
                uid,
                now,
                clue_id,
                reply,
            } => {
                let out = worker.mainline_clue_mark(&uid, now, &clue_id, true);
                let _ = reply.send(out);
            }
            ShardRequest::MainlineClueRewards {
                uid,
                now,
                ids,
                reply,
            } => {
                let out = worker.mainline_clue_rewards(&uid, now, &ids);
                let _ = reply.send(out);
            }
            ShardRequest::UnlockSpecialOperatorNode { uid, now, inst_id, node_id, reply } => {
                let out = worker.unlock_special_operator_node(&uid, now, &inst_id, &node_id);
                let _ = reply.send(out);
            }
            ShardRequest::PinSpecialOperator {
                uid,
                now,
                inst_id,
                reply,
            } => {
                let out = worker.pin_special_operator(&uid, now, &inst_id);
                let _ = reply.send(out);
            }
            ShardRequest::TeamCollectionReward {
                uid,
                now,
                reward_id,
                reply,
            } => {
                let out = worker.team_collection_reward(&uid, now, &reward_id);
                let _ = reply.send(out);
            }
            ShardRequest::StoryReviewMarkAcceKnown { uid, now, reply } => {
                let out = worker.story_review_mark_acce_known(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::StoryReviewRead {
                uid,
                now,
                story_id,
                reply,
            } => {
                let out = worker.story_review_read(&uid, now, &story_id);
                let _ = reply.send(out);
            }
            ShardRequest::StoryReviewUnlock {
                uid,
                now,
                story_id,
                reply,
            } => {
                let out = worker.story_review_unlock(&uid, now, &story_id);
                let _ = reply.send(out);
            }
            ShardRequest::StoryReviewRewardGroup {
                uid,
                now,
                group_id,
                reply,
            } => {
                let out = worker.story_review_reward_group(&uid, now, &group_id);
                let _ = reply.send(out);
            }
            ShardRequest::StoryReviewTrailReward {
                uid,
                now,
                group_id,
                reward_ids,
                reply,
            } => {
                let out = worker.story_review_trail_reward(&uid, now, &group_id, &reward_ids);
                let _ = reply.send(out);
            }
            ShardRequest::FinishStory {
                uid,
                now,
                story_id,
                reply,
            } => {
                let out = worker.finish_story(&uid, now, &story_id);
                let _ = reply.send(out);
            }
            ShardRequest::SpCharMissionReward {
                uid,
                now,
                char_id,
                mission_id,
                reply,
            } => {
                let out = worker.sp_char_mission_reward(&uid, now, &char_id, &mission_id);
                let _ = reply.send(out);
            }
            ShardRequest::AddonStoryUnlock {
                uid,
                now,
                char_id,
                story_id,
                reply,
            } => {
                let out = worker.addon_story_unlock(&uid, now, &char_id, &story_id);
                let _ = reply.send(out);
            }
            ShardRequest::RecruitSync { uid, now, reply } => {
                let out = worker.recruit_sync(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::RecruitCancel {
                uid,
                now,
                slot_id,
                reply,
            } => {
                let out = worker.recruit_cancel(&uid, now, slot_id);
                let _ = reply.send(out);
            }
            ShardRequest::RecruitBuySlot {
                uid,
                now,
                slot_id,
                reply,
            } => {
                let out = worker.recruit_buy_slot(&uid, now, slot_id);
                let _ = reply.send(out);
            }
            ShardRequest::RecruitNormal {
                uid,
                now,
                slot_id,
                tag_list,
                duration,
                reply,
            } => {
                let out = worker.recruit_normal(&uid, now, slot_id, &tag_list, duration);
                let _ = reply.send(out);
            }
            ShardRequest::RecruitBoost {
                uid,
                now,
                slot_id,
                reply,
            } => {
                let out = worker.recruit_boost(&uid, now, slot_id);
                let _ = reply.send(out);
            }
            ShardRequest::RecruitFinish {
                uid,
                now,
                slot_id,
                reply,
            } => {
                let out = worker.recruit_finish(&uid, now, slot_id);
                let _ = reply.send(out);
            }
            ShardRequest::RecruitRefreshTags {
                uid,
                now,
                slot_id,
                reply,
            } => {
                let out = worker.recruit_refresh_tags(&uid, now, slot_id);
                let _ = reply.send(out);
            }
            ShardRequest::RetroUnlockBlock {
                uid,
                now,
                retro_id,
                reply,
            } => {
                let out = worker.retro_unlock_block(&uid, now, &retro_id);
                let _ = reply.send(out);
            }
            ShardRequest::RetroTrailReward {
                uid,
                now,
                retro_id,
                reward_id,
                reply,
            } => {
                let out = worker.retro_trail_reward(&uid, now, &retro_id, &reward_id);
                let _ = reply.send(out);
            }
            ShardRequest::RetroPassReward {
                uid,
                now,
                retro_id,
                activity_id,
                reply,
            } => {
                let out = worker.retro_pass_reward(&uid, now, &retro_id, &activity_id);
                let _ = reply.send(out);
            }
            ShardRequest::CampaignBreakReward {
                uid,
                now,
                stage_id,
                index_list,
                reply,
            } => {
                let out = worker.campaign_break_reward(&uid, now, &stage_id, &index_list);
                let _ = reply.send(out);
            }
            ShardRequest::CampaignExMissionReward {
                uid,
                now,
                mission_id,
                reply,
            } => {
                let out = worker.campaign_ex_mission_reward(&uid, now, &mission_id);
                let _ = reply.send(out);
            }
            ShardRequest::CampaignBattleSweep {
                uid,
                now,
                stage_id,
                item_id,
                inst_id,
                reply,
            } => {
                let out = worker.campaign_battle_sweep(&uid, now, &stage_id, &item_id, inst_id);
                let _ = reply.send(out);
            }
            ShardRequest::CampaignV2BattleStart {
                uid,
                now,
                stage_id,
                use_practice_ticket,
                squad,
                assist_friend,
                provider_uid,
                provider_is_friend,
                is_replay,
                reply,
            } => {
                let out = worker.campaign_v2_battle_start(
                    &uid,
                    now,
                    stage_id.as_deref(),
                    use_practice_ticket,
                    &squad,
                    assist_friend.as_deref(),
                    provider_uid.as_deref(),
                    provider_is_friend,
                    is_replay,
                );
                let _ = reply.send(out);
            }
            ShardRequest::CampaignV2BattleFinish {
                uid,
                now,
                data,
                reply,
            } => {
                let out = worker.campaign_v2_battle_finish(&uid, now, data.as_deref());
                let _ = reply.send(out);
            }
            ShardRequest::QuestBattleStart {
                uid,
                now,
                stage_id,
                start_ts,
                use_practice_ticket,
                squad,
                assist_friend,
                provider_uid,
                provider_is_friend,
                native_assist,
                is_replay,
                is_retro,
                six_star_tags,
                auto_deploy,
                reply,
            } => {
                let out = worker.quest_battle_start(
                    &uid,
                    now,
                    stage_id.as_deref(),
                    start_ts,
                    use_practice_ticket,
                    &squad,
                    assist_friend.as_deref(),
                    provider_uid.as_deref(),
                    provider_is_friend,
                    native_assist.as_ref(),
                    is_replay,
                    is_retro,
                    six_star_tags.as_deref(),
                    None,
                    auto_deploy,
                );
                let _ = reply.send(out);
            }
            ShardRequest::QuestBattleContinue {
                uid,
                now,
                data,
                battle_data,
                reply,
            } => {
                let out = worker.quest_battle_finish(
                    &uid,
                    now,
                    Some(&data),
                    None,
                    battle_data.as_ref(),
                    false,
                    true,
                );
                let _ = reply.send(out);
            }
            ShardRequest::QuestBattleFinish {
                uid,
                now,
                data,
                battle_data,
                lone_trail_entry,
                reply,
            } => {
                let out = worker.quest_battle_finish(
                    &uid,
                    now,
                    data.as_deref(),
                    None,
                    battle_data.as_ref(),
                    lone_trail_entry,
                    false,
                );
                let _ = reply.send(out);
            }
            ShardRequest::Act25Side { uid, now, edition, command, reply } => {
                let out = worker.act25side_command(&uid, now, &edition, command);
                let _ = reply.send(out);
            }
            ShardRequest::Act45Side { uid, now, activity_id, action, reply } => {
                let out = worker.act45side_command(&uid, now, &activity_id, action);
                let _ = reply.send(out);
            }
            ShardRequest::Act24Side {
                uid,
                now,
                activity_id,
                command,
                reply,
            } => {
                let out = worker.act24side_command(&uid, now, &activity_id, command);
                let _ = reply.send(out);
            }
            ShardRequest::CharBuildAddonBattleStart {
                uid,
                now,
                char_id,
                stage_id,
                squad,
                reply,
            } => {
                let out = worker.char_build_addon_battle_start(
                    &uid,
                    now,
                    &char_id,
                    stage_id.as_deref(),
                    &squad,
                );
                let _ = reply.send(out);
            }
            ShardRequest::CharBuildAddonBattleFinish {
                uid,
                now,
                data,
                reply,
            } => {
                let out = worker.char_build_addon_battle_finish(&uid, now, data.as_deref());
                let _ = reply.send(out);
            }
            ShardRequest::QuestGetBattleReplay {
                uid,
                stage_id,
                reply,
            } => {
                let out = worker.quest_get_battle_replay(&uid, &stage_id);
                let _ = reply.send(out);
            }
            ShardRequest::QuestSaveBattleReplay {
                uid,
                now,
                battle_id,
                battle_replay,
                reply,
            } => {
                let out = worker.quest_save_battle_replay(&uid, now, &battle_id, &battle_replay);
                let _ = reply.send(out);
            }
            ShardRequest::Act12Side {
                uid,
                now,
                command,
                reply,
            } => {
                let _ = reply.send(worker.act12side_command(&uid, now, command));
            }
            ShardRequest::Arcade {
                uid,
                now,
                command,
                reply,
            } => {
                let _ = reply.send(worker.arcade_command(&uid, now, command));
            }
            ShardRequest::TeamQuest {
                uid,
                now,
                activity_id,
                command,
                reply,
            } => {
                let _ = reply.send(worker.team_quest_command(&uid, now, &activity_id, command));
            }
            ShardRequest::BossRush { uid, now, activity_id, command, reply } => {
                let _ = reply.send(worker.boss_rush_command(&uid, now, &activity_id, command));
            }
            ShardRequest::Act42D0 { uid, now, activity_id, command, reply } => {
                let _ = reply.send(worker.act42d0_command(&uid, now, &activity_id, command));
            }
            ShardRequest::Act12D6 { uid, now, activity_id, command, reply } => {
                let _ = reply.send(worker.act12d6_command(&uid, now, &activity_id, command));
            }
            ShardRequest::ActDp {
                uid,
                now,
                command,
                reply,
            } => {
                let _ = reply.send(worker.act_dp_command(&uid, now, command));
            }
            ShardRequest::Halfidle {
                uid,
                now,
                activity_id,
                command,
                reply,
            } => {
                let _ = reply.send(worker.halfidle_command(&uid, now, &activity_id, command));
            }
            ShardRequest::Football {
                uid,
                now,
                activity_id,
                command,
                reply,
            } => {
                let _ = reply.send(worker.football_command(&uid, now, &activity_id, command));
            }
            ShardRequest::Act5D1 {
                uid,
                now,
                action,
                reply,
            } => {
                let _ = reply.send(worker.act5d1(&uid, now, action));
            }
            ShardRequest::Interlock { uid, now, activity_id, command, reply } => {
                let _ = reply.send(worker.interlock_command(&uid, now, &activity_id, command));
            }
            ShardRequest::RuneArchiveBattleStart {
                uid,
                now,
                request,
                reply,
            } => {
                let _ = reply.send(worker.rune_archive_start(&uid, now, &request));
            }
            ShardRequest::RuneArchiveBattleFinish {
                uid,
                now,
                data,
                reply,
            } => {
                let _ = reply.send(worker.rune_archive_finish(&uid, now, data.as_deref()));
            }
            ShardRequest::VecBreakChangeBuff {
                uid,
                now,
                activity_id,
                buff_list,
                reply,
            } => {
                let out = worker.vec_break_change_buff(&uid, now, &activity_id, &buff_list);
                let _ = reply.send(out);
            }
            ShardRequest::VecBreakSetDefend {
                uid,
                now,
                version,
                activity_id,
                stage_id,
                squad_slots,
                reply,
            } => {
                let out = worker.vec_break_set_defend(
                    &uid, now, version, &activity_id, &stage_id, &squad_slots,
                );
                let _ = reply.send(out);
            }
            ShardRequest::VecBreakDefendStart {
                uid, now, activity_id, stage_id, squad, reply,
            } => {
                let out = worker.vec_break_start(&uid, now, &activity_id, &stage_id, &squad, None);
                let _ = reply.send(out);
            }
            ShardRequest::VecBreakOffenseStart {
                uid, now, activity_id, stage_id, squad, assist_char, reply,
            } => {
                let out = worker.vec_break_start(
                    &uid, now, &activity_id, &stage_id, &squad, Some(&assist_char),
                );
                let _ = reply.send(out);
            }
            ShardRequest::VecBreakDefendFinish {
                uid, now, data, battle_data, reply,
            } => {
                let out = worker.vec_break_finish(
                    &uid, now, Some(BattleMode::Defense), &data, &battle_data,
                );
                let _ = reply.send(out);
            }
            ShardRequest::VecBreakOffenseFinish {
                uid, now, data, battle_data, reply,
            } => {
                let out = worker.vec_break_finish(
                    &uid, now, Some(BattleMode::Offense), &data, &battle_data,
                );
                let _ = reply.send(out);
            }
            ShardRequest::VecBreakOriginalStart {
                uid, now, stage_id, squad, assist_char, reply,
            } => {
                let out = worker.vec_break_original_start(&uid, now, &stage_id, &squad, &assist_char);
                let _ = reply.send(out);
            }
            ShardRequest::VecBreakOriginalFinish {
                uid, now, data, battle_data, reply,
            } => {
                let out = worker.vec_break_finish(&uid, now, None, &data, &battle_data);
                let _ = reply.send(out);
            }
            ShardRequest::ArkOdc {
                uid,
                now,
                command,
                reply,
            } => {
                let out = worker.arkodc_command(&uid, now, command);
                let _ = reply.send(out);
            }
            ShardRequest::Act9D0ReadNews {
                uid,
                now,
                activity_id,
                news_ids,
                reply,
            } => {
                let out = worker.act9d0_read_news(&uid, now, &activity_id, &news_ids);
                let _ = reply.send(out);
            }
            ShardRequest::Act13Side {
                uid,
                now,
                activity_id,
                action,
                reply,
            } => {
                let out = worker.act13side_command(&uid, now, &activity_id, action);
                let _ = reply.send(out);
            }
            ShardRequest::Act17Side {
                uid,
                now,
                group_id,
                command,
                reply,
            } => {
                let out = worker.act17side_command(&uid, now, &group_id, command);
                let _ = reply.send(out);
            }
            ShardRequest::Act21Side {
                uid,
                now,
                group_id,
                command,
                reply,
            } => {
                let out = worker.act21side_command(&uid, now, &group_id, command);
                let _ = reply.send(out);
            }
            ShardRequest::Act29Side {
                uid,
                now,
                act_id,
                command,
                reply,
            } => {
                let out = worker.act29side_command(&uid, now, &act_id, command);
                let _ = reply.send(out);
            }
            ShardRequest::Act20SideExhibitionProfile { uid, activity_id, now, reply } => {
                let _ = reply.send(worker.act20side_exhibition_profile(&uid, &activity_id, now));
            }
            ShardRequest::Act20Side { uid, now, command, reply } => {
                let _ = reply.send(worker.act20side_command(&uid, now, command));
            }
            ShardRequest::Act3D0 {
                uid,
                now,
                activity_id,
                command,
                reply,
            } => {
                let out = worker.act3d0_command(&uid, now, &activity_id, command);
                let _ = reply.send(out);
            }
            ShardRequest::Act5D0ClaimReward {
                uid,
                now,
                activity_id,
                reward_id,
                reply,
            } => {
                let _ = reply.send(worker.act5d0_claim_reward(&uid, now, &activity_id, &reward_id));
            }
            ShardRequest::StoryCollectionLegacy {
                uid,
                now,
                activity_id,
                command,
                reply,
            } => {
                let _ = reply.send(worker.story_collection_legacy(&uid, now, &activity_id, command));
            }
            ShardRequest::Act3D0GachaInfo {
                uid,
                now,
                activity_id,
                reply,
            } => {
                let out = worker.act3d0_gacha_info(&uid, now, &activity_id);
                let _ = reply.send(out);
            }
            ShardRequest::Act35Side {
                uid,
                now,
                activity_id,
                command,
                reply,
            } => {
                let out = worker.act35side_command(&uid, now, &activity_id, command);
                let _ = reply.send(out);
            }
            ShardRequest::Act36SideClaim {
                uid,
                now,
                activity_id,
                reply,
            } => {
                let out = worker.act36side_claim(&uid, now, &activity_id);
                let _ = reply.send(out);
            }
            ShardRequest::Act38Side {
                uid,
                now,
                activity_id,
                command,
                reply,
            } => {
                let out = worker.act38side_command(&uid, now, &activity_id, command);
                let _ = reply.send(out);
            }
            ShardRequest::FireworkWorkshop {
                uid,
                now,
                command,
                reply,
            } => {
                let out = worker.firework_workshop_command(&uid, now, command);
                let _ = reply.send(out);
            }
            ShardRequest::Act42Side {
                uid,
                now,
                activity_id,
                command,
                reply,
            } => {
                let out = worker.act42side_command(&uid, now, &activity_id, command);
                let _ = reply.send(out);
            }
            ShardRequest::Act44Side {
                uid,
                now,
                activity_id,
                command,
                reply,
            } => {
                let out = worker.act44side_command(&uid, now, &activity_id, command);
                let _ = reply.send(out);
            }
            ShardRequest::Act27Side { uid, now, activity_id, command, reply } => {
                let out = worker.act27side_command(&uid, now, &activity_id, command);
                let _ = reply.send(out);
            }
            ShardRequest::Act54Side {
                uid,
                now,
                activity_id,
                command,
                reply,
            } => {
                let out = worker.act54side_command(&uid, now, &activity_id, command);
                let _ = reply.send(out);
            }
            ShardRequest::Act46Side {
                uid,
                now,
                command,
                reply,
            } => {
                let out = worker.act46side_command(&uid, now, command);
                let _ = reply.send(out);
            }
            ShardRequest::Act55SideSettleGame {
                uid,
                now,
                activity_id,
                newspaper_id,
                cards,
                reply,
            } => {
                let out = worker.settle_newspaper(&uid, now, &activity_id, &newspaper_id, &cards);
                let _ = reply.send(out);
            }
            ShardRequest::ActivityChainLogInReward {
                uid,
                now,
                index,
                reply,
            } => {
                let out = worker.chain_login_reward(&uid, now, index);
                let _ = reply.send(out);
            }
            ShardRequest::ActivityChainLogInFinalRewards { uid, now, reply } => {
                let out = worker.chain_login_final_rewards(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::BackflowClaim { uid, now, kind, id, index, reply } => {
                let _ = reply.send(worker.backflow_claim(
                    &uid, now,
                    |state, package| dtnext_rules::backflow::claim(state, package, now, &kind, id.as_deref(), index),
                    response::backflow_claim_body,
                ));
            }
            ShardRequest::BackflowNativeReward { uid, now, action, reply } => {
                let _ = reply.send(worker.backflow_claim(
                    &uid, now,
                    |state, package| dtnext_rules::backflow::claim_native(state, package, now, &action),
                    response::backflow_v2_get_disposable_reward_body,
                ));
            }
            ShardRequest::ActivityOpenServerCheckInReward {
                uid,
                now,
                index,
                reply,
            } => {
                let out = worker.open_server_checkin_reward(&uid, now, index);
                let _ = reply.send(out);
            }
            ShardRequest::ActivityCheckin {
                uid,
                now,
                path,
                body,
                reply,
            } => {
                let out = worker.activity_checkin(&uid, now, &path, &body);
                let _ = reply.send(out);
            }
            ShardRequest::InviteSwitchAccept {
                uid,
                now,
                invite_type,
                invite_id,
                operate,
                reply,
            } => {
                let out = worker.invite_switch_accept(&uid, now, &invite_type, &invite_id, operate);
                let _ = reply.send(out);
            }
            ShardRequest::MailCollectionSnapshot { uid, reply } => {
                let out = worker.mail_collection_snapshot(&uid);
                let _ = reply.send(out);
            }
            ShardRequest::TemplateTrapSetSquad {
                uid,
                now,
                trap_domain_id,
                trap_squad,
                reply,
            } => {
                let out = worker.template_trap_set_trap_squad(
                    &uid,
                    now,
                    trap_domain_id.as_deref(),
                    trap_squad.as_deref(),
                );
                let _ = reply.send(out);
            }
            ShardRequest::GalleryCommand {
                uid,
                now,
                action,
                args,
                thumbnail,
                origin,
                reply,
            } => {
                let out = worker.gallery_command(&uid, now, &action, &args, thumbnail, &origin);
                let _ = reply.send(out);
            }
            ShardRequest::GalleryThumbnail {
                uid,
                leaf_id,
                version,
                reply,
            } => {
                let out = worker.gallery_thumbnail(&uid, &leaf_id, version);
                let _ = reply.send(out);
            }
            ShardRequest::AprilFoolCommand {
                uid,
                now,
                family,
                action,
                args,
                reply,
            } => {
                let _ = reply.send(worker.april_fool_command(&uid, now, &family, &action, &args));
            }
            ShardRequest::PerformanceStoryStart {
                uid,
                now,
                story_id,
                reply,
            } => {
                let out = worker.performance_story_start(&uid, now, &story_id);
                let _ = reply.send(out);
            }
            ShardRequest::VecBreakSeasonRecord { uid, now, reply } => {
                let out = worker.vec_break_season_record(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::DepotVoucherDetail {
                uid,
                now,
                item_id,
                reply,
            } => {
                let out = worker.depot_voucher_detail(&uid, now, &item_id);
                let _ = reply.send(out);
            }
            ShardRequest::DepotCharGachaInfo {
                uid,
                item_id,
                reply,
            } => {
                let out = worker.depot_char_gacha_info(&uid, &item_id);
                let _ = reply.send(out);
            }
            ShardRequest::DepotMaterialInfo {
                uid,
                item_id,
                reply,
            } => {
                let out = worker.depot_material_info(&uid, &item_id);
                let _ = reply.send(out);
            }
            ShardRequest::DepotVoucherGacha {
                uid,
                now,
                item_id,
                inst_id,
                char_id,
                reply,
            } => {
                let out =
                    worker.depot_voucher_gacha(&uid, now, &item_id, inst_id.as_deref(), &char_id);
                let _ = reply.send(out);
            }
            ShardRequest::DepotUseCharVoucher {
                uid,
                now,
                item_id,
                inst_id,
                reply,
            } => {
                let out = worker.depot_use_char_voucher(&uid, now, &item_id, inst_id.as_deref());
                let _ = reply.send(out);
            }
            ShardRequest::DepotUseMaterialVoucher {
                uid,
                now,
                item_id,
                inst_id,
                count,
                reply,
            } => {
                let out = worker.depot_use_material_voucher(
                    &uid,
                    now,
                    &item_id,
                    inst_id.as_deref(),
                    count,
                );
                let _ = reply.send(out);
            }
            ShardRequest::DepotUseFullPotential {
                uid,
                now,
                item_id,
                char_inst_id,
                reply,
            } => {
                let out = worker.depot_use_full_potential(&uid, now, &item_id, char_inst_id);
                let _ = reply.send(out);
            }
            ShardRequest::DepotUseOptionVoucher {
                uid,
                now,
                item_id,
                inst_id,
                voucher_count,
                choices,
                reply,
            } => {
                let out = worker.depot_use_option_voucher(
                    &uid,
                    now,
                    &item_id,
                    inst_id.as_deref(),
                    voucher_count,
                    &choices,
                );
                let _ = reply.send(out);
            }
            ShardRequest::TowerCreateGame {
                uid,
                now,
                tower,
                is_hard,
                reply,
            } => {
                let out = worker.tower_create_game(&uid, now, &tower, is_hard);
                let _ = reply.send(out);
            }
            ShardRequest::TowerInitGodCard {
                uid,
                now,
                god_card_id,
                reply,
            } => {
                let out = worker.tower_init_god_card(&uid, now, &god_card_id);
                let _ = reply.send(out);
            }
            ShardRequest::TowerInitGame {
                uid,
                now,
                strategy,
                tactical,
                reply,
            } => {
                let out = worker.tower_init_game(&uid, now, &strategy, &tactical);
                let _ = reply.send(out);
            }
            ShardRequest::TowerInitCard {
                uid,
                now,
                slots,
                assist,
                resolved_assists,
                reply,
            } => {
                let out = worker.tower_init_card(&uid, now, &slots, &assist, &resolved_assists);
                let _ = reply.send(out);
            }
            ShardRequest::TowerBattleStart {
                uid,
                now,
                stage_id,
                reply,
            } => {
                let out = worker.tower_battle_start(&uid, now, &stage_id);
                let _ = reply.send(out);
            }
            ShardRequest::TowerBattleFinish {
                uid,
                now,
                data,
                reply,
            } => {
                let out = worker.tower_battle_finish(&uid, now, &data);
                let _ = reply.send(out);
            }
            ShardRequest::TowerRecruit {
                uid,
                now,
                group_id,
                char_id,
                give_up,
                reply,
            } => {
                let out = worker.tower_recruit(&uid, now, &group_id, &char_id, give_up);
                let _ = reply.send(out);
            }
            ShardRequest::TowerChooseSubGodCard {
                uid,
                now,
                sub_god_card_id,
                reply,
            } => {
                let out = worker.tower_choose_sub_god_card(&uid, now, &sub_god_card_id);
                let _ = reply.send(out);
            }
            ShardRequest::TowerSettleGame { uid, now, reply } => {
                let out = worker.tower_settle_game(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::TowerLayerReward {
                uid,
                now,
                tower,
                layers,
                reply,
            } => {
                let out = worker.tower_layer_reward(&uid, now, tower.as_deref(), &layers);
                let _ = reply.send(out);
            }
            ShardRequest::TowerSeasonMissionAward {
                uid,
                now,
                mission_ids,
                reply,
            } => {
                let out = worker.tower_season_mission_award(&uid, now, &mission_ids);
                let _ = reply.send(out);
            }
            ShardRequest::TowerSweepGame {
                uid,
                now,
                tower,
                is_hard,
                item_id,
                inst_ids,
                reply,
            } => {
                let out = worker.tower_sweep_game(
                    &uid,
                    now,
                    tower.as_deref(),
                    is_hard,
                    item_id.as_deref(),
                    &inst_ids,
                );
                let _ = reply.send(out);
            }
            ShardRequest::ShopList {
                uid,
                now,
                kind,
                char_id_list,
                reply,
            } => {
                let out = worker.shop_list(&uid, now, &kind, char_id_list);
                let _ = reply.send(out);
            }
            ShardRequest::ShopPurchaseState {
                uid,
                good_id_map,
                reply,
            } => {
                let out = worker.shop_purchase_state(&uid, good_id_map);
                let _ = reply.send(out);
            }
            ShardRequest::ShopCashPurchaseResult { uid, reply } => {
                let out = worker.shop_cash_purchase_result(&uid);
                let _ = reply.send(out);
            }
            ShardRequest::ShopCheckForbidden { uid, reply } => {
                let out = worker.shop_check_forbidden(&uid);
                let _ = reply.send(out);
            }
            ShardRequest::ShopBuyGood {
                uid,
                now,
                kind,
                good_id,
                count,
                reply,
            } => {
                let out = worker.shop_buy_good(&uid, now, &kind, &good_id, count);
                let _ = reply.send(out);
            }
            ShardRequest::ShopBuyCashGood {
                uid,
                now,
                good_id,
                reply,
            } => {
                let out = worker.shop_buy_cash_good(&uid, now, &good_id);
                let _ = reply.send(out);
            }
            ShardRequest::ShopBuyFurniGood {
                uid,
                now,
                good_id,
                buy_count,
                cost_type,
                reply,
            } => {
                let out = worker.shop_buy_furni_good(
                    &uid,
                    now,
                    &good_id,
                    buy_count,
                    cost_type.as_deref(),
                );
                let _ = reply.send(out);
            }
            ShardRequest::ShopBuyFurniGroup {
                uid,
                now,
                group_id,
                goods,
                cost_type,
                reply,
            } => {
                let out = worker.shop_buy_furni_group(
                    &uid,
                    now,
                    group_id.as_deref(),
                    &goods,
                    cost_type.as_deref(),
                );
                let _ = reply.send(out);
            }
            ShardRequest::ShopBuySkinGood {
                uid,
                now,
                good_id,
                reply,
            } => {
                let out = worker.shop_buy_skin_good(&uid, now, &good_id);
                let _ = reply.send(out);
            }
            ShardRequest::ShopBuyGachaSkinGood {
                uid,
                now,
                good_id,
                reply,
            } => {
                let out = worker.shop_buy_gacha_skin_good(&uid, now, &good_id);
                let _ = reply.send(out);
            }
            ShardRequest::ShopBuyGpGood {
                uid,
                now,
                good_id,
                reply,
            } => {
                let out = worker.shop_buy_gp_good(&uid, now, &good_id);
                let _ = reply.send(out);
            }
            ShardRequest::ShopBuyGpGoodWithTicket {
                uid,
                now,
                good_id,
                ticket_id,
                reply,
            } => {
                let out = worker.shop_buy_gp_good_with_ticket(&uid, now, &good_id, &ticket_id);
                let _ = reply.send(out);
            }
            ShardRequest::ShopDecomposePotential {
                uid,
                now,
                classic,
                char_inst_ids,
                reply,
            } => {
                let out = worker.shop_decompose_potential(&uid, now, classic, &char_inst_ids);
                let _ = reply.send(out);
            }
            ShardRequest::ShopUseVoucherSkin {
                uid,
                now,
                good_id,
                skin_id,
                item_id,
                inst_id,
                reply,
            } => {
                let out = worker.shop_use_voucher_skin(
                    &uid,
                    now,
                    &good_id,
                    skin_id.as_deref(),
                    item_id.as_deref(),
                    inst_id,
                );
                let _ = reply.send(out);
            }

            ShardRequest::CrisisGetInfo { uid, now, reply } => {
                let out = worker.crisis_get_info(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::CrisisBattleStart {
                uid,
                now,
                stage_id,
                rune,
                used_assist,
                stage_type,
                start_ts,
                reply,
            } => {
                let out = worker.crisis_battle_start(
                    &uid,
                    now,
                    &stage_id,
                    rune,
                    used_assist,
                    stage_type,
                    start_ts,
                );
                let _ = reply.send(out);
            }
            ShardRequest::CrisisBattleFinish {
                uid,
                now,
                data,
                reply,
            } => {
                let out = worker.crisis_battle_finish(&uid, now, &data);
                let _ = reply.send(out);
            }
            ShardRequest::CrisisChallengeReward {
                uid,
                now,
                season_id,
                task_id,
                point_id,
                claim_all,
                stage_type,
                reply,
            } => {
                let out = worker.crisis_challenge_reward(
                    &uid,
                    now,
                    &season_id,
                    task_id.as_deref(),
                    point_id,
                    claim_all,
                    stage_type,
                );
                let _ = reply.send(out);
            }
            ShardRequest::CrisisGetGoodList { uid, now, reply } => {
                let out = worker.crisis_get_good_list(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::CrisisBuyGoods {
                uid,
                now,
                good_id,
                count,
                perm,
                reply,
            } => {
                let out = worker.crisis_buy_goods(&uid, now, &good_id, count, perm);
                let _ = reply.send(out);
            }
            ShardRequest::CrisisGetAllItems { uid, now, reply } => {
                let out = worker.crisis_get_all_items(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::CrisisUnlockMapRank {
                uid,
                now,
                map_id,
                level,
                reply,
            } => {
                let out = worker.crisis_unlock_map_rank(&uid, now, &map_id, level);
                let _ = reply.send(out);
            }
            ShardRequest::CrisisUnlockRune {
                uid,
                now,
                season_id,
                stage_id,
                rune_ids,
                reply,
            } => {
                let out = worker.crisis_unlock_rune(
                    &uid,
                    now,
                    &season_id,
                    stage_id.as_deref(),
                    &rune_ids,
                );
                let _ = reply.send(out);
            }
            ShardRequest::CrisisV2GetInfo { uid, now, reply } => {
                let out = worker.crisis_v2_get_info(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::CrisisV2BattleStart {
                uid, now, map_id, rune_slots, squad, assist, reply,
            } => {
                let out = worker.crisis_v2_battle_start(&uid, now, &map_id, &rune_slots, &squad, &assist);
                let _ = reply.send(out);
            }
            ShardRequest::CrisisV2BattleFinish {
                uid, now, encrypted, battle_data, reply,
            } => {
                let out = worker.crisis_v2_battle_finish(&uid, now, &encrypted, &battle_data);
                let _ = reply.send(out);
            }
            ShardRequest::CrisisV2GetSnapshot { uid, reply } => {
                let out = worker.crisis_v2_get_snapshot(&uid);
                let _ = reply.send(out);
            }
            ShardRequest::CrisisV2GetGoodList { uid, now, reply } => {
                let out = worker.crisis_v2_get_good_list(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::CrisisV2BuyGood {
                uid,
                now,
                good_id,
                count,
                perm,
                reply,
            } => {
                let out = worker.crisis_v2_buy_good(&uid, now, &good_id, count, perm);
                let _ = reply.send(out);
            }
            ShardRequest::CrisisV2ConfirmMissions {
                uid,
                now,
                map_id,
                missions,
                reply,
            } => {
                let out = worker.crisis_v2_confirm_missions(&uid, now, map_id.as_deref(), missions);
                let _ = reply.send(out);
            }
            ShardRequest::GachaAdvanced {
                uid,
                now,
                pool_id,
                use_tkt,
                item_id,
                reply,
            } => {
                let out = worker.gacha_advanced(&uid, now, &pool_id, use_tkt, item_id.as_deref());
                let _ = reply.send(out);
            }
            ShardRequest::GachaTenAdvanced {
                uid,
                now,
                pool_id,
                use_tkt,
                item_list,
                reply,
            } => {
                let out = worker.gacha_ten_advanced(&uid, now, &pool_id, use_tkt, &item_list);
                let _ = reply.send(out);
            }
            ShardRequest::GachaPoolDetail {
                uid,
                pool_id,
                group_type,
                reply,
            } => {
                let out = worker.gacha_pool_detail(&uid, &pool_id, group_type);
                let _ = reply.send(out);
            }
            ShardRequest::GachaChoosePoolUp {
                uid,
                now,
                pool_id,
                choose_char,
                reply,
            } => {
                let out = worker.gacha_choose_pool_up(&uid, now, &pool_id, &choose_char);
                let _ = reply.send(out);
            }
            ShardRequest::GachaFreeChar {
                uid,
                now,
                pool_id,
                reply,
            } => {
                let out = worker.gacha_free_char(&uid, now, &pool_id);
                let _ = reply.send(out);
            }
            ShardRequest::RecalRuneBattleStart {
                uid,
                now,
                season_id,
                stage_id,
                runes,
                reply,
            } => {
                let out = worker.recal_rune_battle_start(&uid, now, &season_id, &stage_id, &runes);
                let _ = reply.send(out);
            }
            ShardRequest::RecalRuneBattleFinish {
                uid,
                now,
                data,
                reply,
            } => {
                let out = worker.recal_rune_battle_finish(&uid, now, data.as_deref());
                let _ = reply.send(out);
            }
            ShardRequest::RecalRuneSeasonReward {
                uid,
                now,
                season_id,
                reward_type,
                reply,
            } => {
                let out = worker.recal_rune_gain_season_reward(&uid, now, &season_id, reward_type);
                let _ = reply.send(out);
            }
            ShardRequest::TemplateShopGetGoodList {
                uid,
                now,
                shop_id,
                reply,
            } => {
                let out = worker.template_shop_get_good_list(&uid, now, &shop_id);
                let _ = reply.send(out);
            }
            ShardRequest::TemplateShopBuyGood {
                uid,
                now,
                shop_id,
                good_id,
                count,
                reply,
            } => {
                let out = worker.template_shop_buy_good(&uid, now, &shop_id, &good_id, count);
                let _ = reply.send(out);
            }
            ShardRequest::ExternalPay { now, command, reply } => {
                let _ = reply.send(worker.external_pay(now, command));
            }
            ShardRequest::PayGetUnconfirmedOrderIdList { uid, now, reply } => {
                let out = worker.pay_get_unconfirmed_order_id_list(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::PayCreateOrder {
                uid,
                now,
                store_id,
                good_id,
                reply,
            } => {
                let out = worker.pay_create_order(&uid, now, store_id, &good_id);
                let _ = reply.send(out);
            }
            ShardRequest::PayConfirmOrder {
                uid,
                now,
                order_id,
                reply,
            } => {
                let out = worker.pay_confirm_order(&uid, now, &order_id);
                let _ = reply.send(out);
            }
            ShardRequest::TrainingGroundBattleStart {
                uid,
                now,
                stage_id,
                reply,
            } => {
                let out = worker.training_ground_battle_start(&uid, now, stage_id.as_deref());
                let _ = reply.send(out);
            }
            ShardRequest::TrainingGroundBattleFinish {
                uid,
                now,
                data,
                is_cheat,
                reply,
            } => {
                let out = worker.training_ground_battle_finish(
                    &uid,
                    now,
                    data.as_deref(),
                    is_cheat.as_deref(),
                );
                let _ = reply.send(out);
            }
            ShardRequest::Shutdown { reply } => {
                worker.shutdown();
                let _ = reply.send(());
                requested_shutdown = true;
            }
        }
        if requested_shutdown {
            break;
        }
        // 玩家请求处理完再顺带处理少量控制命令：管理面有进展，但玩家热路径优先。
        drain_control(&mut worker, &ctx_rx, 2);
        worker.maybe_snapshot();
    }
    if !requested_shutdown {
        worker.close();
    }
    tracing::info!(shard = id, "shard runtime stopped");
}

/// 处理一批管理面控制命令（最多 max 条）。
///
/// 只在玩家请求的间隙/超时空档调用，绝不放在 recv_timeout 之前：
/// 玩家请求永远优先，控制命令不能把热路径挤到队尾。
fn drain_control(worker: &mut ShardWorker, rx: &Receiver<ControlRequest>, max: usize) {
    for _ in 0..max {
        match rx.try_recv() {
            Ok(req) => worker.handle_control(req),
            // 没有命令，或路由器已销毁（关停中）：立即停手。
            Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
        }
    }
}
