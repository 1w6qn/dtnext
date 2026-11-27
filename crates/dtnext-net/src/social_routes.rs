use std::convert::Infallible;
use std::sync::Arc;

use bytes::Bytes;
use dtnext_contract::Handler;
use dtnext_core::Clock;
use dtnext_shard::{ShardRequest, ShardResult};
use http_body_util::Full;
use hyper::{Response, StatusCode};

use super::{bad_request, json_ok, json_status, send_to_shard, service_unavailable, shard_reply};
use crate::state::ServerState;
pub(super) struct Context {
    pub(super) endpoint: &'static dtnext_contract::Endpoint,
    pub(super) state: Arc<ServerState>,
    pub(super) uid: String,
    pub(super) body: Bytes,
    pub(super) clock: Clock,
}

pub(super) async fn dispatch(
    handler: Handler,
    context: Context,
) -> Result<Response<Full<Bytes>>, Infallible> {
    let Context {
        endpoint,
        state,
        uid,
        body,
        clock,
    } = context;
    match handler {
        Handler::SendClue => {
            let Some(req) =
                dtnext_contract::request::BuildingMeetingClueAutoSendClueRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let target = req.friend_id.unwrap_or_default();
            if target == uid || !state.social().read(|s| s.has_friend(&uid, &target)) {
                return Ok(social_bad_request("只能赠送给真实好友"));
            }
            if let Err(r) = social_profiles(&state, std::slice::from_ref(&target)).await {
                return Ok(r);
            }
            let value=match social_command(&state,&uid,now,"gift",serde_json::json!({"target":target,"clueId":req.clue_id.or(req.id).unwrap_or_default(),"manual":true}),true).await{Ok(v)=>v,Err(r)=>return Ok(r)};
            if social_drain(&state, &uid, now).await.is_err() {
                tracing::warn!(uid, "clue committed to durable outbox; delivery deferred");
            }
            Ok(json_status(
                StatusCode::from_u16(endpoint.status).unwrap_or(StatusCode::OK),
                dtnext_contract::response::send_clue_body(&social_command_delta(&value)),
            ))
        }

        Handler::SendClueAuto => {
            let Some(_req) =
                dtnext_contract::request::BuildingMeetingClueSendClueAutoRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let Some(target) = social_friend_ids(&state, &uid)
                .into_iter()
                .filter(|s| s != &uid)
                .min()
            else {
                return Ok(social_bad_request("没有可接收线索的好友"));
            };
            if let Err(r) = social_profiles(&state, std::slice::from_ref(&target)).await {
                return Ok(r);
            }
            let value = match social_command(
                &state,
                &uid,
                now,
                "gift",
                serde_json::json!({"target":target,"manual":false}),
                true,
            )
            .await
            {
                Ok(v) => v,
                Err(r) => return Ok(r),
            };
            if social_drain(&state, &uid, now).await.is_err() {
                tracing::warn!(uid, "automatic clue delivery deferred");
            }
            Ok(json_status(
                StatusCode::from_u16(endpoint.status).unwrap_or(StatusCode::OK),
                dtnext_contract::response::send_clue_auto_body(&social_command_delta(&value)),
            ))
        }

        Handler::StartInfoShare => {
            let Some(_req) =
                dtnext_contract::request::BuildingMeetingClueStartInfoShareRequest::parse(&body)
                    .ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let value = match social_command(
                &state,
                &uid,
                now,
                "startShare",
                serde_json::Value::Null,
                true,
            )
            .await
            {
                Ok(value) => value,
                Err(response) => return Ok(response),
            };
            Ok(json_status(
                StatusCode::from_u16(endpoint.status).unwrap_or(StatusCode::OK),
                dtnext_contract::response::start_info_share_body(&social_command_delta(&value)),
            ))
        }

        Handler::GetClueFriendList => {
            let Some(_req) =
                dtnext_contract::request::BuildingGetClueFriendListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let profiles = social_friend_profiles(&state, &uid).await;
            let result: Vec<serde_json::Value> = profiles.iter().map(clue_friend_entry).collect();
            Ok(json_ok(
                dtnext_contract::response::get_clue_friend_list_body(
                    &json_serialize(&result),
                    dtnext_contract::encode::EMPTY_DELTA,
                ),
            ))
        }

        Handler::GetInfoShareReward => {
            let Some(_req) =
                dtnext_contract::request::BuildingMeetingClueGetInfoShareRewardRequest::parse(
                    &body,
                )
                .ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let snapshot = match building_visitor_snapshot(&state, &uid, now).await {
                Ok(snapshot) => snapshot,
                Err(response) => return Ok(response),
            };
            let visitors = building_visitor_records(&snapshot, "sharing");
            // 名片读取在提交奖励前完成，读取故障不会吞掉一次性领奖的访客展示。
            let profiles = match building_visitor_profiles(&state, &visitors).await {
                Ok(profiles) => profiles,
                Err(response) => return Ok(response),
            };
            let share = snapshot
                .get("share")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let value = match social_command(
                &state,
                &uid,
                now,
                "shareReward",
                serde_json::json!({"share":share}),
                true,
            )
            .await
            {
                Ok(value) => value,
                Err(response) => return Ok(response),
            };
            let claimed = value
                .get("data")
                .and_then(|data| data.get("claimed"))
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let list: Vec<serde_json::Value> = if claimed {
                profiles
                    .iter()
                    .map(|(profile, ts)| info_share_visitor_entry(profile, *ts))
                    .collect()
            } else {
                Vec::new()
            };
            Ok(json_ok(
                dtnext_contract::response::get_info_share_reward_body(
                    &json_serialize(&list),
                    &social_command_delta(&value),
                ),
            ))
        }

        Handler::GetInfoShareVisitorsNum => {
            let Some(_req) =
                dtnext_contract::request::BuildingGetInfoShareVisitorsNumRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let snapshot = match building_visitor_snapshot(&state, &uid, now).await {
                Ok(snapshot) => snapshot,
                Err(response) => return Ok(response),
            };
            let num = building_visitor_records(&snapshot, "sharing").len() as i64;
            Ok(json_ok(
                dtnext_contract::response::get_info_share_visitors_num_body(
                    num,
                    dtnext_contract::encode::EMPTY_DELTA,
                ),
            ))
        }

        Handler::GetRecentVisitors => {
            let Some(_req) =
                dtnext_contract::request::BuildingGetRecentVisitorsRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let snapshot = match building_visitor_snapshot(&state, &uid, now).await {
                Ok(snapshot) => snapshot,
                Err(response) => return Ok(response),
            };
            let records = building_visitor_records(&snapshot, "recent");
            let profiles = match building_visitor_profiles(&state, &records).await {
                Ok(profiles) => profiles,
                Err(response) => return Ok(response),
            };
            let visitors: Vec<serde_json::Value> = profiles
                .iter()
                .map(|(profile, ts)| recent_visitor_entry(profile, *ts))
                .collect();
            Ok(json_ok(
                dtnext_contract::response::get_recent_visitors_body(
                    &json_serialize(&visitors),
                    dtnext_contract::encode::EMPTY_DELTA,
                ),
            ))
        }

        Handler::VisitBuilding => {
            let Some(req) =
                dtnext_contract::request::BuildingVisitBuildingRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            // 只对真实好友计次（参考实现 fail-closed：任意字符串不算访问）；自己/空 → 空 delta。
            let credited_friend = !req.friend_id.is_empty()
                && req.friend_id != uid
                && state
                    .social()
                    .read(|social| social.has_friend(&uid, &req.friend_id));
            if !credited_friend {
                return Ok(json_status(
                    StatusCode::ACCEPTED,
                    dtnext_contract::response::visit_building_body(
                        dtnext_contract::encode::EMPTY_DELTA,
                    ),
                ));
            }
            let now = clock.server_time_seconds();
            let profiles = match social_profiles(&state, std::slice::from_ref(&req.friend_id)).await
            {
                Ok(v) => v,
                Err(r) => return Ok(r),
            };
            let share = profiles
                .first()
                .and_then(|b| serde_json::from_slice::<serde_json::Value>(b).ok())
                .and_then(|v| v.get("infoShare").and_then(serde_json::Value::as_i64))
                .unwrap_or(0);
            let value = match social_command(
                &state,
                &uid,
                now,
                "visit",
                serde_json::json!({"target":req.friend_id,"share":share}),
                true,
            )
            .await
            {
                Ok(v) => v,
                Err(r) => return Ok(r),
            };
            if social_drain(&state, &uid, now).await.is_err() {
                tracing::warn!(uid, "visit receipt delivery deferred");
            }
            Ok(json_status(
                StatusCode::from_u16(endpoint.status).unwrap_or(StatusCode::OK),
                dtnext_contract::response::visit_building_body(&social_command_delta(&value)),
            ))
        }

        Handler::GetFriendList => {
            let Some(req) = dtnext_contract::request::GetFriendListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let id_list = req.id_list.unwrap_or_default();
            // friendAlias 必须与 friends 同序同子集：客户端按 friends 下标取 alias
            // （CommonInviteDialog.cs:850），分页/子集请求时顺序错位会显示错备注。
            let aliases = state.social().read(|social| {
                let friends = social.friends(&uid);
                id_list
                    .iter()
                    .map(|id| {
                        friends
                            .iter()
                            .find(|friend| &friend.uid == id)
                            .map(|friend| friend.alias.clone())
                            .unwrap_or_default()
                    })
                    .collect::<Vec<_>>()
            });
            let profiles =
                match social_profiles_for(&state, &uid, clock.server_time_seconds(), &id_list, &[])
                    .await
                {
                    Ok(profiles) => profiles,
                    Err(response) => return Ok(response),
                };
            Ok(json_ok(dtnext_contract::response::get_friend_list_body(
                &json_array(&profiles),
                &json_serialize(&aliases),
                &json_serialize(&id_list),
                dtnext_contract::encode::EMPTY_DELTA,
            )))
        }

        Handler::GetFriendAndRequestSendList => {
            // 官方请求类零字段（GetFriendAndRequestSendListRequest）；仍解析以拒绝坏 JSON。
            let Some(_req) =
                dtnext_contract::request::GetFriendAndRequestSendListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            // 响应无 playerDataDelta（客户端类不继承 PlayerDeltaResponse）：
            // friendsList = [{uid, friendAlias}]，requestSendIdList = 已发出且未处理的申请目标。
            let (friends_list, request_send_id_list) = state.social().read(|social| {
                let friends_list = social
                    .friends(&uid)
                    .iter()
                    .map(friend_simple_json)
                    .collect::<Vec<_>>();
                (friends_list, social.sent_request_targets(&uid))
            });
            Ok(json_ok(
                dtnext_contract::response::get_friend_and_request_send_list_body(
                    &json_array(&friends_list),
                    &json_serialize(&request_send_id_list),
                ),
            ))
        }

        Handler::GetFriendRequestList => {
            let Some(req) =
                dtnext_contract::request::GetFriendRequestListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let id_list = req.id_list.unwrap_or_default();
            let profiles =
                match social_profiles_for(&state, &uid, clock.server_time_seconds(), &id_list, &[])
                    .await
                {
                    Ok(profiles) => profiles,
                    Err(response) => return Ok(response),
                };
            Ok(json_ok(
                dtnext_contract::response::get_friend_request_list_body(
                    &json_array(&profiles),
                    &json_serialize(&id_list),
                    dtnext_contract::encode::EMPTY_DELTA,
                ),
            ))
        }

        Handler::SendFriendRequest => {
            let Some(req) = dtnext_contract::request::SendFriendRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let friend_id = req.friend_id.unwrap_or_default();
            if friend_id.is_empty() {
                return Ok(social_bad_request("缺少好友 uid"));
            }
            let now = clock.server_time_seconds();
            if friend_id == uid {
                return Ok(social_reject(&dtnext_social::SocialReject::SelfRequest));
            }
            let mut profiles = match social_profiles(&state, std::slice::from_ref(&friend_id)).await {
                Ok(profiles) => profiles,
                Err(response) => return Ok(response),
            };
            let Some(profile) = profiles.pop().and_then(|profile| {
                serde_json::from_slice::<serde_json::Value>(&profile).ok()
            }) else {
                return Ok(service_unavailable());
            };
            if profile["friendPrivate"].as_bool() != Some(false) {
                return Ok(social_bad_request("对方不接收好友申请"));
            }
            match state
                .social()
                .update(|social| social.send_request(&uid, &friend_id, now))
            {
                Ok(Ok(())) => {}
                Ok(Err(reject)) => return Ok(social_reject(&reject)),
                Err(err) => {
                    tracing::error!(error=%err, "persist social request failed");
                    return Ok(service_unavailable());
                }
            }
            let target_for_shard = friend_id.clone();
            let out = send_to_shard(&state, &friend_id, |reply| ShardRequest::SetPushFlag {
                uid: target_for_shard,
                now,
                key: "hasFriendRequest".to_string(),
                value: 1,
                reply,
            })
            .await;
            if !matches!(out, Some(Ok(_))) {
                tracing::warn!(
                    uid,
                    friend_id,
                    "friend request committed; red dot repair deferred"
                );
            }
            // 红点属于收件人，不能把收件人的 delta 应用到发件人的模型。
            Ok(json_ok(
                dtnext_contract::response::send_friend_request_body(
                    0,
                    dtnext_contract::encode::EMPTY_DELTA,
                ),
            ))
        }

        Handler::ProcessFriendRequest => {
            let Some(req) = dtnext_contract::request::ProcessFriendRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let friend_id = req.friend_id;
            let action = req.action;
            if friend_id.is_empty() {
                return Ok(social_bad_request("缺少好友 uid"));
            }
            let now = clock.server_time_seconds();
            let limits = if action == 1 && uid != friend_id {
                match tokio::try_join!(
                    social_friend_limit(&state, &uid),
                    social_friend_limit(&state, &friend_id),
                ) {
                    Ok(limits) => Some(limits),
                    Err(response) => return Ok(response),
                }
            } else {
                None
            };
            let (processed, clear_red_dot) = match state.social().update(|social| {
                let processed = social.process_request(&uid, &friend_id, action, now, limits);
                let clear_red_dot = social.requests(&uid).is_empty();
                (processed, clear_red_dot)
            }) {
                Ok(value) => value,
                Err(err) => {
                    tracing::error!(error=%err, "persist social process failed");
                    return Ok(service_unavailable());
                }
            };
            let result = match processed {
                Ok(_) => 0,
                Err(reject) => return Ok(social_reject(&reject)),
            };
            if !clear_red_dot {
                return Ok(json_ok(
                    dtnext_contract::response::process_friend_request_body(
                        result,
                        dtnext_contract::encode::EMPTY_DELTA,
                    ),
                ));
            }
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SetPushFlag {
                uid: uid_for_shard,
                now,
                key: "hasFriendRequest".to_string(),
                value: 0,
                reply,
            })
            .await;
            if !matches!(out, Some(Ok(_))) {
                tracing::warn!(
                    uid,
                    "friend processing committed; red dot reconciliation deferred"
                );
                return Ok(json_ok(
                    dtnext_contract::response::process_friend_request_body(
                        result,
                        dtnext_contract::encode::EMPTY_DELTA,
                    ),
                ));
            }
            Ok(social_delta_reply(out, |delta| {
                dtnext_contract::response::process_friend_request_body(result, delta)
            }))
        }

        Handler::DeleteFriend => {
            let Some(req) = dtnext_contract::request::DeleteFriendRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let friend_id = req.friend_id.unwrap_or_default();
            if friend_id.is_empty() {
                return Ok(social_bad_request("缺少好友 uid"));
            }
            if let Err(err) = state
                .social()
                .update(|social| social.delete_friend(&uid, &friend_id))
            {
                tracing::error!(error=%err, "persist social deletion failed");
                return Ok(service_unavailable());
            }
            Ok(json_ok(dtnext_contract::response::delete_friend_body(
                dtnext_contract::encode::EMPTY_DELTA,
            )))
        }

        Handler::SetFriendAlias => {
            let Some(req) = dtnext_contract::request::SetFriendAliasRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let friend_id = req.friend_id.unwrap_or_default();
            if friend_id.is_empty() {
                return Ok(social_bad_request("缺少好友 uid"));
            }
            let alias = req.alias.unwrap_or_default();
            if let Err(err) = state
                .social()
                .update(|social| social.set_alias(&uid, &friend_id, &alias))
            {
                tracing::error!(error=%err, "persist social alias failed");
                return Ok(service_unavailable());
            }
            Ok(json_ok(dtnext_contract::response::set_friend_alias_body(
                b"0",
                dtnext_contract::encode::EMPTY_DELTA,
            )))
        }

        Handler::SetStarFriendList => {
            let Some(req) = dtnext_contract::request::SetStarFriendListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let id_list = req.id_list.unwrap_or_default();
            let applied = match state
                .social()
                .update(|social| social.set_star(&uid, &id_list, dtnext_social::MAX_STAR_FRIENDS))
            {
                Ok(value) => value,
                Err(err) => {
                    tracing::error!(error=%err, "persist social stars failed");
                    return Ok(service_unavailable());
                }
            };
            Ok(json_ok(
                dtnext_contract::response::set_star_friend_list_body(
                    b"0",
                    &json_serialize(&applied),
                    dtnext_contract::encode::EMPTY_DELTA,
                ),
            ))
        }

        Handler::SearchPlayer => {
            let Some(req) = dtnext_contract::request::SearchPlayerRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let id_list = req.id_list.unwrap_or_default();
            let statuses = state.social().read(|social| {
                id_list
                    .iter()
                    .map(|other| social.friend_status(&uid, other))
                    .collect::<Vec<_>>()
            });
            let profiles =
                match social_profiles_for(&state, &uid, clock.server_time_seconds(), &id_list, &[])
                    .await
                {
                    Ok(profiles) => profiles,
                    Err(response) => return Ok(response),
                };
            Ok(json_ok(dtnext_contract::response::search_player_body(
                &json_array(&profiles),
                &json_serialize(&statuses),
                &json_serialize(&id_list),
                dtnext_contract::encode::EMPTY_DELTA,
            )))
        }

        Handler::GetSortListInfo => {
            let Some(req) = dtnext_contract::request::GetSortListInfoRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let sort_keys = req.sort_key_list.unwrap_or_default();
            let param = req.param;
            let result: Vec<serde_json::Value> = match req.service_type {
                0 => {
                    // SEARCH_FRIEND：按完整昵称（nickName#nickNumber）在已登记账号里精确匹配。
                    let nick_name = param
                        .get("nickName")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default();
                    let nick_number = param
                        .get("nickNumber")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default();
                    if nick_name.is_empty() {
                        Vec::new()
                    } else {
                        let candidates = match social_player_ids(&state).await {
                            Ok(ids) => ids,
                            Err(response) => return Ok(response),
                        };
                        let profiles = match social_profiles_for(
                            &state,
                            &uid,
                            clock.server_time_seconds(),
                            &candidates,
                            &sort_keys,
                        )
                        .await
                        {
                            Ok(profiles) => profiles,
                            Err(response) => return Ok(response),
                        };
                        profiles
                            .iter()
                            .filter_map(|bytes| {
                                serde_json::from_slice::<serde_json::Value>(bytes).ok()
                            })
                            .filter(|profile| {
                                profile_text(profile, "nickName") == nick_name
                                    && (nick_number.is_empty()
                                        || profile_text(profile, "nickNumber") == nick_number)
                            })
                            .map(|profile| profile_pick(&profile, &["level".to_string()]))
                            .collect()
                    }
                }
                1 => {
                    // GET_FRIEND_LIST：好友名片按客户端给的 sortKeyList 裁剪（uid 必带）。
                    let ids = social_friend_ids(&state, &uid);
                    let now = clock.server_time_seconds();
                    let profiles =
                        match social_profiles_for(&state, &uid, now, &ids, &sort_keys).await {
                            Ok(profiles) => profiles,
                            Err(response) => return Ok(response),
                        };
                    let multiplay_activities: Vec<_> = sort_keys
                        .iter()
                        .filter_map(|key| key.strip_prefix("activity.MULTIPLAY_V3."))
                        .filter(|activity| state.is_multiplay_v3(activity))
                        .collect();
                    profiles
                        .iter()
                        .filter_map(|bytes| serde_json::from_slice::<serde_json::Value>(bytes).ok())
                        .map(|mut profile| {
                            project_multiplay_presence(
                                &state,
                                &mut profile,
                                &multiplay_activities,
                                now,
                            );
                            let arkhub_key = "activity.ARK_HUB.act1arkhub";
                            if sort_keys.iter().any(|key| key == arkhub_key) {
                                if let Some(uid) = profile["uid"].as_str() {
                                    let presence = state.arkhub().battle_expire(uid, now);
                                    profile["activity"]["ARK_HUB"][dtnext_shard::ARKHUB_ACTIVITY_ID] =
                                        dtnext_rules::social_sort::battle_presence(presence);
                                }
                            }
                            profile_pick(&profile, &sort_keys)
                        })
                        .collect()
                }
                2 => {
                    // GET_FRIEND_REQUEST：收件箱申请者的完整名片。
                    let ids = state.social().read(|social| social.requests(&uid));
                    let sort_keys: Vec<_> = sort_keys.into_iter()
                        .filter(|key| !key.starts_with("activity.AUTOCHESS_SEASON."))
                        .collect();
                    let profiles = match social_profiles_for(
                        &state,
                        &uid,
                        clock.server_time_seconds(),
                        &ids,
                        &sort_keys,
                    )
                    .await
                    {
                        Ok(profiles) => profiles,
                        Err(response) => return Ok(response),
                    };
                    profiles
                        .iter()
                        .filter_map(|bytes| serde_json::from_slice::<serde_json::Value>(bytes).ok())
                        .collect()
                }
                _ => return Ok(social_bad_request("未知社交排序类型")),
            };
            let stars = state.social().read(|social| social.stars(&uid));
            Ok(json_ok(dtnext_contract::response::get_sort_list_info_body(
                &json_serialize(&result),
                &json_serialize(&stars),
                dtnext_contract::encode::EMPTY_DELTA,
            )))
        }

        Handler::ReceiveSocialPoint => {
            let Some(_req) = dtnext_contract::request::ReceiveSocialPointRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ReceiveSocialPoint {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }

        Handler::SetAssistCharList => {
            let Some(req) = dtnext_contract::request::SetAssistCharListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let Some(entries) = req.assist_char_list.as_array().cloned() else {
                return Ok(social_bad_request("assistCharList 必须是数组"));
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SetAssistCharList {
                uid: uid_for_shard,
                now,
                assist_char_list: entries,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }

        Handler::SetCardShowMedal => {
            let Some(req) = dtnext_contract::request::SetCardShowMedalRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SetCardShowMedal {
                uid: uid_for_shard,
                now,
                board_type: req.board_type,
                custom_index: req.custom_index.unwrap_or_default(),
                template_group: req.template_group.unwrap_or_default(),
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }

        Handler::QuestGetAssistList => {
            let Some(req) =
                dtnext_contract::request::GetFriendAssistCharListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let profession = req.profession;
            let friends = state.social().read(|social| social.friends(&uid));
            let friend_ids: Vec<String> = friends.iter().map(|friend| friend.uid.clone()).collect();
            // 候选账号：好友 → 其它已登记账号 → 自己；每个候选带是否好友与备注名。
            let mut candidates: Vec<(String, bool, Option<String>)> = Vec::new();
            for friend in &friends {
                let alias = if friend.alias.is_empty() {
                    None
                } else {
                    Some(friend.alias.clone())
                };
                candidates.push((friend.uid.clone(), true, alias));
            }
            let registered: Vec<String> = state
                .social()
                .read(|social| social.players.keys().cloned().collect());
            for other in registered {
                if other == uid || friend_ids.contains(&other) {
                    continue;
                }
                candidates.push((other, false, None));
            }
            candidates.truncate(20);
            let uids: Vec<String> = candidates.iter().map(|(id, _, _)| id.clone()).collect();
            let profiles = social_profiles(&state, &uids).await.unwrap_or_default();
            let mut parsed: Vec<Option<serde_json::Value>> = Vec::with_capacity(uids.len());
            for raw in &profiles {
                parsed.push(serde_json::from_slice(raw).ok());
            }
            // 一次性查所有候选助战干员的职业（缺包时全部 null → 空列表）。
            let mut char_ids: Vec<String> = Vec::new();
            for profile in parsed.iter().flatten() {
                let Some(list) = profile.get("assistCharList").and_then(|v| v.as_array()) else {
                    continue;
                };
                for entry in list {
                    let Some(char_id) = entry.get("charId").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    if !char_ids.iter().any(|known| known == char_id) {
                        char_ids.push(char_id.to_string());
                    }
                }
            }
            let (professions, display_limit): (Vec<Option<String>>, usize) = if char_ids.is_empty()
            {
                (Vec::new(), 0)
            } else {
                match send_to_shard(&state, &uid, |reply| ShardRequest::QuestCharProfessions {
                    char_ids: char_ids.clone(),
                    reply,
                })
                .await
                {
                    Some(Ok(reply)) => serde_json::from_slice(&reply.bytes).unwrap_or_default(),
                    _ => return Ok(service_unavailable()),
                }
            };
            let mut assist_list: Vec<serde_json::Value> = Vec::new();
            let mut used_char_ids: Vec<String> = Vec::new();
            for (index, profile) in parsed.iter().enumerate() {
                if assist_list.len() >= display_limit {
                    break;
                }
                let (candidate_uid, is_friend, alias) = &candidates[index];
                let Some(profile) = profile else {
                    continue;
                };
                let Some(list) = profile.get("assistCharList").and_then(|v| v.as_array()) else {
                    continue;
                };
                for (slot, entry) in list.iter().enumerate() {
                    let Some(char_id) = entry.get("charId").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    let Some(position) = char_ids.iter().position(|known| known == char_id) else {
                        continue;
                    };
                    let matches = professions
                        .get(position)
                        .and_then(|value| value.as_deref())
                        .map(|value| value == profession.as_str())
                        .unwrap_or(false);
                    if !matches || used_char_ids.iter().any(|known| known == char_id) {
                        continue;
                    }
                    used_char_ids.push(char_id.to_string());
                    assist_list.push(serde_json::json!({
                        "uid": candidate_uid,
                        "nickName": profile_text(profile, "nickName"),
                        "nickNumber": profile_text(profile, "nickNumber"),
                        "level": profile_i64(profile, "level"),
                        "avatar": profile.get("avatar").cloned().unwrap_or(serde_json::Value::Null),
                        "aliasName": alias,
                        "isFriend": is_friend,
                        "canRequestFriend": !is_friend,
                        "powerScore": 200,
                        "lastOnlineTime": profile_i64(profile, "lastOnlineTime"),
                        "assistSlotIndex": slot,
                        "assistCharList": profile
                            .get("assistCharList")
                            .cloned()
                            .unwrap_or_else(|| serde_json::json!([])),
                    }));
                    break;
                }
            }
            let stars = state.social().read(|social| social.stars(&uid));
            for entry in &mut assist_list {
                let starred = entry
                    .get("uid")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|candidate| stars.iter().any(|star| star == candidate));
                entry["isStarFriend"] = serde_json::json!(starred);
            }
            let star_list: Vec<_> = assist_list
                .iter()
                .filter(|entry| {
                    entry
                        .get("isStarFriend")
                        .and_then(serde_json::Value::as_bool)
                        == Some(true)
                })
                .collect();
            let star_list_json = serde_json::to_vec(&star_list).unwrap_or_else(|_| b"[]".to_vec());
            assist_list.retain(|entry| {
                entry
                    .get("isStarFriend")
                    .and_then(serde_json::Value::as_bool)
                    != Some(true)
            });
            let list_json = serde_json::to_vec(&assist_list).unwrap_or_else(|_| b"[]".to_vec());
            tracing::info!(entries = assist_list.len(), "getAssistList");
            Ok(json_ok(
                dtnext_contract::response::quest_get_assist_list_body(
                    &json_serialize(&clock.server_time_seconds()),
                    &list_json,
                    &star_list_json,
                ),
            ))
        }

        Handler::BusinessCardEditNameCard => {
            let Some(req) = dtnext_contract::request::EditNameCardRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::EditNameCard {
                uid: uid_for_shard,
                now,
                flag: req.flag.unwrap_or(0),
                content: req.content,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }

        Handler::GetNameCardWithStatus => {
            let Ok(req) = dtnext_contract::request::GetNameCardWithStatusRequest::parse(&body) else {
                return Ok(bad_request());
            };
            if req.uid.is_empty() {
                return Ok(social_bad_request("uid 不能为空"));
            }
            let profiles = match social_profiles_for(
                &state,
                &uid,
                clock.server_time_seconds(),
                std::slice::from_ref(&req.uid),
                &[],
            ).await {
                Ok(profiles) => profiles,
                Err(response) => return Ok(response),
            };
            let Some(name_card) = profiles.first() else {
                return Ok(service_unavailable());
            };
            let friend_status = if req.uid == uid {
                -1 // FriendStatus.NONE：自己没有好友关系。
            } else {
                state.social().read(|social| social.friend_status(&uid, &req.uid))
            };
            Ok(json_ok(dtnext_contract::response::get_name_card_with_status_body(
                friend_status,
                name_card,
                dtnext_contract::encode::EMPTY_DELTA,
            )))
        }

        Handler::BusinessCardGetOtherPlayerNameCard => {
            let Some(req) =
                dtnext_contract::request::GetOtherPlayerNameCardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            if req.uid.is_empty() {
                return Ok(social_bad_request("uid 不能为空"));
            }
            let target_uid = req.uid;
            let Some(out) =
                send_to_shard(&state, &target_uid, |reply| ShardRequest::SocialProfile {
                    uid: target_uid.clone(),
                    require_existing: true,
                    context: None,
                    sort_keys: Vec::new(),
                    reply,
                })
                .await
            else {
                return Ok(service_unavailable());
            };
            let name_card = match out {
                Ok(profile) => profile.bytes,
                Err(err) => return Ok(shard_reply(Some(Err(err)), endpoint.status)),
            };
            Ok(json_ok(
                dtnext_contract::response::business_card_get_other_player_name_card_body(
                    &name_card,
                    dtnext_contract::encode::EMPTY_DELTA,
                ),
            ))
        }
        _ => unreachable!("social route dispatch called for a non-social handler"),
    }
}

/// 合并所有分片的真实账号索引，包含尚未快照及离线的玩家。
pub(super) async fn social_player_ids(state: &ServerState) -> Result<Vec<String>, Response<Full<Bytes>>> {
    let mut ids = std::collections::BTreeSet::new();
    for index in 0..state.shard_count() {
        let handle = state
            .shard_handle_at(index)
            .ok_or_else(service_unavailable)?;
        let (reply, receiver) = tokio::sync::oneshot::channel();
        handle
            .send(ShardRequest::SocialPlayerIds { reply })
            .map_err(|_| service_unavailable())?;
        let out = receiver.await.map_err(|_| service_unavailable())?;
        let bytes = match out {
            Ok(out) => out.bytes,
            Err(err) => return Err(shard_reply(Some(Err(err)), 200)),
        };
        let shard_ids: Vec<String> =
            serde_json::from_slice(&bytes).map_err(|_| service_unavailable())?;
        ids.extend(shard_ids);
    }
    Ok(ids.into_iter().collect())
}

/// 按请求顺序读取真实账号资料；任一失败则完整保留错误，不返回半截列表。
async fn social_friend_limit(
    state: &ServerState,
    uid: &str,
) -> Result<usize, Response<Full<Bytes>>> {
    let out = send_to_shard(state, uid, |reply| ShardRequest::SocialFriendLimit {
        uid: uid.to_string(),
        reply,
    })
    .await;
    match out {
        Some(Ok(reply)) => serde_json::from_slice(&reply.bytes).map_err(|_| service_unavailable()),
        Some(Err(err)) => Err(shard_reply(Some(Err(err)), 200)),
        None => Err(service_unavailable()),
    }
}

pub(super) async fn social_profiles(
    state: &ServerState,
    uids: &[String],
) -> Result<Vec<Vec<u8>>, Response<Full<Bytes>>> {
    social_profiles_with(state, uids, None, &[]).await
}

async fn social_read(
    state: &ServerState,
    uid: &str,
    now: i64,
) -> Result<serde_json::Value, Response<Full<Bytes>>> {
    let out = send_to_shard(state, uid, |reply| ShardRequest::SocialRead {
        uid: uid.to_string(),
        now,
        reply,
    })
    .await
    .ok_or_else(service_unavailable)?;
    match out {
        Ok(reply) => serde_json::from_slice(&reply.bytes).map_err(|_| service_unavailable()),
        Err(err) => Err(shard_reply(Some(Err(err)), 200)),
    }
}
async fn social_command(
    state: &ServerState,
    uid: &str,
    now: i64,
    action: &str,
    args: serde_json::Value,
    take_delta: bool,
) -> Result<serde_json::Value, Response<Full<Bytes>>> {
    let out = send_to_shard(state, uid, |reply| ShardRequest::SocialCommand {
        uid: uid.to_string(),
        now,
        action: action.to_string(),
        args,
        take_delta,
        reply,
    })
    .await
    .ok_or_else(service_unavailable)?;
    match out {
        Ok(reply) => serde_json::from_slice(&reply.bytes).map_err(|_| service_unavailable()),
        Err(err) => Err(shard_reply(Some(Err(err)), 200)),
    }
}
pub(super) async fn social_drain(
    state: &ServerState,
    uid: &str,
    now: i64,
) -> Result<(), Response<Full<Bytes>>> {
    let source = social_read(state, uid, now).await?;
    if let Some(events) = source.get("outbox").and_then(serde_json::Value::as_object) {
        for (id, event) in events.iter().take(32) {
            let target = event
                .get("target")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(service_unavailable)?;
            social_command(state, target, now, "receive", event.clone(), false).await?;
            social_command(state, uid, now, "ack", serde_json::json!({"id":id}), false).await?;
        }
    }
    Ok(())
}
pub(super) async fn social_reconcile(state: &ServerState, uid: &str, now: i64) {
    let has_request = state.social().read(|s| !s.requests(uid).is_empty());
    if social_command(
        state,
        uid,
        now,
        "flag",
        serde_json::json!({"hasRequest":has_request}),
        false,
    )
    .await
    .is_err()
    {
        tracing::warn!(uid, "social flag reconciliation deferred");
    }
    if social_drain(state, uid, now).await.is_err() {
        tracing::warn!(uid, "social outbox delivery deferred");
    }
}
fn social_command_delta(value: &serde_json::Value) -> Vec<u8> {
    let delta = value
        .get("delta")
        .cloned()
        .unwrap_or_else(|| serde_json::json!({"modified":{},"deleted":{}}));
    let bytes = serde_json::to_vec(&delta).unwrap_or_else(|_| b"{}".to_vec());
    bytes
        .get(1..bytes.len().saturating_sub(1))
        .unwrap_or(b"")
        .to_vec()
}

async fn building_visitor_snapshot(
    state: &ServerState,
    uid: &str,
    now: i64,
) -> Result<serde_json::Value, Response<Full<Bytes>>> {
    let value = social_command(
        state,
        uid,
        now,
        "buildingVisitors",
        serde_json::Value::Null,
        false,
    )
    .await?;
    value
        .get("data")
        .filter(|value| value.is_object())
        .cloned()
        .ok_or_else(service_unavailable)
}

fn building_visitor_records(snapshot: &serde_json::Value, key: &str) -> Vec<(String, i64)> {
    let mut records: Vec<(String, i64)> = snapshot
        .get(key)
        .and_then(serde_json::Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(uid, ts)| Some((uid.clone(), ts.as_i64()?)))
        .collect();
    records.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
    records
}

async fn building_visitor_profiles(
    state: &ServerState,
    visitors: &[(String, i64)],
) -> Result<Vec<(serde_json::Value, i64)>, Response<Full<Bytes>>> {
    let ids: Vec<String> = visitors.iter().map(|(uid, _)| uid.clone()).collect();
    let profiles = social_profiles(state, &ids).await?;
    profiles
        .into_iter()
        .zip(visitors)
        .map(|(profile, (_, ts))| {
            serde_json::from_slice(&profile)
                .map(|profile| (profile, *ts))
                .map_err(|_| service_unavailable())
        })
        .collect()
}

async fn social_profiles_for(
    state: &ServerState,
    viewer: &str,
    now: i64,
    uids: &[String],
    sort_keys: &[String],
) -> Result<Vec<Vec<u8>>, Response<Full<Bytes>>> {
    let snapshot = social_read(state, viewer, now).await?;
    let context = serde_json::from_value(
        snapshot
            .get("context")
            .cloned()
            .ok_or_else(service_unavailable)?,
    )
    .map_err(|_| service_unavailable())?;
    social_profiles_with(state, uids, Some(context), sort_keys).await
}
async fn social_profiles_with(
    state: &ServerState,
    uids: &[String],
    context: Option<dtnext_shard::SocialProfileContext>,
    sort_keys: &[String],
) -> Result<Vec<Vec<u8>>, Response<Full<Bytes>>> {
    let mut profiles = Vec::with_capacity(uids.len());
    for uid in uids {
        let out = send_to_shard(state, uid, |reply| ShardRequest::SocialProfile {
            uid: uid.clone(),
            require_existing: true,
            context: context.clone(),
            sort_keys: sort_keys.to_vec(),
            reply,
        })
        .await
        .ok_or_else(service_unavailable)?;
        match out {
            Ok(reply) => profiles.push(reply.bytes.to_vec()),
            Err(err) => return Err(shard_reply(Some(Err(err)), 200)),
        }
    }
    Ok(profiles)
}

/// 把一堆已经是合法 JSON 的片段按原样拼成数组（好友名片）。
fn json_array(items: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + items.iter().map(Vec::len).sum::<usize>() + items.len());
    out.push(b'[');
    for (index, item) in items.iter().enumerate() {
        if index > 0 {
            out.push(b',');
        }
        if item.is_empty() {
            out.extend_from_slice(b"null");
        } else {
            out.extend_from_slice(item);
        }
    }
    out.push(b']');
    out
}

/// 社交响应里的字符串/整数数组字段。
fn json_serialize<T: serde::Serialize>(value: &T) -> Vec<u8> {
    serde_json::to_vec(value).unwrap_or_else(|_| b"[]".to_vec())
}

/// 好友简要信息 {uid, friendAlias}（getFriendAndRequestSendList 的 friendsList 元素）。
fn friend_simple_json(friend: &dtnext_social::Friend) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"{\"uid\":");
    out.extend_from_slice(&json_serialize(&friend.uid));
    out.extend_from_slice(b",\"friendAlias\":");
    out.extend_from_slice(&json_serialize(&friend.alias));
    out.push(b'}');
    out
}

