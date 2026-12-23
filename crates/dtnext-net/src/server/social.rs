use std::collections::BTreeMap;
use std::sync::Arc;

use crate::bindings::PlayerResponse;
use crate::server::PostContext;
use bytes::Bytes;
use dtnext_config::clock::Clock;
use dtnext_contract::{encode::EMPTY_DELTA, request, response};
use dtnext_rules::social::SocialReject;
use dtnext_shard::{player_ops, PlayerOperation};
use dtnext_social::{EditError, EditOutcome, FriendEdit};
use hyper::StatusCode;
use serde_json::{Value, json};

use super::{bad_request, json_status, send_to_shard, service_unavailable, shard_reply};
use crate::state::ServerState;

macro_rules! social_handlers {
    ($($name:ident($ctx:ident, $arg:tt: $input:ident) -> $status:ident { $($body:tt)* })+) => {$(
        pub(crate) async fn $name($ctx: PostContext<'_>, $arg: request::$input) -> PlayerResponse {
            let body: Result<Vec<u8>, PlayerResponse> = async move { $($body)* }.await;
            match body {
                Ok(bytes) => json_status(StatusCode::$status, bytes),
                Err(response) => response,
            }
        }
    )+};
}

social_handlers! {
    send_clue(ctx, req: BuildingMeetingClueAutoSendClueRequest) -> ACCEPTED {
        let PostContext { state, uid, clock, .. } = ctx;
        let now = clock.server_time_seconds();
        let target = req.friend_id.unwrap_or_default();
        if target == uid || !state.social.read(|s| s.has_friend(&uid, &target)) {
            return Err(social_bad_request("只能赠送给真实好友"));
        }
        social_profile(&state, now, &target).await?;
        let args = json!({
            "target": target,
            "clueId": req.clue_id.or(req.id).unwrap_or_default(),
            "manual": true
        });
        let value = social_command(&state, &uid, now, "gift", args, true).await?;
        if social_drain(&state, &uid, now).await.is_err() {
            tracing::warn!(uid, "clue committed to durable outbox; delivery deferred");
        }
        Ok(response::send_clue_body(&value.delta))
    }

    send_clue_auto(ctx, _: BuildingMeetingClueSendClueAutoRequest) -> ACCEPTED {
        let PostContext { state, uid, clock, .. } = ctx;
        let now = clock.server_time_seconds();
        let Some(target) = social_friend_ids(&state, &uid)
            .into_iter()
            .filter(|s| s != &uid)
            .min()
        else {
            return Err(social_bad_request("没有可接收线索的好友"));
        };
        social_profile(&state, now, &target).await?;
        let args = json!({"target": target, "manual": false});
        let value = social_command(&state, &uid, now, "gift", args, true).await?;
        if social_drain(&state, &uid, now).await.is_err() {
            tracing::warn!(uid, "automatic clue delivery deferred");
        }
        Ok(response::send_clue_auto_body(&value.delta))
    }

    start_info_share(ctx, _: BuildingMeetingClueStartInfoShareRequest) -> ACCEPTED {
        let PostContext { state, uid, clock, .. } = ctx;
        let now = clock.server_time_seconds();
        let value = social_command(&state, &uid, now, "startShare", Value::Null, true).await?;
        Ok(response::start_info_share_body(&value.delta))
    }

    get_clue_friend_list(ctx, _: BuildingGetClueFriendListRequest) -> OK {
        let PostContext { state, uid, clock, .. } = ctx;
        let ids = social_friend_ids(&state, &uid);
        let profiles = social_profiles(
            &state, clock.server_time_seconds(), ids.iter().map(String::as_str),
        ).await?;
        let mut result = Vec::with_capacity(profiles.len());
        for bytes in profiles {
            let profile = dtnext_json::from_slice(&bytes).map_err(|_| service_unavailable())?;
            result.push(clue_friend_entry(&profile));
        }
        Ok(response::get_clue_friend_list_body(
            Value::Array(result).to_string().as_bytes(),
            EMPTY_DELTA,
        ))
    }

    get_info_share_reward(ctx, _: BuildingMeetingClueGetInfoShareRewardRequest) -> OK {
        let PostContext { state, uid, clock, .. } = ctx;
        let now = clock.server_time_seconds();
        let snapshot = building_visitor_snapshot(&state, &uid, now).await?;
        // 名片读取在提交奖励前完成，读取故障不会吞掉一次性领奖的访客展示。
        let profiles = building_visitor_profiles(&state, now, &snapshot.sharing).await?;
        // 好友备注属于领奖者的私有视角。准备好回包再提交领取，不在已入账后增加依赖。
        let list = state.social.read(|social| {
            let friends = social.friends(&uid);
            profiles
                .iter()
                .map(|(profile, ts)| {
                    let alias = friends
                        .iter()
                        .find(|friend| friend.uid == profile.uid && !friend.alias.is_empty())
                        .map(|friend| friend.alias.as_str());
                    info_share_visitor_entry(profile, *ts, alias)
                })
                .collect::<Vec<_>>()
        });
        let list = Value::Array(list).to_string();
        let args = json!({"share": snapshot.share});
        let value = social_command(&state, &uid, now, "shareReward", args, true).await?;
        let claimed = value.data["claimed"].as_bool().ok_or_else(service_unavailable)?;
        Ok(response::get_info_share_reward_body(
            if claimed { list.as_bytes() } else { b"[]" },
            &value.delta,
        ))
    }

    get_info_share_visitors_num(ctx, _: BuildingGetInfoShareVisitorsNumRequest) -> OK {
        let PostContext { state, uid, clock, .. } = ctx;
        let now = clock.server_time_seconds();
        let snapshot = building_visitor_snapshot(&state, &uid, now).await?;
        let num = snapshot.sharing.len() as i64;
        Ok(response::get_info_share_visitors_num_body(
            num,
            EMPTY_DELTA,
        ))
    }

    get_recent_visitors(ctx, _: BuildingGetRecentVisitorsRequest) -> OK {
        let PostContext { state, uid, clock, .. } = ctx;
        let now = clock.server_time_seconds();
        let snapshot = building_visitor_snapshot(&state, &uid, now).await?;
        let recent = recent_visitors(&state, now, &snapshot.recent).await?;
        Ok(response::get_recent_visitors_body(
            recent.as_bytes(),
            EMPTY_DELTA,
        ))
    }

    visit_building(ctx, req: BuildingVisitBuildingRequest) -> ACCEPTED {
        let PostContext { state, uid, clock, .. } = ctx;
        // 仅真实好友的访问计次。
        let credited_friend = !req.friend_id.is_empty()
            && req.friend_id != uid
            && state
                .social
                .read(|social| social.has_friend(&uid, &req.friend_id));
        if !credited_friend {
            return Ok(response::visit_building_body(
                b"null",
                b"[]",
                b"[]",
                0,
                EMPTY_DELTA,
            ));
        }
        let now = clock.server_time_seconds();
        let snapshot = social_query(
            &state, &req.friend_id, now, player_ops::building::BuildingVisitSnapshot {},
        ).await?;
        // 先完成依赖读取，避免入账或记录访客后再因读取失败返回错误。
        let visitors = building_visitor_snapshot(&state, &req.friend_id, now).await?;
        let recent = recent_visitors(&state, now, &visitors.recent).await?;
        let previous_share_visit = visitors.sharing.get(&uid).copied().unwrap_or(0);
        let value = social_command(
            &state,
            &uid,
            now,
            "visit",
            json!({
                "target": req.friend_id, "share": visitors.share, "previousShareVisit": previous_share_visit,
            }),
            true,
        ).await?;
        if social_drain(&state, &uid, now).await.is_err() {
            tracing::warn!(uid, "visit receipt delivery deferred");
        }
        let awarded = value.data["awarded"].as_i64().ok_or_else(service_unavailable)?;
        let rewards = if awarded > 0 {
            json!([{"id":"SOCIAL_PT","type":"SOCIAL_PT","count":awarded}]).to_string()
        } else {
            "[]".to_owned()
        };
        Ok(response::visit_building_body(
            &snapshot.bytes,
            recent.as_bytes(),
            rewards.as_bytes(),
            0,
            &value.delta,
        ))
    }

    send_emoji(ctx, req: BuildingSendEmojiRequest) -> ACCEPTED {
        let PostContext { state, uid, clock, .. } = ctx;
        if req.friend_id.is_empty()
            || req.friend_id == uid
            || !state
                .social
                .read(|graph| graph.has_friend(&uid, &req.friend_id))
        {
            return Err(bad_request());
        }
        let now = clock.server_time_seconds();
        let themes = state.building_emoji_catalog.get(&req.emoji);
        if !state.building_emoji_catalog.is_empty() && themes.is_none() {
            return Err(bad_request());
        }
        let args = json!({"target": req.friend_id, "emoji": req.emoji, "unlockItems": themes});
        let value = social_command(&state, &uid, now, "boardEmoji", args, true).await?;
        if social_drain(&state, &uid, now).await.is_err() {
            tracing::warn!(uid, "board emoji delivery deferred");
        }
        let next = value.data["nextTs"].as_i64().ok_or_else(service_unavailable)?;
        Ok(response::send_emoji_body(next, &value.delta))
    }
}

