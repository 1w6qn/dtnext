use crate::player_ops::battle::NativeQuestAssist;
use super::*;

impl ShardWorker {
    /// /quest/battleStart 成功后提交开战凭证和已扣除的费用。
    pub(crate) fn quest_battle_start(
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
        native_assist: Option<&NativeQuestAssist>,
        is_replay: bool,
        is_retro: bool,
        six_star_tags: Option<&[String]>,
        act24_id: Option<&str>,
        auto_deploy: Option<dtnext_rules::battle::continuous::AutoDeploy>,
    ) -> ShardResult {
        let package = self.resources.package.clone();
        let battle_id = training_battle_id(now, uid);
        let stage = stage_id.unwrap_or("").trim();
        let start_ts = start_ts.filter(|ts| *ts > 0);
        let start_key = act24_id.is_none().then(|| {
            use dtnext_rules::battle::continuous::AutoDeploy;
            let key = serde_json::json!([
                start_ts,
                stage,
                use_practice_ticket,
                squad,
                assist_friend,
                provider_uid,
                is_replay,
                is_retro,
                six_star_tags,
            ]);
            // 代理首战丢包可重取原战斗号，模式或场数变化不能命中。续战另建凭证，不沿用首战回执。
            match auto_deploy {
                None => key,
                Some(AutoDeploy::Continuous(times)) => Value::Array(vec![key, "continuous".into(), times.into()]),
                Some(AutoDeploy::Multiple(times)) => Value::Array(vec![key, "multiple".into(), times.into()]),
            }
        });
        let stale_assist = native_assist.is_some_and(|assist| assist.stale);
        if act24_id.is_none() {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let login_time = dtnext_rules::login_time_of(&mut player.player);
            if let Some(pending) =
                dtnext_rules::ext::ext_get(&mut player.player, &["battle", "pendingBattle"]).filter(
                    |pending| {
                        pending["entry"].as_str() == Some("quest")
                            && pending.pointer("/act24side/activityId").is_none()
                            && pending["loginTime"].as_i64() == Some(login_time)
                    },
                )
            {
                let settled = pending["settled"].as_i64() == Some(1);
                let same_start = start_key
                    .as_ref()
                    .is_some_and(|key| pending.get("startKey") == Some(key))
                    && match pending["startAssistKey"].as_str() {
                        Some(key) => native_assist.is_some_and(|assist| assist.request_key == key),
                        // 无助战标识的回执仍须通过当前助战校验。
                        None => !stale_assist,
                    };
                if !settled && same_start {
                    let outcome: dtnext_rules::StandardBattleStartOutcome =
                        serde::Deserialize::deserialize(&pending["startOutcome"])
                            .map_err(|err| ShardError::internal(err.to_string()))?;
                    let delta = pending["startDelta"].as_str();
                    return self.quest_battle_start_receipt(uid, &outcome, false, delta);
                }
                if !stale_assist && (!settled || (same_start && start_ts.is_some())) {
                    let rejected = dtnext_rules::StandardBattleStartOutcome {
                        result: 1,
                        ..Default::default()
                    };
                    return self.quest_battle_start_receipt(uid, &rejected, false, None);
                }
            }
        }
        if stale_assist {
            return Err(RuleError::bad_request("助战栏位、关系或练度已变化，请刷新列表重新选择").into());
        }
        let (outcome, mut prepared) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            if let Some(build) = native_assist.and_then(|a| a.build.as_ref()) {
                if dtnext_rules::battle::squad_char_stats(&mut player.player, squad)
                    .iter().any(|(id,_,_)| *id == build.base) {
                    return Err(RuleError::bad_request("与本次编队干员重复，请重新选择助战").into());
                }
            }
            let mut prepared = player.player.fork();
            if let Some(id) = act24_id {
                let package = package
                    .as_deref()
                    .ok_or_else(|| ShardError::unavailable("狩猎活动内容包不可用"))?;
                dtnext_rules::act24side::check_battle_start(
                    &mut prepared,
                    package,
                    now,
                    id,
                    stage,
                    is_replay,
                )?;
            } else if dtnext_rules::act24side::is_stage(stage) {
                return Err(RuleError::bad_request("请使用狩猎活动战斗入口").into());
            }
            let options = dtnext_rules::BattleStartOptions {
                use_practice_ticket,
                assist_friend,
                is_replay,
                is_retro,
            };
            let outcome = if let Some(tags) = six_star_tags.filter(|tags| !tags.is_empty()) {
                if auto_deploy.is_some() || act24_id.is_some() {
                    dtnext_rules::StandardBattleStartOutcome { result: 1, ..Default::default() }
                } else {
                    dtnext_rules::battle::six_star_battle_start(
                        &mut prepared, package.as_deref(), now, stage, &options, squad, &battle_id, tags,
                    )?
                }
            } else if let Some(mode) = auto_deploy {
                dtnext_rules::battle::continuous::start(
                    &mut prepared,
                    package.as_deref(),
                    now,
                    stage,
                    &options,
                    squad,
                    &battle_id,
                    mode,
                )?
            } else {
                dtnext_rules::standard_battle_start(
                    &mut prepared,
                    package.as_deref(),
                    now,
                    stage,
                    &options,
                    squad,
                    &battle_id,
                )?
            };
            if outcome.result == 0 {
                if let (Some(id), Some(package)) = (act24_id, package.as_deref()) {
                    dtnext_rules::act24side::prepare_battle(
                        &mut prepared,
                        package,
                        id,
                        &outcome.stage_id,
                        is_replay,
                    )?;
                }
                dtnext_rules::ext::ext_set(
                    &mut prepared,
                    &["battle", "pendingBattle", "entry"],
                    serde_json::json!("quest"),
                )
                .map_err(ShardError::from)?;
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
                if let Some(tags) = six_star_tags {
                    dtnext_rules::ext::ext_set(
                        &mut prepared,
                        &["battle", "pendingBattle", "sixStarTags"],
                        serde_json::json!(tags),
                    )
                    .map_err(ShardError::from)?;
                }
            }
            (outcome, prepared)
        };
        let battle_id = serde_json::to_vec(&outcome.battle_id)?;
        let reply = if outcome.result == 0 {
            // 回执只写 dnExt，缓存和本次响应可以共用同一份客户端增量。
            let reply = if let Some(key) = start_key {
                let delta = prepared.take_delta_json();
                let part = delta.as_deref().and_then(player::delta_fields_from_envelope)
                    .unwrap_or(r#""modified":{},"deleted":{}"#);
                let reply = Self::start_reply(&outcome, &battle_id, act24_id.is_some(), part);
                for (name, value) in [
                    ("startKey", key),
                    ("startOutcome", serde_json::json!(&outcome)),
                    ("startDelta", delta.map_or(Value::Null, Value::String)),
                ] {
                    dtnext_rules::ext::ext_set(
                        &mut prepared,
                        &["battle", "pendingBattle", name],
                        value,
                    )?;
                }
                if let Some(assist) = native_assist {
                    if let Some(build) = &assist.build {
                        dtnext_rules::ext::ext_write(&mut prepared,
                            &["battle","pendingBattle","verifiedBorrow"], build)?;
                    }
                    dtnext_rules::ext::ext_set(
                        &mut prepared,
                        &["battle", "pendingBattle", "startAssistKey"],
                        serde_json::json!(&assist.request_key),
                    )?;
                }
                reply
            } else {
                Self::start_reply(&outcome, &battle_id, act24_id.is_some(), &prepared.take_delta_fields(&[]))
            };
            let operation = activity::start_operation(
                &outcome.stage_id,
                package.as_deref(),
                now,
                is_retro,
                auto_deploy.is_some(),
                act24_id.is_some(),
            );
            self.append_player_result(uid, now, operation, &mut prepared)?;
            let player = self.players.get_mut(uid).expect("prepared battle player");
            player.publish_state(prepared);
            reply
        } else {
            Self::start_reply(&outcome, &battle_id, act24_id.is_some(), &self.take_player_delta_part(uid)?)
        };
        tracing::info!(
            stage_id = stage,
            result = outcome.result,
            "quest battleStart"
        );
        Ok(reply)
    }