/// 社交业务拒绝（缺参/重复申请/冷却）：400 + 动态文案，线上 code 仍是 BAD_REQUEST。
fn social_bad_request(msg: &str) -> Response<Full<Bytes>> {
    json_status(
        StatusCode::BAD_REQUEST,
        dtnext_contract::errors::body_with_msg(dtnext_contract::errors::RULE_BAD_REQUEST, msg),
    )
}

/// 社交规则拒绝 → 400。
fn social_reject(reject: &dtnext_social::SocialReject) -> Response<Full<Bytes>> {
    social_bad_request(&reject.message())
}

/// 把分片返回的 delta 内层片段包进社交响应体；分片错误/不可用原样透传。
fn social_delta_reply(
    out: Option<ShardResult>,
    encode: impl FnOnce(&[u8]) -> Vec<u8>,
) -> Response<Full<Bytes>> {
    match out {
        Some(Ok(reply)) => json_ok(encode(&reply.bytes)),
        Some(Err(err)) => json_status(
            StatusCode::from_u16(err.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            err.body.to_vec(),
        ),
        None => service_unavailable(),
    }
}

/// 好友 uid 列表（社交关系存储，调用方不在好友图里 → 空）。
fn social_friend_ids(state: &ServerState, uid: &str) -> Vec<String> {
    state.social().read(|social| social.friend_ids(uid))
}

/// 好友名片 JSON 列表（按好友图顺序；解析失败的条目跳过）。
async fn social_friend_profiles(state: &ServerState, uid: &str) -> Vec<serde_json::Value> {
    let ids = social_friend_ids(state, uid);
    if ids.is_empty() {
        return Vec::new();
    }
    let Ok(raw) = social_profiles(state, &ids).await else {
        return Vec::new();
    };
    raw.into_iter()
        .filter_map(|bytes| serde_json::from_slice(&bytes).ok())
        .collect()
}

/// 名片字段（缺字段 → 协议默认值）。
fn profile_text(profile: &serde_json::Value, key: &str) -> String {
    profile
        .get(key)
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string()
}

fn profile_i64(profile: &serde_json::Value, key: &str) -> i64 {
    profile
        .get(key)
        .and_then(|value| value.as_i64())
        .unwrap_or(0)
}
/// 从名片里按客户端排序键裁剪字段（uid 必带；不存在的键静默跳过，与参考实现 pickLoose 一致）。
fn profile_pick(profile: &serde_json::Value, keys: &[String]) -> serde_json::Value {
    let mut out = serde_json::Map::new();
    out.insert(
        "uid".to_string(),
        profile
            .get("uid")
            .cloned()
            .unwrap_or(serde_json::Value::Null),
    );
    for key in keys {
        if key.starts_with("activity.") {
            let parts: Vec<_> = key.split('.').collect();
            if parts.len() == 3 {
                if let Some(value) = profile
                    .get("activity")
                    .and_then(|v| v.get(parts[1]))
                    .and_then(|v| v.get(parts[2]))
                {
                    let activity = out
                        .entry("activity".to_string())
                        .or_insert_with(|| serde_json::json!({}));
                    if let Some(object) = activity.as_object_mut() {
                        let family = object
                            .entry(parts[1].to_string())
                            .or_insert_with(|| serde_json::json!({}));
                        if let Some(object) = family.as_object_mut() {
                            object.insert(parts[2].to_string(), value.clone());
                        }
                    }
                }
            }
            continue;
        }
        if let Some(value) = profile.get(key) {
            out.insert(key.clone(), value.clone());
        }
    }
    serde_json::Value::Object(out)
}

fn project_multiplay_presence(
    state: &ServerState,
    profile: &mut serde_json::Value,
    activities: &[&str],
    now: i64,
) {
    let gateway = state.multiplay_v3();
    for activity in activities {
        let Some(uid) = profile["uid"].as_str() else {
            return;
        };
        let remaining = gateway.room_presence(uid, activity);
        profile["activity"]["MULTIPLAY_V3"][*activity] = serde_json::json!({
            "inBattle": remaining.is_some(),
            "battleExpire": remaining.map_or(0, |seconds| now.saturating_add(seconds)),
        });
    }
}

/// getClueFriendList 的线索好友条目。
fn clue_friend_entry(profile: &serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "uid": profile_text(profile, "uid"),
        "nickName": profile_text(profile, "nickName"),
        "nickNumber": profile_text(profile, "nickNumber"),
        "level": profile_i64(profile, "level"),
    })
}

