//! RLV2 分片处理器：把协议请求适配到规则、WAL 与响应编码。

use crate::player_ops::rlv2::Rlv2SarkazCommand;
use dtnext_rules::rlv2::context as rogue_context;
use dtnext_rules::rlv2::inspection::{Action, Observation};
use super::*;
use crate::persist::{
    OP_RLV2_SARKAZ,
    OP_RLV2_USE_TOTEM,
    OP_RLV2_SCRAP_CHANGE_VEHICLE, OP_RLV2_SCRAP_DISCARD, OP_RLV2_SCRAP_IDENTIFY,
    OP_RLV2_SCRAP_SACRIFICE_CHOICE,
    OP_RLV2_CLAIM_SAMPLES, OP_RLV2_PURCHASE_LEVELS, OP_RLV2_REFRESH_MONTH_MISSION, OP_RLV2_UNLOCK_BUFF,
};

impl ShardWorker {
    fn commit_observed_exploration(
        &mut self, uid: &str, now: i64, op: u16, kind: Action, selected: Option<&str>,
        action: impl FnOnce(&mut PlayerWorker, &Package) -> Result<(bool, ShardReply), ShardError>,
    ) -> ShardResult {
        self.commit_rlv2_progression_request(uid, now, op, |staged, package| {
            let before = Observation::capture(&mut staged.player);
            let version = staged.player.version();
            let result = action(staged, package)?;
            if staged.player.version() != version {
                before.record(&mut staged.player, &package.content_hash, now, kind, selected)?;
            }
            Ok(result)
        })
    }

    pub(super) fn enable_rlv2_hope_pricing(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        let state = &mut self.player_mut(uid).map_err(anyhow_to_shard)?.player;
        if dtnext_rules::ext::ext_get_i64(state, &["rlv2", "hopePricingRevision"]).unwrap_or(0) >= 3 {
            return Ok(());
        }
        self.commit_user_request_checked(uid, now, OP_RLV2_ACTIVE_RECRUIT_TICKET, |player, _| {
            dtnext_rules::rlv2::enable_hope_pricing(&mut player.player)?;
            Ok(())
        })
    }

    pub(super) fn rlv2_copper(
        &mut self,
        uid: &str,
        now: i64,
        command: dtnext_rules::rlv2::CopperCommand,
    ) -> ShardResult {
        use dtnext_rules::rlv2::CopperCommand;

        self.commit_user_request_checked(
            uid,
            now,
            crate::persist::OP_RLV2_COPPER,
            |player, package| {
                let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法处理通宝"))?;
                let snapshot = dtnext_rules::rlv2::PushSnapshot::capture(&mut player.player);
                let draw = dtnext_rules::rlv2::copper_command(&mut player.player, &rogue_context(package), now, &command)?;
                let part = player.take_delta_part();
                let delta = part.as_bytes();
                let bytes = match command {
                    CopperCommand::Redraw { .. } => {
                        let copper = serde_json::to_vec(&draw.copper)?;
                        let divine = serde_json::to_vec(&draw.divine_event_id)?;
                        let reasons = serde_json::to_vec(&draw.hit_reason)?;
                        let exchange = serde_json::to_vec(&draw.exchange_info)?;
                        response::rlv2_copper_redraw_body(None, &copper, &divine, &reasons, &exchange, delta)
                    }
                    CopperCommand::ConfirmDraw => response::rlv2_copper_confirm_draw_body(None, delta),
                    CopperCommand::Change { .. } => response::rlv2_copper_change_body(None, delta),
                    CopperCommand::Gild { .. } => response::rlv2_copper_gild_body(None, delta),
                };
                attach_transition_pushes(ShardReply::plain(bytes), snapshot, &mut player.player, package)
            },
        )
    }

    /// /rlv2/createGame（建局；current 全量 + 主题 outer 补齐）。
    pub(super) fn rlv2_create_game(
        &mut self,
        uid: &str,
        now: i64,
        theme: &str,
        mode: &str,
        mode_grade: i64,
        predefined_id: Option<&str>,
        activity_id: Option<&str>,
    ) -> ShardResult {
        let resources = self.resources.clone();
        let map_config = resources.rlv2_map.for_theme(theme);
        let pool_config = resources.rlv2_pools.for_theme(theme);
        let args = dtnext_rules::rlv2::CreateGameArgs {
            theme: theme.to_string(),
            mode: mode.to_string(),
            mode_grade,
            predefined_id: predefined_id.map(str::to_string),
            activity_id: activity_id.map(str::to_string),
            blackstream_pool_revision: dtnext_rules::rlv2::BlackstreamPoolRevision::RarityV1,
        };
        let reply = self.commit_observed_exploration(
            uid,
            now,
            OP_RLV2_CREATE_GAME, Action::Start, None,
            |player, package| {
                if theme == "rogue_6" {
                    dtnext_rules::ext::ext_set_i64(&mut player.player, &["rlv2", "failureRecordingRevision"], 1)?;
                }
                let pushes = dtnext_rules::rlv2::create_game(
                    &mut player.player,
                    &rogue_context(package),
                    now,
                    &args,
                    map_config,
                    pool_config,
                )?;
                let push_bytes = serde_json::to_vec(&pushes)?;
                let part = player.take_delta_part();
                Ok((true, ShardReply::plain(response::rlv2_create_game_body(
                    &push_bytes,
                    part.as_bytes(),
                ))))
            },
        )?;
        tracing::info!(theme, mode, mode_grade, "rlv2 createGame");
        Ok(reply)
    }

    /// /rlv2/chooseInitialRelic（选开局分队藏品）。
    pub(super) fn rlv2_choose_initial_relic(
        &mut self,
        uid: &str,
        now: i64,
        select: &str,
    ) -> ShardResult {
        self.commit_observed_exploration(
            uid,
            now,
            OP_RLV2_CHOOSE_INITIAL_RELIC, Action::Band, None,
            |player, package| {
                let before = player.player.version();
                let pushes = dtnext_rules::rlv2::choose_initial_relic(
                    &mut player.player, &rogue_context(package), now, select,
                )?;
                let pushes = rlv2_optional_push_bytes(&pushes);
                let changed = player.player.version() != before;
                let part = player.take_delta_part();
                Ok((changed, ShardReply::plain(response::rlv2_choose_initial_relic_body(
                    pushes.as_deref(), part.as_bytes(),
                ))))
            },
        )
    }

