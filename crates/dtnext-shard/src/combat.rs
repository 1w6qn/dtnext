use super::*;
use crate::activities::push;
use crate::commit::ReplyNotices;
use crate::timeline::Battle as BattleTrace;

mod reply;
pub(super) use reply::FinishFields;

fn save_campaign_receipt(
    state: &mut PlayerState,
    name: &str,
    key: serde_json::Value,
    body: &[u8],
) -> ShardResult<()> {
    let body = std::str::from_utf8(body).map_err(|error| ShardError::internal(error.to_string()))?;
    let receipt = serde_json::json!({"key": key, "body": body});
    dtnext_rules::ext::ext_set(state, &["battle", "pendingBattle", name], receipt)?;
    Ok(())
}

impl ShardWorker {
    /// 拒绝开战或重复结算时丢弃规则改动，仍交付并消费此前待发的 delta。
    fn commit_battle_attempt<T>(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        attempt: impl FnOnce(&mut PlayerState, Option<&Package>) -> ShardResult<(bool, T)>,
        trace: impl FnOnce(&T) -> Box<BattleTrace>,
        encode: impl FnOnce(T, &[u8]) -> ShardResult<Vec<u8>>,
    ) -> ShardResult {
        self.commit_reply(uid, now, operation, ReplyNotices::None, |player, package| {
            let mut prepared = player.player.fork();
            let (applied, outcome) = attempt(&mut prepared, package)?;
            if applied {
                player.player = prepared;
            }
            let trace = applied.then(|| trace(&outcome));
            let body = encode(outcome, player.take_delta_part().as_bytes())?;
            Ok((ShardReply::plain(body), trace))
        })
    }

    pub(super) fn campaign_v2_battle_start(
        &mut self,
        uid: &str,
        now: i64,
        stage_id: Option<&str>,
        start_ts: Option<i64>,
        use_practice_ticket: bool,
        squad: &serde_json::Value,
        assist_friend: Option<&str>,
        provider_uid: Option<&str>,
        provider_is_friend: bool,
        is_replay: bool,
    ) -> ShardResult {
        let start_ts = start_ts.filter(|ts| *ts > 0);
        let key = serde_json::json!([
            start_ts, stage_id, use_practice_ticket, squad, assist_friend, provider_uid, is_replay
        ]);
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let login = dtnext_rules::login_time_of(&mut player.player);
        if let Some(mut pending) = dtnext_rules::ext::ext_get(&mut player.player, &["battle", "pendingBattle"])
            .filter(|pending| pending["loginTime"].as_i64() == Some(login) && pending["campaignStart"].is_object())
        {
            let settled = pending["settled"].as_i64() == Some(1);
            let same = pending["campaignStart"]["key"] == key;
            if same && !settled {
                return quest_battle::battle_receipt(player, pending["campaignStart"].take());
            }
            // 无时间戳的请求只能在未结算时去重，结算后新一局可以沿用原编队。
            if !settled || (same && start_ts.is_some()) {
                return Ok(ShardReply::plain(response::campaign_v2_battle_start_body(
                    1, br#""""#, 0, 0, false, false, player.take_delta_part().as_bytes(),
                )));
            }
        }
        let battle_id = training_battle_id(now, uid);
        self.commit_reply(uid, now, OP_CAMPAIGN_V2_BATTLE_START, ReplyNotices::None, |player, package| {
            let prepared = &mut player.player;
            let outcome = dtnext_rules::battle::campaign_battle_start(
                prepared,
                package,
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
            )?;
            if outcome.result == 0 {
                if let Some(provider) =
                    provider_uid.filter(|value| !value.is_empty() && *value != uid)
                {
                    dtnext_rules::ext::ext_set(
                        prepared,
                        &["battle", "pendingBattle", "providerUid"],
                        serde_json::json!(provider),
                    )?;
                    dtnext_rules::ext::ext_set(
                        prepared,
                        &["battle", "pendingBattle", "providerIsFriend"],
                        serde_json::json!(provider_is_friend),
                    )?;
                }
            }
            tracing::info!(?stage_id, result = outcome.result, "campaignV2 battleStart");
            let body = response::campaign_v2_battle_start_body(
                outcome.result, &serde_json::to_vec(&outcome.battle_id)?, outcome.ap_fail_return, outcome.is_ap_protect,
                outcome.in_ap_protect_period, outcome.notify_power_score_not_enough_if_failed,
                player.take_delta_part().as_bytes(),
            );
            if outcome.result == 0 {
                save_campaign_receipt(&mut player.player, "campaignStart", key, &body)?;
            }
            let trace = (outcome.result == 0).then(|| BattleTrace::start(&outcome, None));
            Ok((ShardReply::plain(body), trace))
        })
    }