struct ProfileList<'a> {
    ids: Vec<&'a str>,
    encoded_ids: Vec<u8>,
    profiles: Vec<u8>,
}

async fn profile_list<'a>(
    ctx: &PostContext<'_>,
    ids: &'a [String],
) -> Result<ProfileList<'a>, PlayerResponse> {
    let rows = social_profiles_for(&ctx.state, &ctx.uid, ctx.clock, ids, Arc::default(), None).await?;
    let profiles = encode_json_array_from_fragments(&rows);
    let ids = rows.into_iter().map(|(uid, _)| uid).collect::<Vec<_>>();
    let encoded_ids = serde_json::to_vec(&ids).map_err(|_| service_unavailable())?;
    Ok(ProfileList { ids, encoded_ids, profiles })
}

social_handlers! {
    get_friend_list(ctx, req: GetFriendListRequest) -> OK {
        let list = profile_list(&ctx, req.id_list.as_deref().unwrap_or_default()).await?;
        // friendAlias 必须与 friends 同序同子集：客户端按 friends 下标取 alias
        // （CommonInviteDialog.cs:850），分页/子集请求时顺序错位会显示错备注。
        let aliases = ctx.state.social.read(|social| {
            let friends = social.friends(&ctx.uid);
            let aliases = list.ids
                .iter()
                .map(|&id| {
                    friends
                        .iter()
                        .find(|friend| friend.uid == id)
                        .map(|friend| friend.alias.as_str())
                        .unwrap_or_default()
                })
                .collect::<Vec<_>>();
            serde_json::to_vec(&aliases)
        }).map_err(|_| service_unavailable())?;
        Ok(response::get_friend_list_body(
            &list.profiles,
            &aliases,
            &list.encoded_ids,
            EMPTY_DELTA,
        ))
    }

    get_friend_and_request_send_list(ctx, _: GetFriendAndRequestSendListRequest) -> OK {
        let PostContext { state, uid, .. } = ctx;

        #[derive(serde::Serialize)]
        struct Friend<'a> {
            uid: &'a str,
            #[serde(rename = "friendAlias")]
            alias: &'a str,
        }

        // 客户端响应类不继承 PlayerDeltaResponse，不能附加增量。
        let (Ok(friends_list), request_send_id_list) = state.social.read(|social| {
            let friends_list = social
                .friends(&uid)
                .iter()
                .map(|friend| Friend { uid: &friend.uid, alias: &friend.alias })
                .collect::<Vec<_>>();
            (serde_json::to_vec(&friends_list), social.sent_request_targets(&uid))
        }) else {
            return Err(service_unavailable());
        };
        Ok(response::get_friend_and_request_send_list_body(
            &friends_list,
            Value::from(request_send_id_list).to_string().as_bytes(),
        ))
    }

    get_friend_request_list(ctx, req: GetFriendRequestListRequest) -> OK {
        let list = profile_list(&ctx, req.id_list.as_deref().unwrap_or_default()).await?;
        Ok(response::get_friend_request_list_body(
            &list.profiles,
            &list.encoded_ids,
            EMPTY_DELTA,
        ))
    }

    send_friend_request(ctx, req: SendFriendRequest) -> OK {
        let edit = FriendEdit::Send(req.friend_id.unwrap_or_default());
        edit_friend(&ctx, edit).await?;
        Ok(response::send_friend_request_body(0, EMPTY_DELTA))
    }

    process_friend_request(ctx, req: ProcessFriendRequest) -> OK {
        if req.friend_id.is_empty() {
            return Err(social_bad_request(&SocialReject::MissingTarget.message()));
        }
        let edit = match req.action {
            0 => FriendEdit::Reject(req.friend_id),
            1 => FriendEdit::Accept(req.friend_id),
            _ => return Err(social_bad_request(&SocialReject::InvalidAction.message())),
        };
        let outcome = edit_friend(&ctx, edit).await?;
        let delta = outcome.delta.as_deref().unwrap_or(EMPTY_DELTA);
        Ok(response::process_friend_request_body(0, delta))
    }

    delete_friend(ctx, req: DeleteFriendRequest) -> OK {
        let edit = FriendEdit::Delete(req.friend_id.unwrap_or_default());
        edit_friend(&ctx, edit).await?;
        Ok(response::delete_friend_body(EMPTY_DELTA))
    }

    set_friend_alias(ctx, req: SetFriendAliasRequest) -> OK {
        let edit = FriendEdit::Alias {
            target: req.friend_id.unwrap_or_default(),
            alias: req.alias.unwrap_or_default(),
        };
        edit_friend(&ctx, edit).await?;
        Ok(response::set_friend_alias_body(b"0", EMPTY_DELTA))
    }

    set_star_friend_list(ctx, req: SetStarFriendListRequest) -> OK {
        let edit = FriendEdit::Stars(req.id_list.unwrap_or_default());
        let outcome = edit_friend(&ctx, edit).await?;
        Ok(response::set_star_friend_list_body(
            b"0",
            Value::from(outcome.stars).to_string().as_bytes(),
            EMPTY_DELTA,
        ))
    }

    search_player(ctx, req: SearchPlayerRequest) -> OK {
        let list = profile_list(&ctx, req.id_list.as_deref().unwrap_or_default()).await?;
        let statuses = ctx.state.social.read(|social| {
            list.ids
                .iter()
                .map(|other| social.friend_status(&ctx.uid, other))
                .collect::<Vec<_>>()
        });
        Ok(response::search_player_body(
            &list.profiles,
            Value::from(statuses).to_string().as_bytes(),
            &list.encoded_ids,
            EMPTY_DELTA,
        ))
    }

    get_sort_list_info(ctx, req: GetSortListInfoRequest) -> OK {
        let PostContext { state, uid, clock, .. } = ctx;
        let sort_keys = req.sort_key_list.unwrap_or_default();
        let param = req.param;
        let result: Vec<Value> = match req.service_type {
            0 => {
                let nick_name = param
                    .get("nickName")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let nick_number = param
                    .get("nickNumber")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if nick_name.is_empty() {
                    Vec::new()
                } else {
                    let candidates = state.router.social_name_candidates(nick_name).ok_or_else(service_unavailable)?;
                    let profiles = social_profiles_for(
                        &state,
                        &uid,
                        clock,
                        &candidates,
                        sort_keys.into(),
                        Some(Arc::new((nick_name.to_owned(), nick_number.to_owned()))),
                    ).await?;
                    let level = ["level".to_string()];
                    let mut result = Vec::with_capacity(profiles.len());
                    for (id, bytes) in profiles {
                        let profile = dtnext_json::from_slice(&bytes).map_err(|_| service_unavailable())?;
                        result.push(profile_pick(id, &profile, &level));
                    }
                    result
                }
            }
            1 => {
                let ids = social_friend_ids(&state, &uid);
                let now = clock.server_time_seconds();
                let sort_keys: Arc<[String]> = sort_keys.into();
                let profiles = social_profiles_for(
                    &state, &uid, clock, &ids, Arc::clone(&sort_keys), None,
                ).await?;
                let multiplay_activities: Vec<_> = sort_keys
                    .iter()
                    .filter_map(|key| key.strip_prefix("activity.MULTIPLAY_V3."))
                    .filter(|activity| state.router.is_multiplay_v3(activity))
                    .collect();
                let arkhub = sort_keys.iter().any(|key| key == "activity.ARK_HUB.act1arkhub");
                let mut result = Vec::with_capacity(profiles.len());
                for (id, bytes) in profiles {
                    let mut profile = dtnext_json::from_slice(&bytes).map_err(|_| service_unavailable())?;
                    project_multiplay_presence(&state, id, &mut profile, &multiplay_activities, now);
                    if arkhub {
                        let presence = state.arkhub.battle_expire(id, now);
                        profile["activity"]["ARK_HUB"][dtnext_shard::ARKHUB_ACTIVITY_ID] =
                            dtnext_rules::social_sort::battle_presence(presence);
                    }
                    result.push(profile_pick(id, &profile, &sort_keys));
                }
                result
            }
            2 => {
                let ids = state.social.read(|social| social.requests(&uid));
                let sort_keys: Vec<_> = sort_keys
                    .into_iter()
                    .filter(|key| !key.starts_with("activity.AUTOCHESS_SEASON."))
                    .collect();
                let profiles = social_profiles_for(&state, &uid, clock, &ids, sort_keys.into(), None).await?;
                return Ok(sort_list_body(&state, &uid, &encode_json_array_from_fragments(&profiles)));
            }
            _ => return Err(social_bad_request("未知社交排序类型")),
        };
        Ok(sort_list_body(&state, &uid, Value::Array(result).to_string().as_bytes()))
    }
}

