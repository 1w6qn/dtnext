use super::PlayerWorker;
use crate::activities::{
    push,
    side_story::{act35side, act38side, act44side, act55side},
};
use crate::{ShardError, ShardReply, ShardResult};
use dtnext_contract::response;
use dtnext_data::Package;
use dtnext_rules::activity_checkin::CheckinAction;

impl PlayerWorker {
    pub(crate) fn reslock_response(
        &mut self,
        kind: dtnext_rules::ReslockKind,
        item_id: &str,
        inst_id: Option<&str>,
        count: i64,
        now: i64,
        package: Option<&Package>,
    ) -> ShardResult {
        let moved = dtnext_rules::apply_reslock(
            &mut self.player,
            package,
            kind,
            item_id,
            inst_id,
            count,
            now,
        )?;
        tracing::info!(op = kind.wire(), item_id, count = moved, "reslock");
        Ok(self.delta_reply(match kind {
            dtnext_rules::ReslockKind::LockInventory => response::reslock_lock_inventory_body,
            dtnext_rules::ReslockKind::UnlockInventory => response::reslock_unlock_inventory_body,
            dtnext_rules::ReslockKind::LockConsumable => response::reslock_lock_consumable_body,
            dtnext_rules::ReslockKind::UnlockConsumable => response::reslock_unlock_consumable_body,
        }))
    }

    pub(crate) fn medal_reward_response(
        &mut self,
        now: i64,
        medal_id: &str,
        group: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法校验勋章"))?;
        let outcome =
            dtnext_rules::medal::reward_medal_v2(&mut self.player, package, now, medal_id, group)?;
        tracing::info!(
            medal_id,
            items = outcome.items.len(),
            finished = outcome.finished,
            "rewardMedal"
        );
        self.json_delta_reply(&outcome.items, response::medal_reward_medal_body)
    }

    pub(crate) fn medal_set_custom_data_response(
        &mut self,
        index: Option<&str>,
        data: &serde_json::Value,
    ) -> ShardResult {
        let changed = dtnext_rules::medal::set_custom_data_v2(&mut self.player, index, data)?;
        tracing::info!(changed, "setMedalCustomData");
        Ok(self.delta_reply(response::medal_set_custom_data_body))
    }

    pub(crate) fn check_in_response(&mut self, now: i64, package: Option<&Package>) -> ShardResult {
        let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法结算签到"))?;
        let outcome = dtnext_rules::check_in(&mut self.player, package, now)?;
        tracing::info!(
            sign_in = outcome.sign_in.len(),
            subscription = outcome.subscription.len(),
            changed = outcome.changed,
            "checkIn"
        );
        // 勋章 TotalCheckinCount 只统计签到成功次数，订阅奖励不计入。
        if !outcome.sign_in.is_empty() {
            dtnext_rules::record_checkin(&mut self.player);
            dtnext_rules::medal_progress::settle_counter_medals(
                &mut self.player,
                package,
                now,
                "TotalCheckinCount",
            )?;
        }
        let sign_in = serde_json::to_vec(&outcome.sign_in)?;
        let subscription = serde_json::to_vec(&outcome.subscription)?;
        let part = self.take_delta_part();
        Ok(ShardReply::plain(response::user_check_in_body(
            &sign_in,
            &subscription,
            part.as_bytes(),
        )))
    }

    pub(crate) fn chain_login_reward_response(
        &mut self,
        now: i64,
        index: i64,
        package: Option<&Package>,
    ) -> ShardResult {
        let package = package
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理开服签到请求"))?;
        let reward = dtnext_rules::chain_login_reward(&mut self.player, package, now, index)?;
        tracing::info!(index, claimed = reward.is_some(), "getChainLogInReward");
        self.json_delta_reply(&reward, response::activity_get_chain_log_in_reward_body)
    }

    pub(crate) fn chain_login_final_rewards_response(
        &mut self,
        now: i64,
        package: Option<&Package>,
    ) -> ShardResult {
        let package = package
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理开服签到请求"))?;
        let rewards = dtnext_rules::chain_login_final_rewards(&mut self.player, package, now)?;
        tracing::info!(items = rewards.len(), "getChainLogInFinalRewards");
        self.json_delta_reply(&rewards, response::activity_get_chain_log_in_final_rewards_body)
    }

    pub(crate) fn open_server_checkin_reward_response(
        &mut self,
        now: i64,
        index: i64,
        package: Option<&Package>,
    ) -> ShardResult {
        let package = package
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理开服签到请求"))?;
        let reward = dtnext_rules::open_server_checkin_reward(&mut self.player, package, now, index)?;
        tracing::info!(
            index,
            claimed = reward.is_some(),
            "getOpenServerCheckInReward"
        );
        self.json_delta_reply(&reward, response::activity_get_open_server_check_in_reward_body)
    }