    pub(super) fn campaign_v2_battle_finish(
        &mut self,
        uid: &str,
        now: i64,
        data: Option<&str>,
    ) -> ShardResult {
        let Some(data) = data.map(str::trim).filter(|value| !value.is_empty()) else {
            let delta = self.take_player_delta_part(uid)?;
            return Ok(ShardReply::plain(FinishFields::rejected().campaign_body(
                b"[]", 0, 0, None, delta.as_bytes(),
            )));
        };
        use sha2::{Digest, Sha256};
        let key = format!("{:x}", Sha256::digest(data.as_bytes()));
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        if let Some(receipt) = dtnext_rules::ext::ext_get(
            &mut player.player, &["battle", "pendingBattle", "campaignFinish"],
        ).filter(|receipt| receipt["key"].as_str() == Some(key.as_str())) {
            return quest_battle::battle_receipt(player, receipt);
        }
        let store_available = self.store.is_some();
        self.commit_reply(uid, now, OP_CAMPAIGN_V2_BATTLE_FINISH, ReplyNotices::EventsAndRewards, |player, package| {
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
                    "id": dtnext_rules::battle::CAMPAIGN_DIAMOND_ID,
                    "count": outcome.campaign_gained,
                    "type": dtnext_rules::battle::CAMPAIGN_DIAMOND_TYPE,
                }]))?
            } else {
                b"[]".to_vec()
            };
            tracing::info!(
                stage_id = ?outcome.stage_id,
                applied = outcome.applied,
                result = outcome.result,
                complete_state = outcome.complete_state,
                "campaignV2 battleFinish"
            );
            let push_message = push::encode(push::equipment_mission(&outcome.equip_missions))?;
            let body = fields.campaign_body(
                &diamonds, outcome.campaign_fee_before, outcome.campaign_fee_after,
                push_message.as_deref(), part.as_bytes(),
            );
            if outcome.applied {
                save_campaign_receipt(&mut player.player, "campaignFinish", key.into(), &body)?;
            }
            let trace = outcome.applied.then(|| BattleTrace::finish(&outcome));
            Ok((ShardReply::plain(body), trace))
        })
    }

    pub(super) fn char_build_addon_battle_start(
        &mut self,
        uid: &str,
        now: i64,
        char_id: &str,
        stage_id: &str,
        squad: &serde_json::Value,
    ) -> ShardResult {
        let battle_id = training_battle_id(now, uid);
        self.commit_reply(uid, now, OP_CHAR_BUILD_ADDON_START, ReplyNotices::None, |player, package| {
            let outcome = dtnext_rules::battle::paradox_battle_start(
                &mut player.player, package, now, char_id, stage_id, squad, &battle_id,
            )?;
            let part = player.take_delta_part();
            let battle_id = serde_json::to_vec(&outcome.battle_id)?;
            tracing::info!(
                stage_id,
                result = outcome.result,
                "charBuild addonStage battleStart"
            );
            let body = response::char_build_addon_battle_start_body(
                outcome.result,
                &battle_id,
                outcome.ap_fail_return,
                outcome.is_ap_protect,
                outcome.in_ap_protect_period,
                outcome.notify_power_score_not_enough_if_failed,
                part.as_bytes(),
            );
            let trace = (outcome.result == 0).then(|| BattleTrace::start(&outcome, None));
            Ok((ShardReply::plain(body), trace))
        })
    }

    pub(super) fn char_build_addon_battle_finish(
        &mut self,
        uid: &str,
        now: i64,
        data: Option<&str>,
    ) -> ShardResult {
        let Some(data) = data.map(str::trim).filter(|value| !value.is_empty()) else {
            let delta = self.take_player_delta_part(uid)?;
            return Ok(ShardReply::plain(FinishFields::rejected().paradox_body(
                None, delta.as_bytes(),
            )));
        };
        self.commit_reply(uid, now, OP_CHAR_BUILD_ADDON_FINISH, ReplyNotices::EventsAndRewards, |player, package| {
            let outcome = dtnext_rules::battle::paradox_battle_finish(
                &mut player.player, package, now, data,
            )?;
            let part = player.take_delta_part();
            let fields = FinishFields::encode(&outcome)?;
            tracing::info!(
                stage_id = ?outcome.stage_id,
                applied = outcome.applied,
                result = outcome.result,
                complete_state = outcome.complete_state,
                "charBuild addonStage battleFinish"
            );
            let push_message = push::encode(push::equipment_mission(&outcome.equip_missions))?;
            let body = fields.paradox_body(push_message.as_deref(), part.as_bytes());
            let trace = outcome.applied.then(|| BattleTrace::finish(&outcome));
            Ok((ShardReply::plain(body), trace))
        })
    }

    pub(super) fn quest_get_battle_replay(&mut self, uid: &str, stage_id: &str) -> ShardResult {
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let replay = dtnext_rules::quest_get_battle_replay(&mut player.player, stage_id);
        player.json_delta_reply(&replay, response::quest_get_battle_replay_body)
    }

    pub(super) fn quest_save_battle_replay(
        &mut self,
        uid: &str,
        now: i64,
        battle_id: &str,
        battle_replay: &str,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_QUEST_SAVE_REPLAY, |player, _| {
            dtnext_rules::quest_save_battle_replay(&mut player.player, battle_id, battle_replay)?
                .ok_or_else(|| RuleError::bad_request("无法保存回放：未找到战斗的关卡记录"))?;
            Ok(player.delta_reply(response::quest_save_battle_replay_body))
        })
    }

    pub(super) fn training_ground_battle_start(
        &mut self,
        uid: &str,
        now: i64,
        stage_id: Option<&str>,
    ) -> ShardResult {
        let tables = self.resources.training_ground.clone();
        let battle_id = training_battle_id(now, uid);
        self.commit_battle_attempt(uid, now, OP_TRAINING_GROUND_BATTLE_START, |prepared, _| {
            let started = dtnext_rules::training_ground_battle_start(
                prepared,
                &tables,
                now,
                stage_id,
                &battle_id,
            )?;
            Ok((started.result == 0, started))
        }, |_| BattleTrace::training_start(stage_id), |started, delta| {
            let battle_id = serde_json::to_vec(&started.battle_id)?;
            Ok(response::training_ground_battle_start_body(
                started.result, &battle_id, 0, 0, false, false, delta,
            ))
        })
    }

    pub(super) fn training_ground_battle_finish(
        &mut self,
        uid: &str,
        now: i64,
        data: Option<&str>,
        is_cheat: Option<&str>,
    ) -> ShardResult {
        let tables = self.resources.training_ground.clone();
        self.commit_battle_attempt(uid, now, OP_TRAINING_GROUND_BATTLE_FINISH, |prepared, _| {
            let outcome = dtnext_rules::training_ground_battle_finish(
                prepared,
                &tables,
                data,
                is_cheat,
                now,
            )?;
            Ok((outcome.applied, outcome))
        }, BattleTrace::training_finish, |outcome, delta| {
            let items = serde_json::to_vec(&outcome.items)?;
            Ok(response::training_ground_battle_finish_body(outcome.result, &items, delta))
        })
    }
}