fn sort_list_body(state: &ServerState, uid: &str, result: &[u8]) -> Vec<u8> {
    let stars = state.social.read(|social| social.stars(uid));
    response::get_sort_list_info_body(
        result,
        Value::from(stars).to_string().as_bytes(),
        EMPTY_DELTA,
    )
}

crate::bindings::player_commands! {
    receive_social_point(_: request::ReceiveSocialPointRequest) => player_ops::social::ReceiveSocialPoint {};
    set_assist_char_list(req: request::SetAssistCharListRequest) prepare {
        let Value::Array(entries) = req.assist_char_list else {
            return social_bad_request("assistCharList 必须是数组");
        };
    } => player_ops::social::SetAssistCharList {
        assist_char_list: entries,
    };
    set_card_show_medal(req: request::SetCardShowMedalRequest) prepare {
        let Some(boards) = card_medal_boards(req) else {
            return bad_request();
        };
    } => player_ops::social::SetCardShowMedal { boards };
}

pub(crate) async fn quest_get_assist_list(
    ctx: PostContext<'_>,
    req: request::GetFriendAssistCharListRequest,
) -> PlayerResponse {
    let PostContext {
        state, uid, clock, ..
    } = ctx;
    super::assist::quest_list(
        state.as_ref(),
        &uid,
        clock.server_time_seconds(),
        &req.profession,
        req.curr_squad_id,
        req.ask_refresh.unwrap_or(false),
    )
    .await
}