    /// /rlv2/chooseInitialRecruitSet（选开局招募组并发券）。
    pub(super) fn rlv2_choose_initial_recruit_set(
        &mut self,
        uid: &str,
        now: i64,
        select: &str,
    ) -> ShardResult {
        self.commit_observed_exploration(
            uid,
            now,
            OP_RLV2_CHOOSE_INITIAL_RECRUIT_SET, Action::RecruitSet, Some(select),
            |player, package| {
                let before = player.player.version();
                dtnext_rules::rlv2::choose_initial_recruit_set(&mut player.player, package, now, select)?;
                let changed = player.player.version() != before;
                let part = player.take_delta_part();
                Ok((changed, ShardReply::plain(response::rlv2_choose_initial_recruit_set_body(part.as_bytes()))))
            },
        )
    }

    /// /rlv2/giveUpGame：取消准备或生成正式探索的待结算事件。
    pub(super) fn rlv2_give_up_game(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_observed_exploration(
            uid,
            now,
            OP_RLV2_GIVE_UP_GAME, Action::Leave, None,
            |player, package| {
                let outcome = dtnext_rules::rlv2::give_up_game(&mut player.player, package, now)?;
                let changed = matches!(outcome, dtnext_rules::rlv2::GiveUpOutcome::Cleared);
                let part = player.take_delta_part();
                Ok((changed, ShardReply::plain(response::rlv2_give_up_game_body(b"\"ok\"", part.as_bytes()))))
            },
        )
    }

    /// /rlv2/finishEvent：确认当前开局事件，进层时按节点变化附带推送。
    pub(super) fn rlv2_finish_event(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_observed_exploration(
            uid,
            now,
            OP_RLV2_FINISH_EVENT, Action::Event, None,
            |player, package| {
                let version = player.player.version();
                let pushes = dtnext_rules::rlv2::finish_event(&mut player.player, &rogue_context(package), now)?;
                let changed = player.player.version() != version;
                let push_bytes = rlv2_optional_push_bytes(&pushes);
                let part = player.take_delta_part();
                Ok((
                    changed,
                    ShardReply::plain(response::rlv2_finish_event_body(
                        push_bytes.as_deref(),
                        part.as_bytes(),
                    )),
                ))
            },
        )
    }

    /// /rlv2/moveAndBattleStart（移动开战；官方响应顶层 battleId + playerDataDelta）。
    pub(super) fn rlv2_move_and_battle_start(
        &mut self,
        uid: &str,
        now: i64,
        to: &serde_json::Value,
        squad: &serde_json::Value,
    ) -> ShardResult {
        self.commit_observed_exploration(
            uid, now, OP_RLV2_MOVE_AND_BATTLE_START, Action::EnterBattle, None,
            |player, package| {
                let battle_id = dtnext_rules::rlv2::move_and_battle_start(
                    &mut player.player, &rogue_context(package), now, to, squad,
                )?;
                tracing::info!(battle_id = %battle_id, "rlv2 moveAndBattleStart");
                let part = player.take_delta_part();
                let battle_id_bytes = serde_json::to_vec(&battle_id).unwrap_or_default();
                Ok((true, ShardReply::plain(response::rlv2_move_and_battle_start_body(None,
                    &battle_id_bytes, part.as_bytes(),
                ))))
            },
        )
    }