/// getRecentVisitors 的访客条目。
fn recent_visitor_entry(profile: &serde_json::Value, ts: i64) -> serde_json::Value {
    serde_json::json!({
        "uid": profile_text(profile, "uid"),
        "nickName": profile_text(profile, "nickName"),
        "nickNumber": profile_text(profile, "nickNumber"),
        "secretary": profile_text(profile, "secretary"),
        "secretarySkinId": profile_text(profile, "secretarySkinId"),
        "level": profile_i64(profile, "level"),
        "ts": ts,
    })
}

/// getInfoShareReward 的 VisitorInfo 条目；头像与秘书沿用真实名片，时间来自访问事实。
fn info_share_visitor_entry(profile: &serde_json::Value, ts: i64) -> serde_json::Value {
    let secretary = profile_text(profile, "secretary");
    serde_json::json!({
        "uid": profile_text(profile, "uid"),
        "nickName": profile_text(profile, "nickName"),
        "nickNumber": profile_text(profile, "nickNumber"),
        "level": profile_i64(profile, "level"),
        "alias": serde_json::Value::Null,
        "ts": ts,
        "avatar": profile.get("avatar").cloned().unwrap_or(serde_json::Value::Null),
        "secretary": secretary,
        "secretarySkinId": profile_text(profile, "secretarySkinId"),
        "secretarySkinSp": profile.get("secretarySkinSp").and_then(serde_json::Value::as_bool).unwrap_or(false),
    })
}