crate::bindings::player_commands! {
    business_card_edit_name_card(req: request::EditNameCardRequest) => player_ops::profile::EditNameCard {
        flag: req.flag.unwrap_or(0),
        content: req.content,
    };
}

social_handlers! {
    get_name_card_with_status(ctx, req: GetNameCardWithStatusRequest) -> OK {
        let PostContext { state, uid, clock, .. } = ctx;
        if req.uid.is_empty() {
            return Err(social_bad_request("uid 不能为空"));
        }
        let profiles = social_profiles_for(
            &state,
            &uid,
            clock,
            std::slice::from_ref(&req.uid),
            Arc::default(),
            None,
        ).await?;
        let (_, name_card) = profiles.first().ok_or_else(service_unavailable)?;
        const FRIEND_STATUS_NONE: i64 = -1;
        let friend_status = if req.uid == uid {
            FRIEND_STATUS_NONE
        } else {
            state
                .social
                .read(|social| social.friend_status(&uid, &req.uid))
        };
        Ok(response::get_name_card_with_status_body(
            friend_status,
            name_card,
            EMPTY_DELTA,
        ))
    }

    business_card_get_other_player_name_card(ctx, req: GetOtherPlayerNameCardRequest) -> OK {
        if req.uid.is_empty() {
            return Err(social_bad_request("uid 不能为空"));
        }
        let name_card = social_query(
            &ctx.state, &req.uid, ctx.clock.server_time_seconds(), player_ops::social::SocialNameCard {},
        ).await?;
        Ok(response::business_card_get_other_player_name_card_body(
            &name_card.bytes,
            EMPTY_DELTA,
        ))
    }
}