    pub(super) fn rlv2_start_queued_battle(
        &mut self,
        uid: &str,
        now: i64,
        stage_id: &str,
        squad: &serde_json::Value,
    ) -> ShardResult {
        self.commit_user_request_checked(
            uid,
            now,
            OP_RLV2_MOVE_AND_BATTLE_START,
            move |worker, _| {
                let package = worker
                    .package
                    .clone()
                    .ok_or_else(|| ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
                let before = Observation::capture(&mut worker.player);
                let battle_id = {
                    dtnext_rules::rlv2::start_queued_battle(
                        &mut worker.player,
                        &package,
                        now,
                        stage_id,
                        squad,
                    )?
                };
                before.record(&mut worker.player, &package.content_hash, now, Action::EnterBattle, Some(stage_id))?;
                let part = worker.take_delta_part();
                let battle_id_bytes =
                    serde_json::to_vec(&battle_id).unwrap_or_else(|_| b"\"\"".to_vec());
                Ok(ShardReply::plain(response::rlv2_move_and_battle_start_body(None,
                    &battle_id_bytes,
                    part.as_bytes(),
                )))
            },
        )
    }

    /// /rlv2/battleFinish（解密战报、结算经验与 pending；官方响应只有 playerDataDelta）。
    pub(super) fn rlv2_battle_finish(
        &mut self,
        uid: &str,
        now: i64,
        data: &str,
        sky_snapshot: Option<&str>,
    ) -> ShardResult {
        self.commit_user_request_checked(
            uid, now, OP_RLV2_BATTLE_FINISH,
            |player, package| {
                let package = package
                    .ok_or_else(|| ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
                let snapshot = dtnext_rules::rlv2::PushSnapshot::capture(&mut player.player);
                let before = Observation::capture(&mut player.player);
                let (report, finish) = dtnext_rules::rlv2::battle_finish_with_data(
                    &mut player.player, &rogue_context(package), now, data, sky_snapshot,
                )?;
                before.record(&mut player.player, &package.content_hash, now,
                    if finish.victory { Action::Victory } else { Action::Defeat }, None)?;
                tracing::info!(
                    complete_state = report.complete_state, victory = finish.victory,
                    final_battle = finish.final_battle, "rlv2 battleFinish"
                );
                let part = player.take_delta_part();
                let reply = ShardReply::plain(response::rlv2_battle_finish_body(
                    &rlv2_push_bytes(&finish.push_messages), part.as_bytes(),
                ));
                attach_transition_pushes(reply, snapshot, &mut player.player, package)
            },
        )
    }

    /// /rlv2/chooseBattleReward（领取一组战斗奖励；官方响应只有 playerDataDelta）。
    pub(super) fn rlv2_choose_battle_reward(
        &mut self,
        uid: &str,
        now: i64,
        index: i64,
        sub: i64,
    ) -> ShardResult {
        self.commit_observed_exploration(
            uid, now, OP_RLV2_CHOOSE_BATTLE_REWARD, Action::Reward, None,
            |player, package| {
                let (changed, pushes) = dtnext_rules::rlv2::choose_battle_reward(
                    &mut player.player, &rogue_context(package), now, index, sub,
                )?;
                tracing::info!(index, sub, "rlv2 chooseBattleReward");
                let part = player.take_delta_part();
                Ok((changed, ShardReply::plain(response::rlv2_choose_battle_reward_body(
                    &rlv2_push_bytes(&pushes), part.as_bytes(),
                ))))
            },
        )
    }

    /// /rlv2/finishBattleReward（清 BATTLE_REWARD 回到 WAIT_MOVE）。
    pub(super) fn rlv2_finish_battle_reward(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_observed_exploration(
            uid, now, OP_RLV2_FINISH_BATTLE_REWARD, Action::Event, None,
            |player, package| {
                let version = player.player.version();
                let pushes = dtnext_rules::rlv2::finish_battle_reward(&mut player.player, &rogue_context(package), now)?;
                let changed = player.player.version() != version;
                tracing::info!("rlv2 finishBattleReward");
                let part = player.take_delta_part();
                Ok((changed, ShardReply::plain(response::rlv2_finish_battle_reward_body(
                    &rlv2_push_bytes(&pushes), part.as_bytes(),
                ))))
            },
        )
    }

    /// /rlv2/moveTo（普通移动；官方响应只有 playerDataDelta）。
    pub(super) fn rlv2_move_to(
        &mut self,
        uid: &str,
        now: i64,
        to: &serde_json::Value,
    ) -> ShardResult {
        self.commit_observed_exploration(
            uid, now, OP_RLV2_MOVE_TO, Action::Move, None,
            |player, package| {
                let version = player.player.version();
                dtnext_rules::rlv2::move_to(&mut player.player, &rogue_context(package), now, to)?;
                let changed = player.player.version() != version;
                let part = player.take_delta_part();
                Ok((changed, ShardReply::plain(response::rlv2_move_to_body(None, part.as_bytes()))))
            },
        )
    }

    /// /rlv2/selectChoice（场景选项结算；官方响应顶层 items + playerDataDelta）。
    pub(super) fn rlv2_select_choice(&mut self, uid: &str, now: i64, choice: &str) -> ShardResult {
        self.commit_observed_exploration(
            uid,
            now,
            OP_RLV2_SELECT_CHOICE, Action::Branch, Some(choice),
            |player, package| {
                let before = player.player.version();
                let outcome = dtnext_rules::rlv2::select_choice(&mut player.player, &rogue_context(package), now, choice)?;
                let changed = player.player.version() != before;
                let items = serde_json::to_vec(&outcome.items)?;
                let part = player.take_delta_part();
                Ok((changed, ShardReply::plain(response::rlv2_select_choice_body(
                    &rlv2_push_bytes(&outcome.push_messages), &items, part.as_bytes(),
                ))))
            },
        )
    }

    /// /rlv2/confirmPredict（确认预测；官方响应顶层只有 playerDataDelta）。
    pub(super) fn rlv2_confirm_predict(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_user_request_checked(
            uid, now, OP_RLV2_CONFIRM_PREDICT,
            |player, _| {
                dtnext_rules::rlv2::confirm_predict(&mut player.player)?;
                tracing::info!("rlv2 confirmPredict");
                Ok(player.delta_reply(response::rlv2_confirm_predict_body))
            },
        )
    }

    pub(super) fn rlv2_use_totem(
        &mut self,
        uid: &str,
        now: i64,
        totem_index: &[String],
        node_index: &[String],
    ) -> ShardResult {
        self.commit_user_request_checked(
            uid,
            now,
            OP_RLV2_USE_TOTEM,
            |player, package| {
                let package = package.ok_or_else(|| ShardError::unavailable("内容包未加载"))?;
                let outcome = dtnext_rules::rlv2::use_totem(
                    &mut player.player, package, now, totem_index, node_index,
                )?;
                let pushes = rlv2_optional_push_bytes(&outcome.pushes);
                let targets = serde_json::to_vec(&outcome.targets)?;
                let part = player.take_delta_part();
                Ok(ShardReply::plain(response::rlv2_use_totem_body(
                    &targets, part.as_bytes(), pushes.as_deref(),
                )))
            },
        )
    }

    /// 切片 184：/rlv2/activeRecruitTicket（state0→1，生成候选并前插 RECRUIT）。
    pub(super) fn rlv2_active_recruit_ticket(
        &mut self,
        uid: &str,
        now: i64,
        id: &str,
    ) -> ShardResult {
        self.commit_user_request_checked(
            uid, now, OP_RLV2_ACTIVE_RECRUIT_TICKET,
            |player, package| {
                let package = package.ok_or_else(||
                    ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
                let changed = dtnext_rules::rlv2::active_recruit_ticket(&mut player.player, package, now, id)?;
                tracing::info!(id, changed, "rlv2 activeRecruitTicket");
                Ok(player.delta_reply(response::rlv2_active_recruit_ticket_body))
            },
        )
    }

    /// 切片 184：/rlv2/recruitChar（chars + delta；成功时扣希望并写 troop）。
    pub(super) fn rlv2_recruit_char(
        &mut self,
        uid: &str,
        now: i64,
        ticket_index: &str,
        option_id: &str,
    ) -> ShardResult {
        self.commit_observed_exploration(
            uid, now, OP_RLV2_RECRUIT_CHAR, Action::Recruit, None,
            |player, package| {
                let outcome = dtnext_rules::rlv2::recruit_char(
                    &mut player.player, &rogue_context(package), now, ticket_index, option_id,
                )?;
                tracing::info!(ticket_index, option_id, changed = outcome.changed, "rlv2 recruitChar");
                let chars = serde_json::to_vec(&outcome.chars).unwrap_or_else(|_| b"[]".to_vec());
                let pushes = rlv2_optional_push_bytes(&outcome.pushes);
                let part = player.take_delta_part();
                Ok((outcome.changed, ShardReply::plain(response::rlv2_recruit_char_body(&chars, part.as_bytes(), pushes.as_deref()))))
            },
        )
    }

    /// 切片 184：/rlv2/closeRecruitTicket（state→3、list=[]，票保留）。
    pub(super) fn rlv2_close_recruit_ticket(
        &mut self,
        uid: &str,
        now: i64,
        id: &str,
    ) -> ShardResult {
        self.commit_user_request_checked(
            uid, now, OP_RLV2_CLOSE_RECRUIT_TICKET,
            |player, _| {
                let changed = dtnext_rules::rlv2::close_recruit_ticket(&mut player.player, id)?;
                tracing::info!(id, changed, "rlv2 closeRecruitTicket");
                Ok(player.delta_reply(response::rlv2_close_recruit_ticket_body))
            },
        )
    }

    pub(super) fn rlv2_get_ticket_assist_list(
        &mut self,
        uid: &str,
        now: i64,
        ticket_index: &str,
        profession: &str,
        assist_list: &[serde_json::Value],
    ) -> ShardResult {
        self.commit_user_request_checked(
            uid,
            now,
            OP_RLV2_GET_TICKET_ASSIST_LIST,
            |player, package| {
                let package = package
                    .ok_or_else(|| ShardError::unavailable("内容包未加载，无法处理集成战略请求"))?;
                dtnext_rules::rlv2::get_ticket_assist_list(
                    &mut player.player,
                    package,
                    ticket_index,
                    profession,
                    assist_list,
                )?;
                Ok(player.delta_reply(response::rlv2_get_ticket_assist_list_body))
            },
        )
    }

    pub(super) fn rlv2_recruit_assist_char(
        &mut self,
        uid: &str,
        now: i64,
        ticket_index: &str,
        profession: &str,
        assist_uid: &str,
        assist_char_id: &str,
    ) -> ShardResult {
        self.commit_observed_exploration(
            uid, now, OP_RLV2_RECRUIT_ASSIST_CHAR, Action::Assist, None,
            |player, package| {
                let outcome = dtnext_rules::rlv2::recruit_assist_char(
                    &mut player.player, &rogue_context(package), now, ticket_index, profession, assist_uid, assist_char_id,
                )?;
                let chars = serde_json::to_vec(&outcome.chars).unwrap_or_else(|_| b"[]".to_vec());
                let pushes = rlv2_optional_push_bytes(&outcome.pushes);
                let part = player.take_delta_part();
                Ok((outcome.changed, ShardReply::plain(response::rlv2_recruit_assist_char_body(&chars, part.as_bytes(), pushes.as_deref()))))
            },
        )
    }

    pub(super) fn rlv2_stash_recruit_ticket(
        &mut self,
        uid: &str,
        now: i64,
        index: &str,
    ) -> ShardResult {
        self.commit_user_request_checked(
            uid, now, OP_RLV2_STASH_RECRUIT_TICKET,
            |player, package| {
                let package = package.ok_or_else(||
                    ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
                dtnext_rules::rlv2::stash_recruit_ticket(&mut player.player, package, index)?;
                Ok(player.delta_reply(response::rlv2_stash_recruit_ticket_body))
            },
        )
    }

    pub(super) fn rlv2_use_stashed_ticket(
        &mut self,
        uid: &str,
        now: i64,
        id: &str,
    ) -> ShardResult {
        self.commit_user_request_checked(
            uid, now, OP_RLV2_USE_STASHED_TICKET,
            |player, package| {
                let package = package.ok_or_else(||
                    ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
                dtnext_rules::rlv2::use_stashed_ticket(&mut player.player, package, now, id)?;
                Ok(player.delta_reply(response::rlv2_use_stashed_ticket_body))
            },
        )
    }

    pub(super) fn rlv2_dice_choice(&mut self, uid: &str, now: i64, choice: &str) -> ShardResult {
        self.commit_observed_exploration(
            uid, now, OP_RLV2_DICE_CHOICE, Action::Dice, Some(choice),
            |player, package| {
                let pushes = dtnext_rules::rlv2::dice_choice(&mut player.player, &rogue_context(package), now, choice)?;
                let pushes = rlv2_optional_push_bytes(&pushes);
                tracing::info!(choice, "rlv2 diceChoice");
                let part = player.take_delta_part();
                Ok((true, ShardReply::plain(response::rlv2_dice_choice_body(pushes.as_deref(), part.as_bytes()))))
            },
        )
    }

    /// /rlv2/gameSettle：结算、领取委托报酬与清理当前局同一提交。
    pub(super) fn rlv2_game_settle(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_observed_exploration(
            uid, now, OP_RLV2_GAME_SETTLE, Action::Finish, None,
            |staged, package| {
                let theme = staged.player.get(&["rlv2", "current", "game", "theme"])
                    .and_then(|value| value.as_str().map(str::to_string));
                let outer_before = theme.as_deref()
                    .and_then(|theme| staged.player.get(&["rlv2", "outer", theme]))
                    .unwrap_or_else(|| serde_json::json!({}));
                let outcome = dtnext_rules::rlv2::settle::game_settle(&mut staged.player, &rogue_context(package), now)?;
                let mut outer = dtnext_rules::rlv2::settle::build_settle_outer(
                    &outer_before, &outcome.outer, outcome.mission_samples, outcome.relic_samples,
                );
                if !outcome.sp_operator_info.is_empty() {
                    outer["spOperatorInfo"] = serde_json::Value::Array(outcome.sp_operator_info);
                }
                let game_bytes = serde_json::to_vec(&outcome.game).unwrap_or_default();
                let outer_bytes = serde_json::to_vec(&outer).unwrap_or_default();
                let push = dtnext_rules::rlv2::newly_unlocked_challenge(
                    &outcome.theme, &outer_before, &outcome.outer,
                ).map(|event| rlv2_push_bytes(&[event]));
                let forced: [&[&str]; 2] = [
                    &["rlv2", "current"],
                    &["rlv2", "outer", outcome.theme.as_str()],
                ];
                let part = staged.take_delta_part_with_forced(&forced);
                Ok((true, ShardReply::plain(response::rlv2_game_settle_body(
                    &game_bytes, &outer_bytes, part.as_bytes(), push.as_deref(),
                ))))
            },
        )
    }
    /// 商店统一动作：2.7.71 shopAction 与 2.7.91 buyGoods/leaveShop 共用。
    pub(super) fn rlv2_shop_action(
        &mut self,
        uid: &str,
        now: i64,
        buy: &[String],
        recycle: &[String],
        leave: bool,
    ) -> ShardResult {
        self.commit_observed_exploration(
            uid, now, OP_RLV2_SHOP_ACTION, Action::Shop, None,
            |player, package| {
                let (changed, pushes) = dtnext_rules::rlv2::shop_action_with_pushes(
                    &mut player.player, &rogue_context(package), now, buy, recycle, leave,
                )?;
                tracing::info!(buy = buy.len(), recycle = recycle.len(), leave, changed, "rlv2 shopAction");
                let part = player.take_delta_part();
                Ok((changed, ShardReply::plain(response::rlv2_shop_action_body(
                    &rlv2_push_bytes(&pushes), part.as_bytes(),
                ))))
            },
        )
    }

    /// 商店刷新：direct 立即换货；r2 dice 模式先生成 DICE，待 LEAVE 换货。
    pub(super) fn rlv2_refresh_shop(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_rlv2_progression_request(
            uid, now, OP_RLV2_REFRESH_SHOP,
            |player, package| {
                let changed = dtnext_rules::rlv2::refresh_shop(&mut player.player, package, now)?;
                let part = player.take_delta_part();
                Ok((changed, ShardReply::plain(response::rlv2_refresh_shop_body(None, part.as_bytes()))))
            },
        )
    }

    /// /rlv2/bankPut：投入 1 源石锭并结算 BankRewards。
    pub(super) fn rlv2_bank_put(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_rlv2_progression_request(
            uid, now, OP_RLV2_BANK_PUT,
            |player, package| {
                let changed = dtnext_rules::rlv2::bank_put(&mut player.player, package, now)?;
                tracing::info!(changed, "rlv2 bankPut");
                let part = player.take_delta_part();
                Ok((changed, ShardReply::plain(response::rlv2_bank_put_body(part.as_bytes()))))
            },
        )
    }

    /// /rlv2/bankWithdraw：fee_add/exchange 两套取款语义。
    pub(super) fn rlv2_bank_withdraw(
        &mut self,
        uid: &str,
        now: i64,
        count: Option<i64>,
    ) -> ShardResult {
        self.commit_rlv2_progression_request(
            uid, now, OP_RLV2_BANK_WITHDRAW,
            |player, package| {
                let changed = dtnext_rules::rlv2::bank_withdraw(&mut player.player, package, count)?;
                tracing::info!(changed, count, "rlv2 bankWithdraw");
                let part = player.take_delta_part();
                Ok((changed, ShardReply::plain(response::rlv2_bank_withdraw_body(part.as_bytes()))))
            },
        )
    }

    pub(super) fn rlv2_confirm_trader_return(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_rlv2_progression_request(
            uid, now, OP_RLV2_CONFIRM_TRADER_RETURN,
            |player, _| {
                let changed = dtnext_rules::rlv2::confirm_trader_return(&mut player.player)?;
                tracing::info!(changed, "rlv2 confirmTraderReturn");
                let part = player.take_delta_part();
                Ok((changed, ShardReply::plain(response::rlv2_confirm_trader_return_body(part.as_bytes()))))
            },
        )
    }

    /// /rlv2/confirmZoneReward：消费区域奖励展示 key，响应恒带完整 current.player。
    pub(super) fn rlv2_confirm_zone_reward(
        &mut self,
        uid: &str,
        now: i64,
        item_type: &str,
    ) -> ShardResult {
        self.commit_user_request_checked(
            uid, now, OP_RLV2_CONFIRM_ZONE_REWARD,
            |player, package| {
                let before = Observation::capture(&mut player.player);
                let changed = dtnext_rules::rlv2::confirm_zone_reward(&mut player.player, item_type)?;
                if let Some(package) = package.filter(|_| changed) {
                    before.record(&mut player.player, &package.content_hash, now, Action::Zone, Some(item_type))?;
                }
                tracing::info!(changed, item_type, "rlv2 confirmZoneReward");
                let part = if changed {
                    player.take_delta_part_with_forced(&[&["rlv2", "current", "player"]])
                } else {
                    player.take_delta_part()
                };
                Ok(ShardReply::plain(response::rlv2_confirm_zone_reward_body(None, part.as_bytes())))
            },
        )
    }

    /// /rlv2/rerollNode：rogue_4 节点变化，成功时下发改动节点/构想。
    pub(super) fn rlv2_reroll_node(
        &mut self,
        uid: &str,
        now: i64,
        node_index: &str,
    ) -> ShardResult {
        self.commit_user_request_checked(
            uid, now, OP_RLV2_REROLL_NODE,
            |player, package| {
                let package = package.ok_or_else(||
                    ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
                let changed = dtnext_rules::rlv2::reroll_node(&mut player.player, package, now, node_index)?;
                tracing::info!(changed, node_index, "rlv2 rerollNode");
                Ok(player.delta_reply(response::rlv2_reroll_node_body))
            },
        )
    }

    /// /rlv2/shopBattleStart：排队 BATTLE 并把商店转为战后零价拾取状态。
    pub(super) fn rlv2_shop_battle_start(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_user_request_checked(
            uid, now, OP_RLV2_SHOP_BATTLE_START,
            |player, package| {
                let package = package.ok_or_else(||
                    ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
                let changed = dtnext_rules::rlv2::shop_battle_start(&mut player.player, package, now)?;
                tracing::info!(changed, "rlv2 shopBattleStart");
                Ok(player.delta_reply(response::rlv2_shop_battle_start_body))
            },
        )
    }

    pub(super) fn rlv2_node_mission(
        &mut self,
        uid: &str,
        now: i64,
        action: crate::player_ops::rlv2::NodeMissionAction,
    ) -> ShardResult {
        self.commit_user_request_checked(
            uid,
            now,
            crate::persist::OP_RLV2_NODE_MISSION,
            |worker, package| {
                let package = package.ok_or_else(|| ShardError::internal("内容包未加载"))?;
                dtnext_rules::rlv2::node_mission(&mut worker.player, package, now, action)?;
                Ok(worker.delta_reply(response::rlv2_node_mission_confirm_body))
            },
        )
    }

    /// /rlv2/readEndingChange：确认结局变化提示。
    pub(super) fn rlv2_read_ending_change(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_user_request_checked(
            uid, now, OP_RLV2_READ_ENDING_CHANGE,
            |player, _| {
                let changed = dtnext_rules::rlv2::read_ending_change(&mut player.player)?;
                tracing::info!(changed, "rlv2 readEndingChange");
                Ok(player.delta_reply(response::rlv2_read_ending_change_body))
            },
        )
    }

    /// /rlv2/setPinned：设置/取消全局置顶主题。
    pub(super) fn rlv2_set_pinned(&mut self, uid: &str, now: i64, id: Option<&str>) -> ShardResult {
        self.commit_user_request_checked(
            uid, now, OP_RLV2_SET_PINNED,
            |player, package| {
                let package = package.ok_or_else(||
                    ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
                let changed = dtnext_rules::rlv2::set_pinned(&mut player.player, package, id)?;
                tracing::info!(changed, id = ?id, "rlv2 setPinned");
                Ok(player.delta_reply(response::rlv2_set_pinned_body))
            },
        )
    }

    /// /rlv2/chooseInitialExploreTool：消费开局探索工具 pending。
    pub(super) fn rlv2_choose_initial_explore_tool(
        &mut self,
        uid: &str,
        now: i64,
        select: &str,
    ) -> ShardResult {
        self.commit_user_request_checked(
            uid, now, OP_RLV2_CHOOSE_INITIAL_EXPLORE_TOOL,
            |player, _| {
                let changed = dtnext_rules::rlv2::choose_initial_explore_tool(&mut player.player, now, select)?;
                tracing::info!(changed, select, "rlv2 chooseInitialExploreTool");
                let part = player.take_delta_part();
                Ok(ShardReply::plain(response::rlv2_choose_initial_explore_tool_body(None,
                    part.as_bytes(),
                )))
            },
        )
    }

    pub(super) fn rlv2_expedition_choice(&mut self, uid: &str, now: i64, choice: Option<&str>, leave: bool) -> ShardResult {
        self.commit_user_request_checked(uid, now, crate::persist::OP_RLV2_EXPEDITION_CHOICE, |player, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法处理先行一步"))?;
            let snapshot = dtnext_rules::rlv2::PushSnapshot::capture(&mut player.player);
            let pushes = dtnext_rules::rlv2::expedition_choice(&mut player.player, package, now, choice, leave)?;
            let pushes = rlv2_optional_push_bytes(&pushes);
            let part = player.take_delta_part();
            attach_transition_pushes(ShardReply::plain(response::rlv2_expedition_choice_body(1, part.as_bytes(), pushes.as_deref())), snapshot, &mut player.player, package)
        })
    }

    pub(super) fn rlv2_confirm_expedition_return(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_user_request_checked(uid, now, crate::persist::OP_RLV2_CONFIRM_EXPEDITION_RETURN, |player, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("内容包未加载"))?;
            let snapshot = dtnext_rules::rlv2::PushSnapshot::capture(&mut player.player);
            dtnext_rules::rlv2::confirm_expedition_return(&mut player.player, &rogue_context(package), now)?;
            let part = player.take_delta_part();
            attach_transition_pushes(ShardReply::plain(response::rlv2_confirm_expedition_return_body(None, part.as_bytes())), snapshot, &mut player.player, package)
        })
    }

    pub(super) fn rlv2_sarkaz_request(
        &mut self,
        uid: &str,
        now: i64,
        command: Rlv2SarkazCommand,
    ) -> ShardResult {
        use dtnext_rules::rlv2;

        self.commit_user_request_checked(uid, now, OP_RLV2_SARKAZ, |staged, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("内容包未加载"))?;
            let state = &mut staged.player;
            let snapshot = dtnext_rules::rlv2::PushSnapshot::capture(state);
            let (result, encode): (_, fn(Option<&[u8]>, &[u8]) -> Vec<u8>) = match command {
                Rlv2SarkazCommand::LoseFragment { fragment_index } => (
                    rlv2::lose_fragment(state, package, now, &fragment_index),
                    response::rlv2_lose_fragment_body,
                ),
                Rlv2SarkazCommand::UseInspiration { fragment_index } => (
                    rlv2::use_inspiration(state, package, now, &fragment_index),
                    response::rlv2_use_inspiration_body,
                ),
                Rlv2SarkazCommand::SetTroopCarry { troop_carry } => (
                    rlv2::set_troop_carry(state, package, now, &troop_carry),
                    response::rlv2_set_troop_carry_body,
                ),
                Rlv2SarkazCommand::Alchemy {
                    leave,
                    fragment_index,
                } => (
                    rlv2::alchemy(state, &rogue_context(package), now, leave, &fragment_index),
                    response::rlv2_alchemy_body,
                ),
                Rlv2SarkazCommand::AlchemyReward { index } => (
                    rlv2::alchemy_reward(state, &rogue_context(package), now, index),
                    response::rlv2_alchemy_reward_body,
                ),
                Rlv2SarkazCommand::UpgradeNode { node_type } => (
                    rlv2::upgrade_node(state, package, now, &node_type),
                    response::rlv2_upgrade_node_body,
                ),
            };
            let pushes = result?;
            let pushes = rlv2_optional_push_bytes(&pushes);
            let delta = staged.take_delta_part();
            attach_transition_pushes(ShardReply::plain(encode(pushes.as_deref(), delta.as_bytes())), snapshot, &mut staged.player, package)
        })
    }

    pub(super) fn rlv2_scrap_change_vehicle(
        &mut self,
        uid: &str,
        now: i64,
        inst_id: Option<&str>,
    ) -> ShardResult {
        self.commit_rlv2_scrap_request(
            uid,
            now,
            OP_RLV2_SCRAP_CHANGE_VEHICLE,
            |player, package| {
                let pushes =
                    dtnext_rules::rlv2::scrap_change_vehicle(&mut player.player, package, inst_id)?;
                let push_bytes = serde_json::to_vec(&pushes)?;
                let part = player.take_delta_part();
                Ok(ShardReply::plain(response::rlv2_scrap_change_vehicle_body(
                    &push_bytes,
                    part.as_bytes(),
                )))
            },
        )
    }

    pub(super) fn rlv2_scrap_discard(&mut self, uid: &str, now: i64, inst_id: &str) -> ShardResult {
        self.commit_rlv2_progression_request(
            uid,
            now,
            OP_RLV2_SCRAP_DISCARD,
            |player, package| {
                let pushes =
                    dtnext_rules::rlv2::scrap_discard(&mut player.player, &rogue_context(package), now, inst_id)?;
                let push_bytes = serde_json::to_vec(&pushes)?;
                let part = player.take_delta_part();
                Ok((true, ShardReply::plain(response::rlv2_scrap_lose_scrap_body(
                    &push_bytes,
                    part.as_bytes(),
                ))))
            },
        )
    }

    pub(super) fn rlv2_unlock_buff(
        &mut self,
        uid: &str,
        now: i64,
        theme: &str,
        buff: &str,
    ) -> ShardResult {
        self.commit_rlv2_progression_request(
            uid,
            now,
            OP_RLV2_UNLOCK_BUFF,
            |player, package| {
                let changed = dtnext_rules::rlv2::unlock_buff(&mut player.player, package, theme, buff, now)?;
                let part = player.take_delta_part();
                Ok((
                    changed,
                    ShardReply::plain(response::rlv2_unlock_buff_body(part.as_bytes())),
                ))
            },
        )
    }

    pub(super) fn rlv2_refresh_month_mission(
        &mut self, uid: &str, now: i64, theme: &str, index: i64,
    ) -> ShardResult {
        self.commit_rlv2_progression_request(
            uid, now, OP_RLV2_REFRESH_MONTH_MISSION,
            |staged, package| {
                let changed = dtnext_rules::rlv2::refresh_month_mission(&mut staged.player, package, now, theme, index)?;
                let part = staged.take_delta_part();
                Ok((changed, ShardReply::plain(response::rlv2_refresh_month_mission_body(part.as_bytes()))))
            },
        )
    }

    pub(super) fn rlv2_claim_samples(
        &mut self, uid: &str, now: i64, theme: &str, rewards: &[String],
    ) -> ShardResult {
        self.commit_rlv2_progression_request(uid, now, OP_RLV2_CLAIM_SAMPLES, |player, pkg| {
                let version = player.player.version();
                let items = dtnext_rules::rlv2::claim_samples(&mut player.player, &rogue_context(pkg), now, theme, rewards)?;
                let changed = version != player.player.version();
                let part = player.take_delta_part();
                Ok((changed, ShardReply::plain(response::rlv2_claim_samples_body(&rlv2_push_bytes(&items), part.as_bytes()))))
            })
    }

    pub(super) fn rlv2_purchase_levels(
        &mut self, uid: &str, now: i64, theme: &str, reward: &str, cost: i64,
    ) -> ShardResult {
        self.commit_rlv2_progression_request(uid, now, OP_RLV2_PURCHASE_LEVELS, |player, pkg| {
                let version = player.player.version();
                let items = dtnext_rules::rlv2::purchase_levels(&mut player.player, &rogue_context(pkg), now, theme, reward, cost)?;
                let changed = version != player.player.version();
                let part = player.take_delta_part();
                Ok((changed, ShardReply::plain(response::rlv2_purchase_levels_body(&rlv2_push_bytes(&items), part.as_bytes()))))
            })
    }

    pub(super) fn rlv2_scrap_identify(&mut self, uid: &str, now: i64, count: i64) -> ShardResult {
        self.commit_rlv2_scrap_request(
            uid,
            now,
            OP_RLV2_SCRAP_IDENTIFY,
            |player, package| {
                let outcome =
                    dtnext_rules::rlv2::scrap_identify(&mut player.player, package, now, count)?;
                let scrap = serde_json::to_vec(&outcome.scrap)?;
                let legacy = serde_json::to_vec(&outcome.legacy)?;
                let pushes = serde_json::to_vec(&outcome.push_messages)?;
                let part = player.take_delta_part();
                Ok(ShardReply::plain(response::rlv2_scrap_identify_body(
                    &scrap,
                    &legacy,
                    &pushes,
                    part.as_bytes(),
                )))
            },
        )
    }

    pub(super) fn rlv2_scrap_sacrifice_choice(
        &mut self,
        uid: &str,
        now: i64,
        choice: Option<&str>,
        leave: bool,
    ) -> ShardResult {
        self.commit_rlv2_scrap_request(
            uid,
            now,
            OP_RLV2_SCRAP_SACRIFICE_CHOICE,
            |player, package| {
                let pushes = dtnext_rules::rlv2::scrap_sacrifice_choice(
                    &mut player.player,
                    &rogue_context(package),
                    now,
                    choice,
                    leave,
                )?;
                let push_bytes = serde_json::to_vec(&pushes)?;
                let part = player.take_delta_part();
                Ok(ShardReply::plain(response::rlv2_sacrifice_choice_body(
                    &push_bytes,
                    part.as_bytes(),
                )))
            },
        )
    }

    pub(super) fn rlv2_leave_special_zone(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_user_request_checked(
            uid,
            now,
            OP_RLV2_SPECIAL_ZONE_LEAVE,
            |player, package| {
                let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法离开特殊区域"))?;
                let snapshot = dtnext_rules::rlv2::PushSnapshot::capture(&mut player.player);
                dtnext_rules::rlv2::leave_special_zone(&mut player.player, &rogue_context(package), now)?;
                let part = player.take_delta_part();
                attach_transition_pushes(ShardReply::plain(response::rlv2_special_zone_leave_body(None, part.as_bytes())), snapshot, &mut player.player, package)
            },
        )
    }

    pub(super) fn rlv2_grid_zone_move_to(
        &mut self,
        uid: &str,
        now: i64,
        route: &serde_json::Value,
    ) -> ShardResult {
        self.commit_observed_exploration(
            uid,
            now,
            OP_RLV2_GRID_ZONE_MOVE_TO, Action::Move, None,
            |player, package| {
                let pushes = dtnext_rules::rlv2::grid_move_to(&mut player.player, &rogue_context(package), now, route)?;
                let part = player.take_delta_part();
                Ok((true, ShardReply::plain(response::rlv2_grid_zone_move_to_body(&rlv2_push_bytes(&pushes), part.as_bytes()))))
            },
        )
    }

    pub(super) fn rlv2_grid_zone_move_and_battle_start(
        &mut self,
        uid: &str,
        now: i64,
        route: &serde_json::Value,
        stage_id: &str,
        squad: &serde_json::Value,
    ) -> ShardResult {
        let battle_id = training_battle_id(now, uid);
        self.commit_observed_exploration(
            uid,
            now,
            OP_RLV2_GRID_ZONE_MOVE_AND_BATTLE_START, Action::EnterBattle, Some(stage_id),
            move |player, package| {
                let pushes = dtnext_rules::rlv2::grid_move_and_battle_start(
                    &mut player.player,
                    &rogue_context(package),
                    now,
                    route,
                    stage_id,
                    squad,
                    &battle_id,
                )?;
                let part = player.take_delta_part();
                let battle_id_bytes = serde_json::to_vec(&battle_id)?;
                Ok((true, ShardReply::plain(response::rlv2_grid_zone_move_and_battle_start_body(
                    &rlv2_push_bytes(&pushes),
                    0,
                    &battle_id_bytes,
                    false,
                    0,
                    false,
                    false,
                    part.as_bytes(),
                ))))
            },
        )
    }

    pub(super) fn rlv2_grid_zone_empty_step(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_observed_exploration(
            uid,
            now,
            OP_RLV2_GRID_ZONE_EMPTY_STEP, Action::Move, None,
            |player, package| {
                let pushes = dtnext_rules::rlv2::grid_empty_step(&mut player.player, package, now)?;
                let pushes = rlv2_optional_push_bytes(&pushes);
                let part = player.take_delta_part();
                Ok((true, ShardReply::plain(response::rlv2_grid_zone_empty_step_body(part.as_bytes(), pushes.as_deref()))))
            },
        )
    }

    pub(super) fn rlv2_grid_zone_read_step_zero(
        &mut self,
        uid: &str,
        now: i64,
    ) -> ShardResult {
        self.commit_rlv2_progression_request(
            uid,
            now,
            OP_RLV2_GRID_ZONE_READ_STEP_ZERO,
            |player, package| {
                let before = player.player.version();
                let pushes = dtnext_rules::rlv2::grid_read_step_zero(&mut player.player, package, now)?;
                let pushes = rlv2_optional_push_bytes(&pushes);
                let part = player.take_delta_part();
                Ok((player.player.version() != before, ShardReply::plain(response::rlv2_grid_zone_read_step_zero_body(
                    part.as_bytes(), pushes.as_deref(),
                ))))
            },
        )
    }
}

pub(super) fn captures_transition(op: u16) -> bool {
    matches!(op,
        OP_RLV2_CHOOSE_INITIAL_RELIC | OP_RLV2_CHOOSE_INITIAL_EXPLORE_TOOL |
        OP_RLV2_FINISH_EVENT | OP_RLV2_MOVE_AND_BATTLE_START | OP_RLV2_MOVE_TO |
        OP_RLV2_CHOOSE_BATTLE_REWARD | OP_RLV2_FINISH_BATTLE_REWARD | OP_RLV2_SELECT_CHOICE |
        OP_RLV2_RECRUIT_CHAR | OP_RLV2_RECRUIT_ASSIST_CHAR | OP_RLV2_DICE_CHOICE |
        OP_RLV2_SHOP_ACTION | OP_RLV2_REFRESH_SHOP | OP_RLV2_SCRAP_DISCARD |
        OP_RLV2_CONFIRM_ZONE_REWARD | OP_RLV2_GRID_ZONE_MOVE_TO |
        OP_RLV2_GRID_ZONE_MOVE_AND_BATTLE_START | OP_RLV2_GRID_ZONE_EMPTY_STEP |
        OP_RLV2_GRID_ZONE_READ_STEP_ZERO
    )
}

/// 把补充推送并入同一个成功响应，状态与日志均不依赖此表现层消息。
pub(super) fn attach_transition_pushes(
    mut reply: ShardReply,
    snapshot: Option<dtnext_rules::rlv2::PushSnapshot>,
    state: &mut dtnext_state::PlayerState,
    package: &Package,
) -> ShardResult {
    let Some(snapshot) = snapshot else { return Ok(reply) };
    let additions = snapshot.after(state, package, || {
        #[derive(serde::Deserialize)]
        struct Envelope {
            #[serde(rename = "pushMessage")]
            pushes: Option<Vec<serde_json::Value>>,
        }
        serde_json::from_slice::<Envelope>(&reply.bytes).map(|body| body.pushes.unwrap_or_default())
    })?;
    if additions.is_empty() { return Ok(reply) }
    reply.bytes = crate::response_push::attach(&reply.bytes, additions, true)?.into();
    Ok(reply)
}

fn rlv2_optional_push_bytes(pushes: &[serde_json::Value]) -> Option<Vec<u8>> {
    (!pushes.is_empty()).then(|| rlv2_push_bytes(pushes))
}

fn rlv2_push_bytes(pushes: &[serde_json::Value]) -> Vec<u8> {
    serde_json::to_vec(pushes).unwrap_or_else(|_| b"[]".to_vec())
}
