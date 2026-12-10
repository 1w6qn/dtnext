//! Battle transactions and response plumbing shared by ordinary combat modes.

use super::*;

mod reply;
pub(super) use reply::FinishFields;

impl ShardWorker {
    /// 通用战斗内核：/campaignV2/battleStart（WAL op=194；被拒不记）。
    pub(super) fn campaign_v2_battle_start(
        &mut self,
        uid: &str,
        now: i64,
        stage_id: Option<&str>,
        use_practice_ticket: bool,
        squad: &serde_json::Value,
        assist_friend: Option<&str>,
        provider_uid: Option<&str>,
        provider_is_friend: bool,
        is_replay: bool,
    ) -> ShardResult {
        let package = self.resources.package.clone();
        let battle_id = training_battle_id(now, uid);
        let (outcome, mut prepared) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let mut prepared = player.player.fork();
            let outcome = dtnext_rules::battle::campaign_battle_start(
                &mut prepared,
                package.as_deref(),
                now,
                stage_id.unwrap_or(""),
                &dtnext_rules::BattleStartOptions {
                    use_practice_ticket,
                    assist_friend,
                    is_replay,
                    is_retro: false,
                },
                squad,
                &battle_id,
            )
            .map_err(ShardError::from)?;
            if outcome.result == 0 {
                if let Some(provider) =
                    provider_uid.filter(|value| !value.is_empty() && *value != uid)
                {
                    dtnext_rules::ext::ext_set(
                        &mut prepared,
                        &["battle", "pendingBattle", "providerUid"],
                        serde_json::json!(provider),
                    )
                    .map_err(ShardError::from)?;
                    dtnext_rules::ext::ext_set(
                        &mut prepared,
                        &["battle", "pendingBattle", "providerIsFriend"],
                        serde_json::json!(provider_is_friend),
                    )
                    .map_err(ShardError::from)?;
                }
            }
            (outcome, prepared)
        };
        if outcome.result == 0 {
            let campaign_kind =
                prepared.get_i64(&["dnExt", "battle", "pendingBattle", "campaignKind"]);
            let payload = serde_json::to_vec(&serde_json::json!({
                "stageId": &outcome.stage_id,
                "battleId": &outcome.battle_id,
                "isPractice": use_practice_ticket,
                "apCharged": outcome.ap_charged,
                "apFailReturn": outcome.ap_fail_return,
                "practiceCost": outcome.practice_cost,
                "loginTime": outcome.login_time,
                "squad": squad,
                "assistFriend": assist_friend,
                "providerUid": provider_uid,
                "providerIsFriend": provider_is_friend,
                "isReplay": is_replay,
                "campaignKind": campaign_kind,
            }))
            .map_err(|err| ShardError::internal(err.to_string()))?;
            self.store
                .as_mut()
                .ok_or_else(|| ShardError::unavailable("战斗持久化不可用"))?
                .append_checked(now, uid, OP_CAMPAIGN_V2_BATTLE_START, &payload)
                .map_err(anyhow_to_shard)?;
            let player = self.players.get_mut(uid).expect("prepared battle player");
            player.publish_state(prepared);
        }
        let part = self.tower_part(uid);
        tracing::info!(
            stage_id = stage_id.unwrap_or(""),
            result = outcome.result,
            "campaignV2 battleStart"
        );
        let battle_id = serde_json::to_vec(&outcome.battle_id).unwrap_or_default();
        Self::tower_bytes(response::campaign_v2_battle_start_body(
            outcome.result,
            &battle_id,
            outcome.ap_fail_return,
            outcome.is_ap_protect,
            outcome.in_ap_protect_period,
            outcome.notify_power_score_not_enough_if_failed,
            part.as_bytes(),
        ))
    }

    /// /campaignV2/battleFinish 将战果、勋章与模组进度合并提交。
    pub(super) fn campaign_v2_battle_finish(
        &mut self,
        uid: &str,
        now: i64,
        data: Option<&str>,
    ) -> ShardResult {
        let Some(data) = data.map(str::trim).filter(|value| !value.is_empty()) else {
            return self.campaign_v2_battle_finish_shell(uid, 1);
        };
        let store_available = self.store.is_some();
        self.commit_user_request_checked(uid, now, OP_CAMPAIGN_V2_BATTLE_FINISH, |player, package| {
            let state = &mut player.player;
            let pending = dtnext_rules::ext::ext_get(state, &["battle", "pendingBattle"]);
            let outcome = dtnext_rules::battle::campaign_battle_finish(state, package, now, data)?;
            social::record_battle_assist(state, package, uid, now, pending.as_ref(), &outcome)?;
            if outcome.applied && !store_available {
                return Err(ShardError::unavailable("战斗持久化不可用"));
            }
            let part = player.take_delta_part();
            let fields = FinishFields::encode(&outcome)?;
            let diamonds = if outcome.campaign_gained > 0 {
                serde_json::to_vec(&serde_json::json!([{
                    "id": "4003", "count": outcome.campaign_gained, "type": "DIAMOND_SHD"
                }]))
                .unwrap_or_default()
            } else {
                b"[]".to_vec()
            };
            tracing::info!(
                stage_id = outcome.stage_id.as_deref().unwrap_or(""),
                applied = outcome.applied,
                result = outcome.result,
                complete_state = outcome.complete_state,
                "campaignV2 battleFinish"
            );
            let push_message = Self::equipment_mission_push(&outcome.equip_missions);
            Self::tower_bytes(response::campaign_v2_battle_finish_body(
                outcome.result,
                outcome.ap_fail_return,
                &fields.exp_scale,
                &fields.gold_scale,
                &fields.rewards,
                &fields.first_rewards,
                &fields.unlock_stages,
                &fields.unusual_rewards,
                &fields.additional_rewards,
                &fields.furniture_rewards,
                b"[]",
                false,
                b"[]",
                b"[]",
                b"[]",
                &diamonds,
                outcome.campaign_fee_before,
                outcome.campaign_fee_after,
                push_message.as_deref(),
                part.as_bytes(),
            ))
        })
    }

    /// /campaignV2/battleFinish 的空壳响应（缺 data / 无凭证 / 重复结算）。
    fn campaign_v2_battle_finish_shell(&mut self, uid: &str, result: i64) -> ShardResult {
        let part = self.tower_part(uid);
        Self::tower_bytes(response::campaign_v2_battle_finish_body(
            result,
            0,
            b"0",
            b"0",
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            false,
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            0,
            0,
            None,
            part.as_bytes(),
        ))
    }

    /// /charBuild/addonStage/battleStart 提交开战凭证。
    pub(super) fn char_build_addon_battle_start(
        &mut self,
        uid: &str,
        now: i64,
        char_id: &str,
        stage_id: Option<&str>,
        squad: &serde_json::Value,
    ) -> ShardResult {
        let battle_id = training_battle_id(now, uid);
        self.commit_user_request_checked(uid, now, OP_CHAR_BUILD_ADDON_START, |player, package| {
            let mini = dtnext_rules::battle::paradox_battle_start(
                &mut player.player, package, now, char_id, stage_id, squad, &battle_id,
            )?;
            let outcome = &mini.outcome;
            let part = player.take_delta_part();
            let battle_id = serde_json::to_vec(&outcome.battle_id).unwrap_or_default();
            tracing::info!(
                stage_id = stage_id.unwrap_or(""),
                result = outcome.result,
                wrote = mini.wrote,
                "charBuild addonStage battleStart"
            );
            Self::tower_bytes(response::char_build_addon_battle_start_body(
                outcome.result,
                &battle_id,
                outcome.ap_fail_return,
                outcome.is_ap_protect,
                outcome.in_ap_protect_period,
                outcome.notify_power_score_not_enough_if_failed,
                part.as_bytes(),
            ))
        })
    }

    /// /charBuild/addonStage/battleFinish 将悖论模拟进度与奖励合并提交。
    pub(super) fn char_build_addon_battle_finish(
        &mut self,
        uid: &str,
        now: i64,
        data: Option<&str>,
    ) -> ShardResult {
        let Some(data) = data.map(str::trim).filter(|value| !value.is_empty()) else {
            return self.char_build_addon_battle_finish_shell(uid, 1);
        };
        self.commit_user_request_checked(uid, now, OP_CHAR_BUILD_ADDON_FINISH, |player, package| {
            let outcome = dtnext_rules::battle::paradox_battle_finish(
                &mut player.player, package, now, data,
            )?;
            let part = player.take_delta_part();
            let fields = FinishFields::encode(&outcome)?;
            tracing::info!(
                stage_id = outcome.stage_id.as_deref().unwrap_or(""),
                applied = outcome.applied,
                result = outcome.result,
                complete_state = outcome.complete_state,
                "charBuild addonStage battleFinish"
            );
            let push_message = Self::equipment_mission_push(&outcome.equip_missions);
            Self::tower_bytes(response::char_build_addon_battle_finish_body(
                outcome.result,
                outcome.ap_fail_return,
                &fields.exp_scale,
                &fields.gold_scale,
                &fields.rewards,
                &fields.first_rewards,
                &fields.unlock_stages,
                &fields.unusual_rewards,
                &fields.additional_rewards,
                &fields.furniture_rewards,
                b"[]",
                false,
                b"[]",
                push_message.as_deref(),
                part.as_bytes(),
            ))
        })
    }

    /// /charBuild/addonStage/battleFinish 的空壳响应（缺 data / 无凭证 / 重复结算）。
    fn char_build_addon_battle_finish_shell(&mut self, uid: &str, result: i64) -> ShardResult {
        let part = self.tower_part(uid);
        Self::tower_bytes(response::char_build_addon_battle_finish_body(
            result,
            0,
            b"0",
            b"0",
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            false,
            b"[]",
            None,
            part.as_bytes(),
        ))
    }

    /// /quest/getBattleReplay（只读，不写 WAL；缺省回空串）。
    pub(super) fn quest_get_battle_replay(&mut self, uid: &str, stage_id: &str) -> ShardResult {
        let replay = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::quest_get_battle_replay(&mut player.player, stage_id)
        };
        let part = self.tower_part(uid);
        let replay = serde_json::to_vec(&replay).unwrap_or_default();
        Self::tower_bytes(response::quest_get_battle_replay_body(
            &replay,
            part.as_bytes(),
        ))
    }

    /// /quest/saveBattleReplay（WAL op=198；未知 battleId → 400）。
    pub(super) fn quest_save_battle_replay(
        &mut self,
        uid: &str,
        now: i64,
        battle_id: &str,
        battle_replay: &str,
    ) -> ShardResult {
        self.commit_quest_request(uid, now, OP_QUEST_SAVE_REPLAY, |player, _| {
            let stage_id = dtnext_rules::quest_save_battle_replay(
                &mut player.player,
                battle_id,
                battle_replay,
            )
            .map_err(ShardError::from)?;
            if stage_id.is_none() {
                return Err(ShardError::from(dtnext_rules::RuleError::bad_request(
                    "无法保存回放：未找到战斗的关卡记录",
                )));
            }
            let part = player.take_delta_part();
            Self::tower_bytes(response::quest_save_battle_replay_body(part.as_bytes()))
        })
    }

    /// 模块 #25：/trainingGround/battleStart（WAL op=192；被拒不记）。
    pub(super) fn training_ground_battle_start(
        &mut self,
        uid: &str,
        now: i64,
        stage_id: Option<&str>,
    ) -> ShardResult {
        let tables = self.resources.training_ground.clone();
        let battle_id = training_battle_id(now, uid);
        let (started, prepared) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let mut prepared = player.player.fork();
            let started = dtnext_rules::training_ground_battle_start(
                &mut prepared,
                &tables,
                now,
                stage_id,
                &battle_id,
            )
            .map_err(ShardError::from)?;
            (started, prepared)
        };
        if started.result == 0 {
            let payload = serde_json::to_vec(&serde_json::json!({
                "stageId": stage_id.unwrap_or("").trim(),
                "battleId": &started.battle_id,
                "loginTime": started.login_time,
            }))
            .map_err(|err| ShardError::internal(err.to_string()))?;
            self.store
                .as_mut()
                .ok_or_else(|| ShardError::unavailable("战斗持久化不可用"))?
                .append_checked(now, uid, OP_TRAINING_GROUND_BATTLE_START, &payload)
                .map_err(anyhow_to_shard)?;
            let player = self.players.get_mut(uid).expect("prepared training player");
            player.player = prepared;
            player.invalidate_user_response();
        }
        let part = self.tower_part(uid);
        let battle_id = serde_json::to_vec(&started.battle_id).unwrap_or_default();
        Self::tower_bytes(response::training_ground_battle_start_body(
            started.result,
            &battle_id,
            0,
            0,
            false,
            false,
            part.as_bytes(),
        ))
    }

    /// 训练场结算：先验证及准备状态，WAL 追加成功后才发布进度和奖励。
    pub(super) fn training_ground_battle_finish(
        &mut self,
        uid: &str,
        now: i64,
        data: Option<&str>,
        is_cheat: Option<&str>,
    ) -> ShardResult {
        let tables = self.resources.training_ground.clone();
        let (outcome, prepared) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let mut prepared = player.player.fork();
            let outcome = dtnext_rules::training_ground_battle_finish(
                &mut prepared,
                &tables,
                data,
                is_cheat,
                now,
            )
            .map_err(ShardError::from)?;
            (outcome, prepared)
        };
        if outcome.applied {
            let items: Vec<serde_json::Value> =
                outcome.items.iter().map(|item| item.to_json()).collect();
            let payload = serde_json::to_vec(&serde_json::json!({
                "stageId": outcome.stage_id.clone().unwrap_or_default(),
                "first": outcome.first,
                "items": items,
            }))
            .map_err(|err| ShardError::internal(err.to_string()))?;
            self.store
                .as_mut()
                .ok_or_else(|| ShardError::unavailable("战斗持久化不可用"))?
                .append_checked(now, uid, OP_TRAINING_GROUND_BATTLE_FINISH, &payload)
                .map_err(anyhow_to_shard)?;
            let player = self.players.get_mut(uid).expect("prepared training player");
            player.player = prepared;
            player.invalidate_user_response();
        }
        let part = self.tower_part(uid);
        let items = Self::granted_items_json(&outcome.items)?;
        Self::tower_bytes(response::training_ground_battle_finish_body(
            outcome.result,
            &items,
            part.as_bytes(),
        ))
    }

}