async fn edit_friend(ctx: &PostContext<'_>, edit: FriendEdit) -> Result<EditOutcome, PlayerResponse> {
    let take_delta = matches!(&edit, FriendEdit::Accept(_) | FriendEdit::Reject(_));
    let now = ctx.clock.server_time_seconds();
    ctx.state.social.edit(&ctx.uid, edit, now, take_delta).await.map_err(|error| match error {
        EditError::Rejected(reason) => social_bad_request(&reason.message()),
        EditError::Shard(err) => shard_reply(Some(Err(err)), 200),
        EditError::Unavailable | EditError::WriteUnconfirmed => service_unavailable(),
    })
}

pub(super) async fn social_profile(
    state: &ServerState,
    now: i64,
    uid: &str,
) -> Result<Bytes, PlayerResponse> {
    let reply = social_query(state, uid, now, player_ops::social::SocialProfile {
        context: None,
        sort_keys: Arc::default(),
        nickname: None,
    }).await?;
    Ok(reply.bytes)
}

pub(super) async fn social_profiles<'a>(
    state: &ServerState,
    now: i64,
    uids: impl Iterator<Item = &'a str>,
) -> Result<Vec<Bytes>, PlayerResponse> {
    let mut profiles = Vec::with_capacity(uids.size_hint().0);
    for uid in uids {
        profiles.push(social_profile(state, now, uid).await?);
    }
    Ok(profiles)
}

