use crate::{anyhow_to_shard, business_error, persist, PlayerWorker, ShardReply, ShardResult};
use dtnext_contract::{errors, response};
use dtnext_rules::{self as rules, building_report, grant::RewardBundle, room, ClueConstants};

/// 解码 RECYCLE 加速的 ItemBundle 列表；任一条目畸形时拒绝整批。
pub fn parse_recycle_cost_items(value: &serde_json::Value) -> Option<Vec<RewardBundle>> {
    value
        .as_array()?
        .iter()
        .map(|item| {
            Some(RewardBundle::new(
                item.get("id")?.as_str()?,
                item.get("count")?.as_i64()?,
                item.get("type")?.as_str()?,
            ))
        })
        .collect()
}

macro_rules! clue_operations {
    (|$player:ident, $clue:ident, $package:ident, $now:ident, $outcome:ident| $(
        $(#[$doc:meta])* $variant:ident $( { $($field:ident: $ty:ty),+ } )?
        $(prepare $prepare:block)? => $($rule:ident)::+ ($($arg:expr),*)
        log($($log:tt)+) => $reply:expr;
    )+) => {
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub enum ClueOp {
            $($(#[$doc])* $variant $( { $($field: $ty),+ } )?,)+
        }

        impl ClueOp {
            pub(super) fn apply(&self, $player: &mut PlayerWorker, $clue: &ClueConstants, $now: i64) -> ShardResult {
                $player.accrue_before_building_action($now)?;
                let $now = $now.max(rules::accrue::building_clock(&mut $player.player).unwrap_or($now));
                let $package = $player.package.as_deref();
                match self {
                    $(Self::$variant $( { $($field),+ } )? => {
                        $($prepare;)?
                        let $outcome = $($rule)::+(&mut $player.player $(, $arg)*)?;
                        operation_info!("player::building::social", $($log)+);
                        $reply
                    })+
                }
            }
        }
    };
}

clue_operations! { |player, clue, package, now, outcome|
    Daily => rules::get_daily_clue(clue, now)
        log(granted = outcome.granted, faction = %outcome.faction, clue = %outcome.clue_id,
            social_point = outcome.social_point, "getDailyClue")
        => Ok(player.delta_reply(response::building_get_daily_clue_body));
    Send { clue_id: String, friend_id: String } => rules::send_clue(clue, package, clue_id, friend_id, now)
        log(sent = outcome.sent, clue = %outcome.clue_id, social_point = outcome.social_point, "sendClue")
        => Ok(player.delta_reply(response::social_send_clue_body));
    /// 自动赠送只取库存中的第一张。
    SendAuto => rules::send_clue_auto(clue, now)
        log(sent = outcome.sent, clue = %outcome.clue_id, "sendClueAuto")
        => Ok(player.delta_reply(response::social_send_clue_auto_body));
    Receive { clue_ids: Vec<String> } => rules::clue::receive_clue_to_stock_at(clue, clue_ids, now)
        log(received = outcome.received, social_point = outcome.social_point, "receiveClueToStock")
        => Ok(player.delta_reply(response::building_receive_clue_to_stock_body));
    PutBoard { clue_id: String } => rules::put_clue_to_the_board(clue_id)
        log(placed = outcome.count, "putClueToTheBoard")
        => Ok(player.delta_reply(response::building_put_clue_to_the_board_body));
    PutBoardAuto => rules::put_clue_to_the_board_auto(clue, now)
        log(placed = outcome.count, "putClueToTheBoardAuto")
        => Ok(player.delta_reply(|delta| response::building_put_clue_to_the_board_auto_body(outcome.count as i64, delta)));
    TakeBoard { ty: String } => rules::take_clue_from_board(ty)
        log(changed = outcome.changed, board = %ty, "takeClueFromBoard")
        => Ok(player.delta_reply(response::building_take_clue_from_board_body));
    DeleteOwn { clue_id: String } => rules::delete_own_clue(clue, clue_id)
        log(deleted = outcome.deleted, social_point = outcome.social_point, "deleteOwnClue")
        => Ok(player.delta_reply(response::building_delete_own_clue_body));
    DeleteReceive { clue_id: String } => rules::delete_receive_clue(clue_id)
        log(deleted = outcome.deleted, "deleteReceiveClue")
        => Ok(player.delta_reply(response::building_delete_receive_clue_body));
    Box prepare { rules::clue::refresh_received_clue_day(&mut player.player, now)?; }
        => rules::get_clue_box(clue, now)
        log(clues = outcome.boxed.len(), purged = outcome.purged, "getClueBox")
        => player.json_delta_reply(&outcome.boxed, response::building_get_clue_box_body);
    MeetingReward => rules::get_meetingroom_reward()
        log(granted = outcome.granted, "getMeetingroomReward")
        => player.social_point_reply(outcome.granted, response::building_get_meetingroom_reward_body);
    /// 读取时会推进 lastShowTs。
    BoardContent => rules::get_message_board_content(package, now)
        log(weekly_visit = outcome.weekly_visit, last_week_visit = outcome.last_week_visit,
            last_week_sp_reward = outcome.last_week_sp_reward, "getMessageBoardContent")
        => {
            let part = player.take_delta_part();
            Ok(ShardReply::plain(response::building_get_message_board_content_body(
                &serde_json::to_vec(&outcome.this_week)?, &serde_json::to_vec(&outcome.last_week)?,
                outcome.today_visit, outcome.weekly_visit, outcome.last_week_visit,
                outcome.last_week_sp_reward, outcome.last_show_ts, part.as_bytes(),
            )))
        };
    ConfirmBoardReward => rules::confirm_message_board_reward(package, now)
        log(reward = outcome.reward, "confirmMessageBoardReward")
        => player.social_point_reply(outcome.reward, response::building_confirm_message_board_reward_body);
    StartInfoShare => rules::start_info_share(package, now)
        log("startInfoShare")
        => {
            let _ = outcome;
            Ok(player.delta_reply(response::social_start_info_share_body))
        };
    // 访客列表由 reactor 侧（好友图）拼；这里只回 delta 内层片段。
    InfoShareReward { friend_count: i64 } => rules::get_info_share_reward(package, now, *friend_count)
        log(friend_count = outcome.friend_count, credit_per_visit = outcome.credit_per_visit,
            search_credit = outcome.search_credit, "getInfoShareReward")
        => Ok(ShardReply::plain(player.take_delta_part()));
}

fn log_preset(slot: &str, outcome: room::PresetQueueOutcome, message: &'static str) {
    operation_info!("player::building::staffing",
        slot, applied = outcome.applied, changed = outcome.changed,
        queue_len = outcome.queue_len, "{}", message);
}

player_operation! { |uid, now|
    AssignChar { room_slot_id: String, char_inst_ids: Vec<i64> } [Ordinary] =>
        request(persist::OP_ASSIGN_CHAR).commit_building_scope(None, |player, package| {
            let outcome = dtnext_rules::assign_char(
                &mut player.player, package, now, &room_slot_id, &char_inst_ids,
            )?;
            if let Some(reject) = outcome.reject {
                tracing::warn!(target: "dtnext_shard::player::building::staffing",
                    slot = room_slot_id.as_str(), reject = ?reject, "assignChar rejected; returning empty delta");
            }
            Ok(player.delta_reply(response::building_assign_char_body))
        });
    BatchChangeWorkChar { room_slot_id: Option<String>, char_inst_ids: Option<Vec<i64>> } [Ordinary] =>
        request(persist::OP_BATCH_CHANGE_WORK_CHAR).commit_building_scope(None, |player, package| {
            let outcome = dtnext_rules::batch_change_work_char(
                &mut player.player, package, now, room_slot_id.as_deref(), char_inst_ids.as_deref(),
            )?;
            operation_info!("player::building::staffing", auto = outcome.auto,
                changed = outcome.changed_count, slots = ?outcome.changed_slots, "batchChangeWorkChar applied");
            let push = crate::building::batch_push("buildingBatchChangeWorkChar", outcome.changed_count);
            Ok(player.delta_reply(|delta| response::building_batch_change_work_char_body(delta, push.as_deref())))
        });
    BatchRestChar { char_inst_ids: Option<Vec<i64>> } [Ordinary] =>
        request(persist::OP_BATCH_REST_CHAR).commit_building_scope(None, |player, package| {
            let outcome = dtnext_rules::batch_rest_char(&mut player.player, package, now, char_inst_ids.as_deref())?;
            operation_info!("player::building::staffing", removed = outcome.removed,
                filled = outcome.filled, changed = outcome.changed, "batchRestChar applied");
            let push = crate::building::batch_push("buildingBatchRestChar", outcome.removed + outcome.filled);
            Ok(player.delta_reply(|delta| response::building_batch_rest_char_body(delta, push.as_deref())))
        });
    UseOnePresetQueue { room_slot_id: String, index: Option<i64> } [Ordinary] =>
        request(persist::OP_USE_ONE_PRESET_QUEUE).commit_building_scope(None, |player, package| {
            let outcome = room::use_one_preset_queue_at(&mut player.player, package, now, &room_slot_id, index)?;
            operation_info!("player::building::staffing", slot = room_slot_id.as_str(),
                applied = outcome.applied, chars = ?outcome.char_inst_ids, "useOnePresetQueue applied");
            Ok(player.delta_reply(response::building_use_one_preset_queue_body))
        });
    AddPresetQueue { room_slot_id: String, char_inst_ids: Option<Vec<i64>> } [Ordinary] =>
        request(persist::OP_ADD_PRESET_QUEUE).commit_action(|player, _| {
            let outcome = room::add_preset_queue(
                &mut player.player, player.package.as_deref(), &room_slot_id, char_inst_ids.as_deref(),
            )?;
            log_preset(&room_slot_id, outcome, "addPresetQueue applied");
            Ok(player.delta_reply(response::building_add_preset_queue_body))
        });
    DeletePresetQueue { room_slot_id: String, index: Option<i64> } [Ordinary] =>
        request(persist::OP_DELETE_PRESET_QUEUE).commit_action(|player, _| {
            let outcome = room::delete_preset_queue(&mut player.player, &room_slot_id, index)?;
            log_preset(&room_slot_id, outcome, "deletePresetQueue applied");
            Ok(player.delta_reply(response::building_delete_preset_queue_body))
        });
    EditPresetQueue { room_slot_id: String, index: Option<i64>, queue: Option<Vec<i64>> } [Ordinary] =>
        request(persist::OP_EDIT_PRESET_QUEUE).commit_action(|player, _| {
            let outcome = room::edit_preset_queue(
                &mut player.player, player.package.as_deref(), &room_slot_id, index, queue.as_deref(),
            )?;
            log_preset(&room_slot_id, outcome, "editPresetQueue applied");
            Ok(player.delta_reply(response::building_edit_preset_queue_body))
        });
    ChangePresetName { slot_id: Option<String>, name: Option<String> } [Ordinary] =>
        request(persist::OP_CHANGE_PRESET_NAME).commit_action(|player, _| {
            let outcome = dtnext_rules::change_preset_name(&mut player.player, slot_id.as_deref(), name.as_deref())
                .map_err(anyhow_to_shard)?;
            operation_info!("player::building::staffing", slot = outcome.slot_id, name = outcome.name,
                applied = outcome.applied, "changePresetName");
            Ok(player.delta_reply(response::building_change_preset_name_body))
        });
    EditLockQueue {
        lock_pos: Option<serde_json::Value>,
        slot_id: Option<String>,
        locked: Option<bool>,
    } [Ordinary] =>
        request(persist::OP_EDIT_LOCK_QUEUE).commit_action(|player, _| {
            let outcome = dtnext_rules::edit_lock_queue(
                &mut player.player, lock_pos.as_ref(), slot_id.as_deref(), locked,
            ).map_err(anyhow_to_shard)?;
            operation_info!("player::building::staffing", applied = outcome.applied,
                updated = outcome.updated, "editLockQueue");
            Ok(player.delta_reply(response::building_edit_lock_queue_body))
        });
    SetBuildingAssist { slot_type: i64, char_inst_id: i64 } [Ordinary] =>
        request(persist::OP_SET_BUILDING_ASSIST).commit_building(|player, resources| {
            let before = building_report::assist_report_favor_snapshot(&mut player.player);
            let outcome = dtnext_rules::settings::set_building_assist_at(
                &mut player.player, player.package.as_deref(),
                resources.production.constants.as_ref().ok_or_else(|| crate::ShardError::unavailable("内容包没有提供基建结算参数"))?,
                now, slot_type, char_inst_id,
            )?;
            if let Some(reject) = outcome.reject {
                tracing::warn!(target: "dtnext_shard::player::building::staffing",
                    slot = slot_type, inst = char_inst_id, reject = ?reject, "setBuildingAssist rejected");
                return Err(business_error(errors::CHAR_INST_NOT_FOUND));
            }
            if let Some(at) = outcome.settled_at {
                building_report::assist_report_record_assist_change(&mut player.player, at, &before)?;
            }
            operation_info!("player::building::staffing", slot = slot_type, inst = char_inst_id,
                changed = outcome.changed, "setBuildingAssist applied");
            Ok(player.delta_reply(response::building_set_building_assist_body))
        });
}

player_operation! { |worker, uid, now|
    UpgradeSpecialization {
        char_inst_id: Option<i64>,
        skill_index: Option<i64>,
        target_level: Option<i64>,
    } [Ordinary] => {
        let instant = worker.specialization_time_zero;
        worker.request(uid, now, persist::OP_UPGRADE_SPECIALIZATION).commit_action(|player, package| {
            let outcome = match package {
                Some(package) => {
                    let request = dtnext_rules::UpgradeRequest { char_inst_id, skill_index, target_level };
                    dtnext_rules::upgrade_specialization(&mut player.player, package, now, &request, instant)?
                }
                None => dtnext_rules::SpecUpgradeOutcome {
                    reject: Some(dtnext_rules::SpecReject::NoCondition),
                    ..Default::default()
                },
            };
            operation_info!("player::building::training", applied = outcome.applied, reject = ?outcome.reject,
                char_inst_id = outcome.char_inst_id, target_skill = outcome.target_skill,
                target_level = outcome.target_level, instant = outcome.instant, complete_time = outcome.complete_time,
                "upgradeSpecialization");
            if outcome.reject == Some(dtnext_rules::SpecReject::TargetLevelMismatch) {
                return Err(dtnext_rules::RuleError::bad_request("专精目标已变化，请刷新训练报价").into());
            }
            Ok(player.delta_reply(response::building_upgrade_specialization_body))
        })
    }
    CompleteUpgradeSpecialization { char_inst_id: Option<i64>, target_skill: Option<i64> } [Ordinary] => {
        worker.request(uid, now, persist::OP_COMPLETE_UPGRADE_SPECIALIZATION).commit_action(|player, package| {
            let outcome = match package {
                Some(package) => dtnext_rules::complete_upgrade_specialization(
                    &mut player.player, package, now, char_inst_id, target_skill,
                )?,
                None => dtnext_rules::SpecCompleteOutcome {
                    reject: Some(dtnext_rules::SpecReject::NoCondition),
                    ..Default::default()
                },
            };
            operation_info!("player::building::training", applied = outcome.applied, reject = ?outcome.reject,
                char_inst_id = outcome.char_inst_id, target_skill = outcome.target_skill,
                settled_level = outcome.settled_level, wisdom_points = outcome.wisdom_points,
                "completeUpgradeSpecialization");
            if !outcome.applied {
                return Err(dtnext_rules::RuleError::bad_request("没有可领取的专精训练，请刷新训练室").into());
            }
            Ok(player.delta_reply(response::building_complete_upgrade_specialization_body))
        })
    }
}
