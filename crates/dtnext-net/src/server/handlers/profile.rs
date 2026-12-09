use super::*;

pub(super) async fn dispatch(ctx: PostContext<'_>) -> Result<Response<Full<Bytes>>, Infallible> {
    let PostContext {
        handler,
        clock,
        state,
        uid,
        body,
        endpoint,
        path,
        content_type,
        origin,
        ..
    } = ctx;
    match handler {
        Handler::UseItem => {
            let Some(req) = dtnext_contract::request::UseItemRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::UseItem {
                uid: uid.clone(),
                now,
                item_id: req.item_id,
                inst_id: req.inst_id,
                count: req.count.unwrap_or(0),
                reply,
            }).await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ChangeSecretary => {
            let Some(req) = dtnext_contract::request::ChangeSecretaryRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ChangeSecretary {
                uid: uid_for_shard,
                now,
                char_inst_id: req.char_inst_id,
                skin_id: Some(req.skin_id),
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ChangeAvatar => {
            let Some(req) = dtnext_contract::request::ChangeAvatarRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ChangeAvatar {
                uid: uid_for_shard,
                now,
                avatar_type: req.avatar_type,
                avatar_id: req.avatar_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ChangeResume => {
            let Some(req) = dtnext_contract::request::ChangeResumeRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ChangeResume {
                uid: uid_for_shard,
                now,
                resume: req.resume,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::BindNickName => {
            let Some(req) = dtnext_contract::request::BindNickNameRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::BindNickName {
                uid: uid_for_shard,
                now,
                nick_name: req.nick_name,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UseRenameCard => {
            let Some(req) = dtnext_contract::request::UseRenameCardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::UseRenameCard {
                uid: uid_for_shard,
                now,
                item_id: req.item_id,
                inst_id: req.inst_id,
                nick_name: req.nick_name,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::BuyAp => {
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::BuyAp {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ExchangeDiamondShard => {
            let Some(req) =
                dtnext_contract::request::ExchangeDiamondShardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ExchangeDiamondShard {
                uid: uid_for_shard,
                now,
                count: req.count,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UseItems => {
            let Some(req) = dtnext_contract::request::UseItemsRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            // 与规则层同口径的整批校验：items 必须是数组，每项 cnt 为正整数。
            let Some(items) = req.items.as_array() else {
                return Ok(bad_request());
            };
            if items.iter().any(|item| {
                item.get("cnt")
                    .and_then(serde_json::Value::as_i64)
                    .map_or(true, |count| count <= 0)
            }) {
                return Ok(bad_request());
            }
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::UseItems {
                uid: uid_for_shard,
                now,
                items: req.items,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::HomeThemeChange => {
            let Some(req) = dtnext_contract::request::HomeThemeChangeRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SetHomeTheme {
                uid: uid_for_shard,
                now,
                theme_id: req.theme_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SetBackground => {
            let Some(req) = dtnext_contract::request::SetBackgroundRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SetBackground {
                uid: uid_for_shard,
                now,
                bg_id: req.bg_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::BindBirthday => {
            let Ok(req) = dtnext_contract::request::BirthdaySettingRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::BindBirthday {
                uid: uid.clone(),
                now,
                month: req.month,
                day: req.day,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SetFriendPrivate => {
            let Ok(req) = dtnext_contract::request::SetFriendPrivateRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SetFriendPrivate {
                uid: uid.clone(),
                now,
                enabled: req.new_value != 0,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SetLowPower => {
            let Some(req) = dtnext_contract::request::SetLowPowerRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SetLowPower {
                uid: uid_for_shard,
                now,
                new_value: req.new_value,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::NpcAudioChangeLan => {
            let Some(req) = dtnext_contract::request::NpcAudioChangeLanRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::NpcAudioChangeLan {
                uid: uid_for_shard,
                now,
                char_id: req.id,
                voice_lan: req.voice_lan,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CharRotationSetCurrent => {
            let Some(req) =
                dtnext_contract::request::CharRotationSetCurrentRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CharRotationSetCurrent {
                uid: uid_for_shard,
                now,
                preset_id: req.inst_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CharRotationSetPresetRandom => {
            let Ok(req) = dtnext_contract::request::CharRotationSetPresetRandomizedRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CharRotationSetPresetRandom {
                uid: uid_for_shard,
                now,
                enabled: req.enabled,
                preset_id: req.inst_id.unwrap_or_default(),
                reply,
            }).await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CharRotationCreatePreset => {
            if dtnext_contract::request::CharRotationCreatePresetRequest::parse(&body).is_err() {
                return Ok(bad_request());
            }
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::CharRotationCreatePreset {
                    uid: uid_for_shard,
                    now,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CharRotationDeletePreset => {
            let Some(req) =
                dtnext_contract::request::CharRotationDeletePresetRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::CharRotationDeletePreset {
                    uid: uid_for_shard,
                    now,
                    preset_id: req.inst_id,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CharRotationUpdatePreset => {
            let Some(req) =
                dtnext_contract::request::CharRotationUpdatePresetRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            if !req.data.is_object() {
                return Ok(bad_request());
            }
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::CharRotationUpdatePreset {
                    uid: uid_for_shard,
                    now,
                    preset_id: req.inst_id,
                    flag: req.flag,
                    data: req.data,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UserReceiveTeamCollectionReward => {
            let Some(req) =
                dtnext_contract::request::ReceiveTeamCollectionRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::TeamCollectionReward {
                uid: uid_for_shard,
                now,
                reward_id: req.reward_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GalleryGetFirstRewards | Handler::GalleryChangeMagazineSquad
        | Handler::GallerySaveDiyMagazineV1 | Handler::GallerySaveDiyMagazineV2
        | Handler::GalleryGetThumbnailUrl | Handler::GalleryGetCollectionRewards => {
            let action = path.rsplit('/').next().unwrap_or_default().to_string();
            let Some((args, thumbnail)) = crate::gallery::parse(&action, &content_type, &body) else { return Ok(bad_request()); };
            if origin.is_empty() && action == "getThumbnailUrl" { return Ok(bad_request()); }
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::GalleryCommand {
                uid: uid_for_shard, now, action, args, thumbnail, origin, reply,
            }).await;
            Ok(shard_reply(out, endpoint.status))
        }
        _ => unreachable!("handler dispatched to the wrong domain"),
    }
}