async fn social_query<C: PlayerOperation>(
    state: &ServerState,
    uid: &str,
    now: i64,
    operation: C,
) -> Result<C::Output, PlayerResponse> {
    send_to_shard(state, uid, now, operation).await.ok_or_else(service_unavailable)?
        .map_err(|err| shard_reply(Some(Err(err)), 200))
}

async fn social_command(
    state: &ServerState,
    uid: &str,
    now: i64,
    action: &str,
    args: Value,
    take_delta: bool,
) -> Result<player_ops::social::SocialCommandResult, PlayerResponse> {
    social_query(state, uid, now, player_ops::social::SocialCommand {
        action: action.to_string(),
        args,
        take_delta,
    }).await
}
pub(super) async fn social_drain(
    state: &ServerState,
    uid: &str,
    now: i64,
) -> Result<(), PlayerResponse> {
    let events = social_query(state, uid, now, player_ops::social::SocialOutbox {}).await?;
    for entry in events {
        let target = entry.event.get("target").and_then(Value::as_str)
            .ok_or_else(service_unavailable)?.to_owned();
        social_command(state, &target, now, "receive", entry.event, false).await?;
        social_command(state, uid, now, "ack", json!({"id":entry.id}), false).await?;
    }
    Ok(())
}
pub(super) async fn social_reconcile(state: &ServerState, uid: &str, now: i64) {
    if state.social.reconcile(uid, now).await.is_err() {
        tracing::warn!(uid, "social flag reconciliation deferred");
    }
    if social_drain(state, uid, now).await.is_err() {
        tracing::warn!(uid, "social outbox delivery deferred");
    }
}

#[derive(serde::Deserialize)]
struct BuildingVisitors {
    share: i64,
    recent: BTreeMap<String, i64>,
    sharing: BTreeMap<String, i64>,
}