    fn quest_battle_start_receipt(
        &mut self,
        uid: &str,
        outcome: &dtnext_rules::StandardBattleStartOutcome,
        act24: bool,
        cached_delta: Option<&str>,
    ) -> ShardResult {
        let battle_id = serde_json::to_vec(&outcome.battle_id)?;
        let part = self.quest_reply_delta(uid, cached_delta)?;
        Ok(Self::start_reply(outcome, &battle_id, act24, &part))
    }

    fn start_reply(
        outcome: &dtnext_rules::StandardBattleStartOutcome,
        battle_id: &[u8],
        act24: bool,
        part: &str,
    ) -> ShardReply {
        if act24 {
            return ShardReply::plain(response::act24side_battle_start_body(
                outcome.result,
                battle_id,
                outcome.ap_fail_return,
                outcome.is_ap_protect != 0,
                outcome.in_ap_protect_period,
                outcome.notify_power_score_not_enough_if_failed,
                part.as_bytes(),
            ));
        }
        ShardReply::plain(response::quest_battle_start_body(
            outcome.result,
            battle_id,
            outcome.ap_fail_return,
            outcome.is_ap_protect,
            outcome.in_ap_protect_period,
            outcome.notify_power_score_not_enough_if_failed,
            part.as_bytes(),
        ))
    }
}
