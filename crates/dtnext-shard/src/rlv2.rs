use crate::player_ops::rlv2::Rlv2SarkazCommand;
use dtnext_rules::rlv2::context as rogue_context;
use dtnext_rules::rlv2::inspection::{Action, Observation};
use super::*;
use crate::persist::*;

impl ShardWorker {
    pub(super) fn commit_rogue_request(
        &mut self, uid: &str, now: i64, op: u16,
        action: impl FnOnce(&mut PlayerWorker, &Package) -> ShardResult,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, op, |staged, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
            action(staged, package)
        })
    }

    pub(super) fn commit_observed_exploration(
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
                Ok((true, player.json_delta_reply(&pushes, response::rlv2_create_game_body)?))
            },
        )?;
        tracing::info!(theme, mode, mode_grade, "rlv2 createGame");
        Ok(reply)
    }

    pub(super) fn rlv2_move_and_battle_start(
        &mut self,
        uid: &str,
        now: i64,
        to: &serde_json::Value,
        stage_id: Option<&str>,
        squad: &serde_json::Value,
    ) -> ShardResult {
        if to.is_null() {
            return self.rlv2_start_queued_battle(uid, now, stage_id.unwrap_or_default(), squad);
        }
        self.commit_observed_exploration(
            uid, now, OP_RLV2_MOVE_AND_BATTLE_START, Action::EnterBattle, None,
            |player, package| {
                let battle_id = dtnext_rules::rlv2::move_and_battle_start(
                    &mut player.player, &rogue_context(package), now, to, squad,
                )?;
                tracing::info!(battle_id = %battle_id, "rlv2 moveAndBattleStart");
                let part = player.take_delta_part();
                let battle_id_bytes = serde_json::to_vec(&battle_id)?;
                Ok((true, ShardReply::plain(response::rlv2_move_and_battle_start_body(None,
                    &battle_id_bytes, part.as_bytes(),
                ))))
            },
        )
    }

    fn rlv2_start_queued_battle(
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
                    serde_json::to_vec(&battle_id)?;
                Ok(ShardReply::plain(response::rlv2_move_and_battle_start_body(None,
                    &battle_id_bytes,
                    part.as_bytes(),
                )))
            },
        )
    }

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
                    &serde_json::to_vec(&finish.push_messages)?, part.as_bytes(),
                ));
                attach_transition_pushes(reply, snapshot, &mut player.player, package)
            },
        )
    }

    /// 委托报酬必须与清理当前局一起提交。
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
                let game_bytes = serde_json::to_vec(&outcome.game)?;
                let outer_bytes = serde_json::to_vec(&outer)?;
                let push = dtnext_rules::rlv2::newly_unlocked_challenge(
                    &outcome.theme, &outer_before, &outcome.outer,
                ).map(|event| serde_json::to_vec(&[event])).transpose()?;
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

    pub(super) fn rlv2_expedition_choice(&mut self, uid: &str, now: i64, choice: Option<&str>, leave: bool) -> ShardResult {
        self.commit_user_request_checked(uid, now, crate::persist::OP_RLV2_EXPEDITION_CHOICE, |player, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法处理先行一步"))?;
            let snapshot = dtnext_rules::rlv2::PushSnapshot::capture(&mut player.player);
            let pushes = dtnext_rules::rlv2::expedition_choice(&mut player.player, package, now, choice, leave)?;
            let pushes = rlv2_optional_push_bytes(&pushes)?;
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
            let pushes = rlv2_optional_push_bytes(&pushes)?;
            let delta = staged.take_delta_part();
            attach_transition_pushes(ShardReply::plain(encode(pushes.as_deref(), delta.as_bytes())), snapshot, &mut staged.player, package)
        })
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
                    &serde_json::to_vec(&pushes)?,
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

pub(super) fn rlv2_optional_push_bytes(pushes: &[serde_json::Value]) -> serde_json::Result<Option<Vec<u8>>> {
    (!pushes.is_empty()).then(|| serde_json::to_vec(pushes)).transpose()
}
