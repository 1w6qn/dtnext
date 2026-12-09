use super::*;
use super::battle_support::{resolve_battle_assist, start_battle_assist};

pub(super) async fn dispatch(ctx: PostContext<'_>) -> Result<Response<Full<Bytes>>, Infallible> {
    let PostContext {
        handler,
        clock,
        state,
        uid,
        body,
        endpoint,
        ..
    } = ctx;
    match handler {
        Handler::QuestBattleStart | Handler::Act25sideBattleStart => {
            let Some(req) = dtnext_contract::request::DefaultStartBattleRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            if handler == Handler::Act25sideBattleStart
                && !req.stage_id.as_deref().is_some_and(|stage| stage.starts_with("act25side_"))
            {
                return Ok(bad_request());
            }
            use dtnext_rules::battle::continuous::{AutoDeploy, MAX_ROUNDS};
            let read_times = |value: &serde_json::Value| {
                value.get("battleTimes").and_then(serde_json::Value::as_i64)
                    .filter(|times| (2..=MAX_ROUNDS).contains(times))
            };
            let auto_deploy = match (req.battle_type.unwrap_or(0), &req.continuous, &req.multiple) {
                (0, serde_json::Value::Null, serde_json::Value::Null) => None,
                (1, value, serde_json::Value::Null)
                | (1, serde_json::Value::Null, value) => {
                    let Some(times) = read_times(value) else { return Ok(bad_request()); };
                    Some(AutoDeploy::Continuous(times))
                }
                (2, serde_json::Value::Null, value) => {
                    let Some(times) = read_times(value) else { return Ok(bad_request()); };
                    Some(AutoDeploy::Multiple(times))
                }
                _ => return Ok(bad_request()),
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let assist = match resolve_battle_assist(&state, &uid, &req.assist_friend).await {
                Ok(assist) => assist,
                Err(response) => return Ok(response),
            };
            let is_replay = req.is_replay.unwrap_or(false);
            let six_star_tags = req
                .extra
                .get("sixStar")
                .and_then(|value| value.get("tags"))
                .and_then(serde_json::Value::as_array)
                .map(|tags| {
                    tags.iter()
                        .filter_map(serde_json::Value::as_str)
                        .map(str::to_string)
                        .collect::<Vec<_>>()
                });
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::QuestBattleStart {
                uid: uid_for_shard,
                now,
                stage_id: req.stage_id,
                start_ts: req.start_ts,
                use_practice_ticket: req.use_practice_ticket.unwrap_or(false),
                squad: req.squad,
                assist_friend: assist.assist_friend,
                provider_uid: assist.provider_uid,
                provider_is_friend: assist.provider_is_friend,
                native_assist: assist.native_assist,
                is_replay,
                is_retro: req.is_retro.unwrap_or(false),
                six_star_tags,
                auto_deploy,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestBattleContinue => {
            let Some(req) = dtnext_contract::request::QuestBattleContinueRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::QuestBattleContinue {
                uid: uid_for_shard,
                now,
                data: req.data,
                battle_data: (!req.battle_data.is_null()).then_some(req.battle_data),
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestBattleFinish | Handler::Act25sideBattleFinish => {
            let Some(req) = dtnext_contract::request::DefaultFinishBattleRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::QuestBattleFinish {
                uid: uid_for_shard,
                now,
                data: req.data,
                battle_data: (!req.battle_data.is_null()).then_some(req.battle_data),
                lone_trail_entry: handler == Handler::Act25sideBattleFinish,
                reply,
            })
            .await;
            if matches!(&out, Some(Ok(_)))
                && social::social_drain(&state, &uid, now)
                    .await
                    .is_err()
            {
                tracing::warn!(uid, "quest assist credit delivery deferred");
            }
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CharBuildAddonBattleStart => {
            let Some(req) =
                dtnext_contract::request::AddonStageBattleStartRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::CharBuildAddonBattleStart {
                    uid: uid_for_shard,
                    now,
                    char_id: req.char_id,
                    stage_id: Some(req.stage_id),
                    squad: req.squad,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CharBuildAddonBattleFinish => {
            let Some(req) =
                dtnext_contract::request::AddonStageBattleFinishRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::CharBuildAddonBattleFinish {
                    uid: uid_for_shard,
                    now,
                    data: req.data,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestGetBattleReplay => {
            let Some(req) = dtnext_contract::request::LoadBattleReplayRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::QuestGetBattleReplay {
                uid: uid_for_shard,
                stage_id: req.stage_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestSaveBattleReplay => {
            let Some(req) = dtnext_contract::request::SaveBattleReplayRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::QuestSaveBattleReplay {
                uid: uid_for_shard,
                now,
                battle_id: req.battle_id,
                battle_replay: req.battle_replay,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CampaignV2BattleStart => {
            let Some(req) = dtnext_contract::request::CampaignStartBattleRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let provider_uid = ["uid", "friendId"].into_iter()
                .filter_map(|key| req.assist_friend.get(key))
                .find_map(|value| value.as_str().filter(|text| !text.is_empty()).map(str::to_string)
                    .or_else(|| value.as_u64().map(|id| id.to_string())));
            if let Some(provider) = provider_uid.as_ref() {
                if provider == &uid { return Ok(bad_request()); }
                if let Err(response) =
                    social::social_profiles(&state, std::slice::from_ref(provider)).await
                {
                    return Ok(response);
                }
            }
            let provider_is_friend = provider_uid.as_ref()
                .is_some_and(|provider| state.social().read(|social| social.has_friend(&uid, provider)));
            let assist_friend = start_battle_assist(&req.assist_friend);
            let is_replay = req.is_replay.unwrap_or(false);
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CampaignV2BattleStart {
                uid: uid_for_shard,
                now,
                stage_id: req.stage_id,
                use_practice_ticket: req.use_practice_ticket.unwrap_or(false),
                squad: req.squad,
                assist_friend,
                provider_uid,
                provider_is_friend,
                is_replay,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CampaignV2BattleFinish => {
            let Some(req) =
                dtnext_contract::request::CampaignFinishBattleRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CampaignV2BattleFinish {
                uid: uid_for_shard,
                now,
                data: req.data,
                reply,
            })
            .await;
            if matches!(&out, Some(Ok(_)))
                && social::social_drain(&state, &uid, now)
                    .await
                    .is_err()
            {
                tracing::warn!(uid, "campaign assist credit delivery deferred");
            }
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TrainingGroundBattleStart => {
            let Some(req) =
                dtnext_contract::request::TrainingCampStartBattleRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::TrainingGroundBattleStart {
                    uid: uid_for_shard,
                    now,
                    stage_id: req.stage_id,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TrainingGroundBattleFinish => {
            let Some(req) =
                dtnext_contract::request::TrainingCampBattleFinishRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            // 结算上下文兼容两种形状：新版 battleData.isCheat、旧版扁平 isCheat。
            let is_cheat = req.is_cheat.or_else(|| {
                req.battle_data
                    .get("isCheat")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string)
            });
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::TrainingGroundBattleFinish {
                    uid: uid_for_shard,
                    now,
                    data: req.data,
                    is_cheat,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::BattleSweep => {
            let Some(req) = dtnext_contract::request::CampaignSweepRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CampaignBattleSweep {
                uid: uid_for_shard,
                now,
                stage_id: req.stage_id,
                item_id: req.item_id.unwrap_or_default(),
                inst_id: req.inst_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        _ => unreachable!("handler dispatched to the wrong domain"),
    }
}