async fn building_visitor_snapshot(
    state: &ServerState,
    uid: &str,
    now: i64,
) -> Result<BuildingVisitors, PlayerResponse> {
    let value = social_command(
        state,
        uid,
        now,
        "buildingVisitors",
        Value::Null,
        false,
    )
    .await?;
    serde_json::from_value(value.data).map_err(|_| service_unavailable())
}

fn building_visitor_records(visitors: &BTreeMap<String, i64>) -> Vec<(&str, i64)> {
    let mut records: Vec<_> = visitors.iter().map(|(uid, &ts)| (uid.as_str(), ts)).collect();
    records.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
    records
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct BuildingCard {
    uid: String,
    nick_name: String,
    nick_number: String,
    level: i64,
    secretary: String,
    secretary_skin_id: String,
    secretary_skin_sp: bool,
    avatar: Value,
}

async fn recent_visitors(
    state: &ServerState,
    now: i64,
    visitors: &BTreeMap<String, i64>,
) -> Result<String, PlayerResponse> {
    let profiles = building_visitor_profiles(state, now, visitors).await?;
    let entries = profiles.iter().map(|(profile, ts)| recent_visitor_entry(profile, *ts)).collect();
    Ok(Value::Array(entries).to_string())
}

async fn building_visitor_profiles(
    state: &ServerState,
    now: i64,
    visitors: &BTreeMap<String, i64>,
) -> Result<Vec<(BuildingCard, i64)>, PlayerResponse> {
    let visitors = building_visitor_records(visitors);
    let profiles = social_profiles(state, now, visitors.iter().map(|(uid, _)| *uid)).await?;
    profiles
        .into_iter()
        .zip(&visitors)
        .map(|(profile, (_, ts))| {
            dtnext_json::from_slice(&profile)
                .map(|profile| (profile, *ts))
                .map_err(|_| service_unavailable())
        })
        .collect()
}

async fn social_profiles_for<'a>(
    state: &ServerState,
    viewer: &str,
    clock: Clock,
    uids: &'a [String],
    sort_keys: Arc<[String]>,
    nickname: Option<Arc<(String, String)>>,
) -> Result<Vec<(&'a str, Bytes)>, PlayerResponse> {
    let now = clock.server_time_seconds();
    let phase_now = clock.phase_time_seconds();
    let context = Arc::new(social_query(state, viewer, now, player_ops::social::SocialContext { phase_now }).await?);
    let mut profiles = Vec::with_capacity(if nickname.is_some() { 0 } else { uids.len() });
    let fetch = |uid: &'a String| send_to_shard(state, uid, now, player_ops::social::SocialProfile {
        context: Some(Arc::clone(&context)),
        sort_keys: Arc::clone(&sort_keys),
        nickname: nickname.clone(),
    });
    let mut collect = |uid: &'a String, out: Option<dtnext_shard::ShardResult>| {
        match out.ok_or_else(service_unavailable)? {
            Ok(reply) if nickname.is_some() && reply.bytes.is_empty() => {}
            Ok(reply) => profiles.push((uid.as_str(), reply.bytes)),
            // SocialProfile 的 400 表示账号不存在；实际分片/存储故障不能丢掉。
            Err(err) if err.status == 400 => {}
            Err(err) => return Err(shard_reply(Some(Err(err)), 200)),
        }
        Ok(())
    };
    for batch in uids.chunks(if nickname.is_some() { 16 } else { 1 }) {
        if let [uid] = batch {
            collect(uid, fetch(uid).await)?;
        } else {
            let replies = futures_util::future::join_all(batch.iter().map(&fetch)).await;
            for (uid, out) in batch.iter().zip(replies) {
                collect(uid, out)?;
            }
        }
    }
    Ok(profiles)
}

fn encode_json_array_from_fragments(items: &[(&str, Bytes)]) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + items.iter().map(|(_, bytes)| bytes.len()).sum::<usize>() + items.len());
    out.push(b'[');
    for (index, (_, item)) in items.iter().enumerate() {
        if index > 0 {
            out.push(b',');
        }
        out.extend_from_slice(item);
    }
    out.push(b']');
    out
}