    pub(crate) fn activity_checkin_response(
        &mut self,
        now: i64,
        action: &CheckinAction,
        package: Option<&Package>,
        switch_releases: Option<&std::collections::BTreeMap<String, i64>>,
        totals: Option<&std::collections::BTreeMap<String, i64>>,
        seed: u64,
    ) -> ShardResult {
        let package = package.ok_or_else(|| {
            ShardError::internal("内容包未加载，无法处理活动登录或签到请求")
        })?;
        let fields = dtnext_rules::activity_checkin::claim(
            &mut self.player,
            package,
            now,
            action,
            switch_releases,
            totals,
            seed,
        )?;
        // 首次响应丢失后重试，仍重送该活动的状态和余额。
        let forced: &[&[&str]] = match action {
            CheckinAction::PrayReward { activity_id: Some(id), .. } =>
                &[&["activity", "PRAY_ONLY", id], &["status", "diamondShard"]],
            CheckinAction::GridGacha { activity_id: Some(id) } =>
                &[&["activity", "GRID_GACHA", id], &["status", "diamondShard"]],
            CheckinAction::GridGachaV2 { activity_id: Some(id) } =>
                &[&["activity", "GRID_GACHA_V2", id], &["status", "diamondShard"]],
            CheckinAction::FloatParade { activity_id, .. } =>
                &[&["activity", "FLOAT_PARADE", activity_id], &["status", "diamondShard"]],
            CheckinAction::FlipRaffle { activity_id: Some(id), .. }
            | CheckinAction::FlipGrandReward { activity_id: Some(id) } =>
                &[&["activity", "FLIP_ONLY", id]],
            CheckinAction::SwitchReward { activity_id: Some(id), .. } =>
                &[&["activity", "SWITCH_ONLY", id]],
            CheckinAction::Year5Reward { activity_id, .. } => &[
                &["activity", "YEAR_5_GENERAL", activity_id],
                &["consumable", "ap_supply_lt_010"],
                &["consumable", "randomMaterial_10"],
            ],
            _ => &[],
        };
        if matches!(action, CheckinAction::FloatParade { .. }) {
            let part = self.take_delta_part_with_forced(forced);
            let awards = serde_json::to_vec(&fields["awards"])?;
            let zone_awards = serde_json::to_vec(&fields["zoneAwards"])?;
            return Ok(ShardReply::plain(response::activity_float_parade_raffle_body(
                &awards,
                &zone_awards,
                part.as_bytes(),
            )));
        }
        ShardReply::json_with_delta(&fields, &mut self.player, forced, "活动签到规则返回了非对象响应")
    }

    pub(crate) fn long_term_check_in_reward_response(
        &mut self,
        now: i64,
        group_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法处理累计签到领奖"))?;
        let items =
            dtnext_rules::long_term_check_in_reward(&mut self.player, package, now, group_id)?;
        tracing::info!(group_id, rewards = items.len(), "recvLongTermCheckInReward");
        self.json_delta_reply(&items, response::user_recv_long_term_check_in_reward_body)
    }

    pub(crate) fn team_collection_reward_response(
        &mut self,
        now: i64,
        reward_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法校验团队收集奖励"))?;
        let items = dtnext_rules::team_collection_reward(&mut self.player, package, now, reward_id)?;
        tracing::info!(
            reward_id,
            items = items.len(),
            "receiveTeamCollectionReward"
        );
        self.json_delta_reply(&items, response::user_receive_team_collection_reward_body)
    }

    pub(crate) fn story_review_mark_acce_known_response(&mut self) -> ShardResult {
        let changed = dtnext_rules::mark_story_acce_known(&mut self.player)?;
        tracing::info!(changed, "markStoryAcceKnown");
        Ok(self.delta_reply(response::storyreview_mark_acce_known_body))
    }

    pub(crate) fn story_review_read_response(
        &mut self,
        now: i64,
        story_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let read_count = dtnext_rules::read_story(&mut self.player, package, now, story_id)?;
        tracing::info!(story_id, read_count, "readStory");
        let part = self.take_delta_part();
        Ok(ShardReply::plain(response::storyreview_read_story_body(
            read_count.unwrap_or(0),
            part.as_bytes(),
        )))
    }

