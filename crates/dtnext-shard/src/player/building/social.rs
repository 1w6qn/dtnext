//! 线索、访客、信赖与副手报告。

use crate::player_ops::building::ClueOp;
use super::PlayerWorker;
use dtnext_rules::building_report::assist_report_read;
use crate::{anyhow_to_shard, ShardError, ShardReply, ShardResult};
use bytes::Bytes;
use dtnext_contract::response;
use dtnext_data::Package;
use dtnext_rules::ClueConstants;

impl PlayerWorker {
    /// 模块 #2：/building/visitBuilding 的规则处理（返回完整响应体）。
    pub(crate) fn visit_building_response(
        &mut self,
        now: i64,
        friend_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = dtnext_rules::visit_building(&mut self.player, package, now, friend_id)
            .map_err(ShardError::from)?;
        tracing::info!(
            credited = outcome.credited,
            social_point = outcome.social_point,
            "visitBuilding"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::visit_building_body(b"null", b"[]", b"[]", 0, part.as_bytes())),
            gzip: false,
        })
    }

    pub(crate) fn clue_response(
        &mut self,
        now: i64,
        op: &ClueOp,
        clue: &ClueConstants,
    ) -> ShardResult {
        self.accrue_before_building_action(now)?;
        let now = now.max(dtnext_rules::accrue::building_clock(&mut self.player).unwrap_or(now));
        let package = self.package.clone();
        match op {
            ClueOp::Daily => {
                let outcome = dtnext_rules::get_daily_clue(&mut self.player, clue, now)
                    .map_err(ShardError::from)?;
                tracing::info!(
                    granted = outcome.granted,
                    faction = %outcome.faction,
                    clue = %outcome.clue_id,
                    social_point = outcome.social_point,
                    "getDailyClue"
                );
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::get_daily_clue_body(part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::Send { clue_id, friend_id } => {
                let outcome = dtnext_rules::send_clue(
                    &mut self.player,
                    clue,
                    package.as_deref(),
                    clue_id,
                    friend_id,
                    now,
                )
                .map_err(ShardError::from)?;
                tracing::info!(
                    sent = outcome.sent,
                    clue = %outcome.clue_id,
                    social_point = outcome.social_point,
                    "sendClue"
                );
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::send_clue_body(part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::SendAuto => {
                let outcome = dtnext_rules::send_clue_auto(&mut self.player, clue, now)
                    .map_err(ShardError::from)?;
                tracing::info!(sent = outcome.sent, clue = %outcome.clue_id, "sendClueAuto");
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::send_clue_auto_body(part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::Receive { clue_ids } => {
                let outcome = dtnext_rules::clue::receive_clue_to_stock_at(
                    &mut self.player, clue, clue_ids, now,
                )?;
                tracing::info!(
                    received = outcome.received,
                    social_point = outcome.social_point,
                    "receiveClueToStock"
                );
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::receive_clue_to_stock_body(part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::PutBoard { clue_id } => {
                let outcome = dtnext_rules::put_clue_to_the_board(&mut self.player, clue_id)
                    .map_err(ShardError::from)?;
                tracing::info!(placed = outcome.count, "putClueToTheBoard");
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::put_clue_to_the_board_body(part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::PutBoardAuto => {
                let outcome = dtnext_rules::put_clue_to_the_board_auto(&mut self.player, clue, now)
                    .map_err(ShardError::from)?;
                tracing::info!(placed = outcome.count, "putClueToTheBoardAuto");
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::put_clue_to_the_board_auto_body(outcome.count as i64, part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::TakeBoard { ty } => {
                let outcome = dtnext_rules::take_clue_from_board(&mut self.player, ty)
                    .map_err(ShardError::from)?;
                tracing::info!(changed = outcome.changed, board = %ty, "takeClueFromBoard");
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::take_clue_from_board_body(part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::DeleteOwn { clue_id } => {
                let outcome = dtnext_rules::delete_own_clue(&mut self.player, clue, clue_id)
                    .map_err(ShardError::from)?;
                tracing::info!(
                    deleted = outcome.deleted,
                    social_point = outcome.social_point,
                    "deleteOwnClue"
                );
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::delete_own_clue_body(part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::DeleteReceive { clue_id } => {
                let outcome = dtnext_rules::delete_receive_clue(&mut self.player, clue_id)
                    .map_err(ShardError::from)?;
                tracing::info!(deleted = outcome.deleted, "deleteReceiveClue");
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::delete_receive_clue_body(part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::Box => {
                dtnext_rules::clue::refresh_received_clue_day(&mut self.player, now)?;
                let outcome = dtnext_rules::get_clue_box(&mut self.player, clue, now)
                    .map_err(ShardError::from)?;
                let boxed = serde_json::to_vec(&outcome.boxed).unwrap_or_else(|_| b"[]".to_vec());
                tracing::info!(
                    clues = outcome.boxed.len(),
                    purged = outcome.purged,
                    "getClueBox"
                );
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::get_clue_box_body(&boxed, part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::MeetingReward => {
                let outcome = dtnext_rules::get_meetingroom_reward(&mut self.player)
                    .map_err(ShardError::from)?;
                let rewards = if outcome.granted > 0 {
                    serde_json::to_vec(&serde_json::json!([{
                        "id": "SOCIAL_PT",
                        "type": "SOCIAL_PT",
                        "count": outcome.granted,
                    }]))
                    .unwrap_or_else(|_| b"[]".to_vec())
                } else {
                    b"[]".to_vec()
                };
                tracing::info!(granted = outcome.granted, "getMeetingroomReward");
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::get_meetingroom_reward_body(
                        &rewards,
                        part.as_bytes(),
                    )),
                    gzip: false,
                })
            }
            ClueOp::BoardContent => {
                let board = dtnext_rules::get_message_board_content(&mut self.player, package.as_deref(), now)
                    .map_err(ShardError::from)?;
                tracing::info!(
                    weekly_visit = board.weekly_visit,
                    last_week_visit = board.last_week_visit,
                    last_week_sp_reward = board.last_week_sp_reward,
                    "getMessageBoardContent"
                );
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::get_message_board_content_body(
                        &serde_json::to_vec(&board.this_week).expect("JSON visitors"),
                        &serde_json::to_vec(&board.last_week).expect("JSON visitors"),
                        board.today_visit,
                        board.weekly_visit,
                        board.last_week_visit,
                        board.last_week_sp_reward,
                        board.last_show_ts,
                        part.as_bytes(),
                    )),
                    gzip: false,
                })
            }
            ClueOp::ConfirmBoardReward => {
                let outcome = dtnext_rules::confirm_message_board_reward(&mut self.player, package.as_deref(), now)
                    .map_err(ShardError::from)?;
                let reward = if outcome.reward > 0 {
                    serde_json::to_vec(&serde_json::json!([{
                        "id": "SOCIAL_PT",
                        "type": "SOCIAL_PT",
                        "count": outcome.reward,
                    }]))
                    .unwrap_or_else(|_| b"[]".to_vec())
                } else {
                    b"[]".to_vec()
                };
                tracing::info!(reward = outcome.reward, "confirmMessageBoardReward");
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::confirm_message_board_reward_body(
                        &reward,
                        part.as_bytes(),
                    )),
                    gzip: false,
                })
            }
            ClueOp::StartInfoShare => {
                dtnext_rules::start_info_share(&mut self.player, package.as_deref(), now)
                    .map_err(ShardError::from)?;
                tracing::info!("startInfoShare");
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::start_info_share_body(part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::InfoShareReward { friend_count } => {
                // 访客列表由 reactor 侧（好友图）拼；这里只回 delta 内层片段。
                let outcome = dtnext_rules::get_info_share_reward(
                    &mut self.player,
                    package.as_deref(),
                    now,
                    *friend_count,
                )
                .map_err(ShardError::from)?;
                tracing::info!(
                    friend_count = outcome.friend_count,
                    credit_per_visit = outcome.credit_per_visit,
                    search_credit = outcome.search_credit,
                    "getInfoShareReward"
                );
                Ok(ShardReply {
                    bytes: Bytes::from(self.take_delta_part()),
                    gzip: false,
                })
            }
        }
    }

    /// 模块 #2：/building/gainIntimacy。
    pub(crate) fn gain_intimacy_response(
        &mut self,
        now: i64,
        basic_favor_per_day: i64,
        char_inst_id: i64,
    ) -> ShardResult {
        let package = self.package.as_deref();
        let outcome = dtnext_rules::intimacy::with_favor_claim_window(
            &mut self.player,
            package,
            now,
            |player| dtnext_rules::intimacy::consume_intimacy(player, package, char_inst_id, basic_favor_per_day),
            |outcome| outcome.applied,
        )
        .map_err(anyhow_to_shard)?;
        if outcome.applied {
            if let Some(package) = self.package.clone() {
                dtnext_rules::mission_on_gain_intimacy(&mut self.player, &package, now, 1)
                    .map_err(ShardError::from)?;
            }
        }
        tracing::info!(
            applied = outcome.applied,
            char = char_inst_id,
            favor = outcome.favor,
            gain = outcome.gain,
            "gainIntimacy"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::gain_intimacy_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/gainAllIntimacy。
    pub(crate) fn gain_all_intimacy_response(&mut self, now: i64, basic_favor_per_day: i64) -> ShardResult {
        let package = self.package.as_deref();
        let outcome = dtnext_rules::intimacy::with_favor_claim_window(
            &mut self.player,
            package,
            now,
            |player| dtnext_rules::intimacy::consume_all_intimacy(player, package, basic_favor_per_day),
            |outcome| outcome.normal > 0 || outcome.assist > 0 || outcome.private_related > 0,
        )
        .map_err(anyhow_to_shard)?;
        if let Some(package) = self.package.clone() {
            dtnext_rules::mission_on_gain_intimacy(
                &mut self.player,
                &package,
                now,
                outcome
                    .normal
                    .saturating_add(outcome.assist)
                    .saturating_add(outcome.private_related),
            )
            .map_err(ShardError::from)?;
        }
        tracing::info!(
            normal = outcome.normal,
            assist = outcome.assist,
            "gainAllIntimacy"
        );
        let push = crate::building::assist_favor_push(outcome.full_favor_assists);
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::gain_all_intimacy_body(
                outcome.normal,
                outcome.assist,
                outcome.private_related,
                part.as_bytes(),
                push.as_deref(),
            )),
            gzip: false,
        })
    }

    /// 模块 #2：/building/gainAssistIntimacy。
    pub(crate) fn gain_assist_intimacy_response(
        &mut self,
        now: i64,
        max_favor: i64,
        char_inst_id: i64,
    ) -> ShardResult {
        let package = self.package.as_deref();
        let outcome = dtnext_rules::intimacy::with_favor_claim_window(
            &mut self.player,
            package,
            now,
            |player| dtnext_rules::intimacy::consume_assist_intimacy_for(player, package, char_inst_id, max_favor),
            |outcome| outcome.assist > 0,
        )
        .map_err(anyhow_to_shard)?;
        if let Some(package) = self.package.clone() {
            dtnext_rules::mission_on_gain_intimacy(&mut self.player, &package, now, outcome.assist)
                .map_err(ShardError::from)?;
        }
        tracing::info!(
            char = char_inst_id,
            assist = outcome.assist,
            "gainAssistIntimacy"
        );
        let push = crate::building::assist_favor_push(outcome.reached_cap.then_some(char_inst_id));
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::gain_assist_intimacy_body(part.as_bytes(), push.as_deref())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/confirmPrivateDormIntimacy（抬到上限）。
    pub(crate) fn confirm_private_dorm_intimacy_response(
        &mut self,
        char_inst_id: i64,
        max_favor: i64,
    ) -> ShardResult {
        let outcome = dtnext_rules::intimacy::consume_private_dorm_intimacy(
            &mut self.player,
            self.package.as_deref(),
            char_inst_id,
            max_favor,
        )
        .map_err(anyhow_to_shard)?;
        tracing::info!(
            applied = outcome.applied,
            char = char_inst_id,
            favor = outcome.favor,
            "confirmPrivateDormIntimacy"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::confirm_private_dorm_intimacy_body(
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #2：/building/getAssistReport（自身基建最近 4 个游戏日的副手报告）。
    ///
    /// 时间桶对齐官服抓包（tmp/off2/…/assistReport.json）：当天 04:00 日界起，连续 -1/-2/-3 天。
    /// 官服实测报告日内冻结：日内结算只累计进 `cur`，读端返回的都是**已结束**游戏日的桶
    /// （`boundary(now)` = 刚结束那一天的桶）。制造 `itemId→{count,time}`（time 为累计生产秒）、
    /// 贸易 `4001→{count,order}`、副手 `favorChange:[before,after]`；缺桶返回空对象/空数组（不伪造历史）。
    pub(crate) fn get_assist_report_response(&mut self, now: i64) -> ShardResult {
        // 官服 assistReport 的 favorChange 上限即 FavorTable.maxFavor（25570）。
        let reports = assist_report_read(&mut self.player, now, dtnext_rules::DEFAULT_MAX_FAVOR);
        let reports = serde_json::to_vec(&reports).unwrap_or_else(|_| b"[]".to_vec());
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::get_assist_report_body(&reports, part.as_bytes())),
            gzip: false,
        })
    }
}