/// 社交业务拒绝（缺参/重复申请/冷却）：400 + 动态文案，线上 code 仍是 BAD_REQUEST。
fn social_bad_request(msg: &str) -> PlayerResponse {
    json_status(
        StatusCode::BAD_REQUEST,
        dtnext_contract::errors::body_with_msg(dtnext_contract::errors::RULE_BAD_REQUEST, msg),
    )
}

fn social_friend_ids(state: &ServerState, uid: &str) -> Vec<String> {
    state.social.read(|social| social.friend_ids(uid))
}

fn profile_pick(uid: &str, profile: &Value, keys: &[String]) -> Value {
    let mut out = serde_json::Map::new();
    out.insert("uid".to_string(), uid.into());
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
                        .or_insert_with(|| json!({}));
                    if let Some(object) = activity.as_object_mut() {
                        let family = object
                            .entry(parts[1].to_string())
                            .or_insert_with(|| json!({}));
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
    Value::Object(out)
}

fn project_multiplay_presence(
    state: &ServerState,
    uid: &str,
    profile: &mut Value,
    activities: &[&str],
    now: i64,
) {
    let gateway = &state.multiplay_v3;
    for activity in activities {
        let remaining = gateway.room_presence(uid, activity);
        profile["activity"]["MULTIPLAY_V3"][*activity] = json!({
            "inBattle": remaining.is_some(),
            "battleExpire": remaining.map_or(0, |seconds| now.saturating_add(seconds)),
        });
    }
}

fn clue_friend_entry(profile: &BuildingCard) -> Value {
    json!({
        "uid": profile.uid,
        "nickName": profile.nick_name,
        "nickNumber": profile.nick_number,
        "level": profile.level,
    })
}

fn recent_visitor_entry(profile: &BuildingCard, ts: i64) -> Value {
    json!({
        "uid": profile.uid,
        "nickName": profile.nick_name,
        "nickNumber": profile.nick_number,
        "secretary": profile.secretary,
        "secretarySkinId": profile.secretary_skin_id,
        "level": profile.level,
        "ts": ts,
    })
}

fn info_share_visitor_entry(
    profile: &BuildingCard,
    ts: i64,
    alias: Option<&str>,
) -> Value {
    json!({
        "uid": profile.uid,
        "nickName": profile.nick_name,
        "nickNumber": profile.nick_number,
        "level": profile.level,
        "alias": alias,
        "ts": ts,
        "avatar": profile.avatar,
        "secretary": profile.secretary,
        "secretarySkinId": profile.secretary_skin_id,
        "secretarySkinSp": profile.secretary_skin_sp,
    })
}

// 2.8.01 sends an ordered list. Earlier clients send one selection.
fn card_medal_boards(
    req: dtnext_contract::request::SetCardShowMedalRequest,
) -> Option<Vec<dtnext_rules::MedalBoardChoice>> {
    use dtnext_rules::MedalBoardChoice;
    if req.medal_board_list.is_null() {
        let board_type = req.board_type?;
        if board_type == "EMPTY" {
            return Some(Vec::new());
        }
        return Some(vec![MedalBoardChoice {
            board_type,
            custom_index: req.custom_index.unwrap_or_default(),
            template_group: req.template_group.unwrap_or_default(),
        }]);
    }
    if req.board_type.is_some() || req.custom_index.is_some() || req.template_group.is_some() {
        return None;
    }
    fn optional_text(value: Option<&Value>) -> Option<String> {
        match value {
            None | Some(Value::Null) => Some(String::new()),
            Some(v) => v.as_str().map(str::to_owned),
        }
    }
    let list = req.medal_board_list.as_array()?;
    list.iter().map(|row| {
        let row = row.as_object()?;
        let tag = row.get("type")?;
        let board_type = match tag.as_i64() {
            Some(0) => "EMPTY",
            Some(1) => "CUSTOM",
            Some(2) => "TEMPLATE",
            _ => tag.as_str()?,
        };
        Some(MedalBoardChoice {
            board_type: board_type.to_owned(),
            custom_index: optional_text(row.get("customIndex"))?,
            template_group: optional_text(row.get("templateGroup"))?,
        })
    }).collect()
}