    pub(crate) fn story_review_unlock_response(
        &mut self,
        now: i64,
        story_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let unlock_ts = dtnext_rules::unlock_story_by_coin(&mut self.player, package, now, story_id)?;
        tracing::info!(story_id, unlock_ts, "unlockStoryByCoin");
        let part = self.take_delta_part();
        Ok(ShardReply::plain(response::storyreview_unlock_story_by_coin_body(
            unlock_ts.unwrap_or(0),
            part.as_bytes(),
        )))
    }

    pub(crate) fn story_review_reward_group_response(
        &mut self,
        now: i64,
        group_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let items = dtnext_rules::reward_group(&mut self.player, package, now, group_id)?;
        tracing::info!(group_id, items = items.len(), "rewardGroup");
        self.json_delta_reply(&items, response::storyreview_reward_group_body)
    }

    pub(crate) fn story_review_trail_reward_response(
        &mut self,
        now: i64,
        group_id: &str,
        reward_ids: &[String],
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = dtnext_rules::trail_reward(&mut self.player, package, now, group_id, reward_ids)?;
        tracing::info!(group_id, items = outcome.items.len(), "trailReward");
        self.trail_reward_reply(&outcome.items, outcome.push_messages, response::storyreview_trail_reward_body)
    }

    pub(crate) fn trail_reward_reply(
        &mut self,
        items: &[impl serde::Serialize],
        messages: Vec<serde_json::Value>,
        encode: fn(&[u8], Option<&[u8]>, &[u8]) -> Vec<u8>,
    ) -> ShardResult {
        let items = serde_json::to_vec(items)?;
        let push = push::append_encoded(None, messages)?;
        Ok(ShardReply::plain(encode(&items, push.as_deref(), self.take_delta_part().as_bytes())))
    }

    pub(crate) fn finish_story_response(
        &mut self,
        now: i64,
        story_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let items = dtnext_rules::finish_story(&mut self.player, package, now, story_id)?;
        tracing::info!(story_id, items = items.len(), "finishStory");
        self.json_delta_reply(&items, response::story_finish_story_body)
    }

    pub(crate) fn sp_char_mission_reward_response(
        &mut self,
        now: i64,
        char_id: &str,
        mission_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let package = package
            .ok_or_else(|| ShardError::internal("内容包未加载，无法领取异格干员任务奖励"))?;
        let outcome = dtnext_rules::get_sp_char_mission_reward(
            &mut self.player,
            package,
            now,
            char_id,
            mission_id,
        )?;
        tracing::info!(
            char_id,
            mission_id,
            items = outcome.items.len(),
            changed = outcome.changed,
            "getSpCharMissionReward"
        );
        self.json_delta_reply(&outcome.items, response::char_build_get_sp_char_mission_reward_body)
    }

    pub(crate) fn addon_story_unlock_response(
        &mut self,
        now: i64,
        char_id: &str,
        story_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法解锁密录"))?;
        let medals =
            dtnext_rules::addon_story_unlock(&mut self.player, package, now, char_id, story_id)?;
        tracing::info!(char_id, story_id, medals = ?medals, "addonStoryUnlock");
        let push = if medals.is_empty() {
            b"[]".to_vec()
        } else {
            serde_json::to_vec(
                &serde_json::json!([{ "path": "medalFinish", "payload": { "idList": medals } }]),
            )?
        };
        let part = self.take_delta_part();
        Ok(ShardReply::plain(response::char_build_addon_story_unlock_body(
            b"null",
            &push,
            part.as_bytes(),
        )))
    }

    pub(crate) fn squad_formation_response(
        &mut self,
        squad_id: i64,
        slots: &serde_json::Value,
    ) -> ShardResult {
        let changed =
            dtnext_rules::squad_formation(&mut self.player, self.package.as_deref(), squad_id, slots)?;
        tracing::info!(squad_id, changed, "squadFormation");
        Ok(self.delta_reply(response::quest_squad_formation_body))
    }

    pub(crate) fn change_squad_name_response(&mut self, squad_id: i64, name: &str) -> ShardResult {
        let changed =
            dtnext_rules::change_squad_name(&mut self.player, self.package.as_deref(), squad_id, name)?;
        tracing::info!(squad_id, changed, "changeSquadName");
        let part = self.take_delta_part();
        Ok(ShardReply::plain(response::quest_change_squad_name_body(
            b"0",
            part.as_bytes(),
        )))
    }

    pub(crate) fn unlock_hide_stage_response(
        &mut self,
        stage_id: &str,
        package: Option<&Package>,
        now: i64,
    ) -> ShardResult {
        let changed = dtnext_rules::unlock_hide_stage(&mut self.player, package, now, stage_id)?;
        tracing::info!(stage_id, changed, "unlockHideStage");
        Ok(self.delta_reply(response::quest_unlock_hide_stage_body))
    }

