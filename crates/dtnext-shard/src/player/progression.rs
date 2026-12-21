use super::PlayerWorker;
use crate::activities::push;
use crate::{ShardError, ShardReply, ShardResult};
use dtnext_contract::response;
use dtnext_data::Package;
use dtnext_rules::activity_checkin::CheckinAction;

impl PlayerWorker {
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

    pub(crate) fn trail_reward_reply(
        &mut self,
        items: &[impl serde::Serialize],
        messages: Vec<serde_json::Value>,
        encode: fn(&[u8], Option<&[u8]>, &[u8]) -> Vec<u8>,
    ) -> ShardResult {
        let items = serde_json::to_vec(items)?;
        let push = push::encode(messages)?;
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
        let volcano_unlocks = match package {
            Some(package) if outcome.changed
                && (dtnext_rules::act27side::stage_belongs(stage_id)
                    || stage_id == dtnext_rules::act27side::MAIN_ENTRY) =>
            {
                dtnext_rules::act27side::refresh(&mut self.player, package, now, Some(stage_id))?
            }
            _ => Vec::new(),
        };
        let mut messages = Vec::new();
        push::append_stage_unlocks(
            &mut messages,
            outcome.carving_unlock.as_deref(),
            &outcome.newspaper_unlocks,
            volcano_unlocks,
            &outcome.firework_unlocks,
            outcome.informant_unlock.as_deref(),
        );
        messages.extend(outcome.activity_push);
        messages.extend(notices.take(&mut self.player)?);
        let push = push::encode(messages)?;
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
}