    pub(crate) fn edit_stage_six_star_tag_response(
        &mut self,
        stage_id: &str,
        selected: &[String],
        package: Option<&Package>,
    ) -> ShardResult {
        let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法校验六星关卡"))?;
        dtnext_rules::edit_stage_six_star_tag(&mut self.player, package, stage_id, selected)?;
        tracing::info!(stage_id, runes = selected.len(), "editStageSixStarTag");
        Ok(self.delta_reply(response::quest_edit_stage_six_star_tag_body))
    }

    pub(crate) fn confirm_six_star_reward_response(
        &mut self,
        now: i64,
        group_id: &str,
        reward_ids: &[String],
        package: Option<&Package>,
    ) -> ShardResult {
        let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法处理六星里程碑"))?;
        let items = dtnext_rules::confirm_six_star_reward(
            &mut self.player,
            package,
            now,
            group_id,
            reward_ids,
        )?;
        tracing::info!(group_id, rewards = items.len(), "confirmSixStarReward");
        self.json_delta_reply(&items, response::quest_confirm_six_star_reward_body)
    }

    pub(crate) fn finish_story_stage_response(
        &mut self,
        now: i64,
        stage_id: &str,
        package: Option<&Package>,
    ) -> Result<(ShardReply, Option<&'static str>), ShardError> {
        let notices = dtnext_rules::system_push::RequestNotices::capture(&mut self.player);
        let outcome = dtnext_rules::finish_story_stage(&mut self.player, package, now, stage_id)?;
        let counter = match package {
            Some(package) if outcome.changed => {
                dtnext_rules::activity_checkin::all_player::record_stage_clear(
                    &mut self.player,
                    package,
                    now,
                    stage_id,
                    false,
                )?
            }
            _ => None,
        };
        tracing::info!(
            stage_id,
            result = outcome.result,
            rewards = outcome.rewards.len(),
            changed = outcome.changed,
            "finishStoryStage"
        );
        let rewards = serde_json::to_vec(&outcome.rewards)?;
        let push = act35side::with_unlock_push(None, outcome.carving_unlock.as_deref())?;
        let push = act55side::with_unlock_push(push, &outcome.newspaper_unlocks)?;
        let volcano_unlocks = match package {
            Some(package) if outcome.changed
                && (dtnext_rules::act27side::stage_belongs(stage_id)
                    || stage_id == dtnext_rules::act27side::MAIN_ENTRY) =>
            {
                dtnext_rules::act27side::refresh(&mut self.player, package, now, Some(stage_id))?
            }
            _ => Vec::new(),
        };
        let push = push::append_encoded(push, volcano_unlocks)?;
        let push = act38side::with_unlock_push(push, &outcome.firework_unlocks)?;
        let push = act44side::with_unlock_push(push, outcome.informant_unlock.as_deref())?;
        let push = push::append_encoded(
            push,
            outcome.activity_push.into_iter().chain(notices.take(&mut self.player)?),
        )?;
        let part = self.take_delta_part();
        Ok((
            ShardReply::plain(response::quest_finish_story_stage_body(
                &rewards,
                push.as_deref(),
                part.as_bytes(),
            )),
            counter,
        ))
    }

    pub(crate) fn get_mainline_cache_response(
        &mut self,
        now: i64,
        package: Option<&Package>,
    ) -> ShardResult {
        let items = dtnext_rules::mainline_cache(&mut self.player, package, now)?;
        tracing::info!(items = items.len(), "getMainlineCache");
        self.json_delta_reply(&items, response::quest_get_mainline_cache_body)
    }

    pub(crate) fn get_cow_level_reward_response(
        &mut self,
        now: i64,
        stage_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let rewards = dtnext_rules::cow_level_reward(&mut self.player, package, now, stage_id)?;
        tracing::info!(stage_id, rewards = rewards.len(), "getCowLevelReward");
        self.json_delta_reply(&rewards, response::quest_get_cow_level_reward_body)
    }

    pub(crate) fn get_mainline_record_rewards_response(
        &mut self,
        now: i64,
        stage_ids: &[String],
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome =
            dtnext_rules::mainline_record_rewards(&mut self.player, package, now, stage_ids)?;
        tracing::info!(items = outcome.items.len(), "getMainlineRecordRewards");
        self.json_delta_reply(&outcome.reward_items, response::quest_get_mainline_record_rewards_body)
    }
}
