use bytes::Bytes;
use dtnext_contract::{encode::EMPTY_DELTA, request, response};
use dtnext_core::Clock;
use dtnext_rules::autochess::data::{is_legacy_activity, ACTIVITY_ID};
use dtnext_shard::{ShardRequest, TeamQuestCommand, ARKHUB_ACTIVITY_ID};
use http_body_util::Full;
use hyper::Response;
use serde_json::json;

use super::{
    autochess_routes, bad_request, json_ok, multiplay_v3_routes, send_to_shard, shard_reply,
    team_quest_routes,
};
use crate::{arkhub, state::valid_dev_uid, ServerState};

type Reply = Response<Full<Bytes>>;

enum Mode<'a> {
    AutoChess(&'a str),
    TeamQuest(&'a str),
    ArkHub,
    MultiplayV3(&'a str),
    Other,
}

fn classify<'a>(state: &ServerState, kind: Option<&str>, id: Option<&'a str>) -> Option<Mode<'a>> {
    if !matches!(kind, Some("ACTIVITY" | "0")) {
        return None;
    }
    let id = id?;
    Some(if id == ACTIVITY_ID || is_legacy_activity(id) {
        Mode::AutoChess(id)
    } else if state.is_team_quest(id) {
        Mode::TeamQuest(id)
    } else if id == ARKHUB_ACTIVITY_ID {
        Mode::ArkHub
    } else if state.is_multiplay_v3(id) {
        Mode::MultiplayV3(id)
    } else {
        Mode::Other
    })
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

pub(super) async fn refresh(
    state: &ServerState,
    uid: &str,
    body: &[u8],
    clock: Clock,
    status: u16,
) -> Reply {
    let Ok(req) = request::InvitedRefreshRequest::parse(body) else {
        return bad_request();
    };
    let now = clock.server_time_seconds();
    match classify(state, req.invite_type.as_deref(), req.invite_id.as_deref())
        .unwrap_or(Mode::Other)
    {
        Mode::AutoChess(id) => {
            autochess_routes::invite(state, uid, id, now, "inviteRefresh", json!({})).await
        }
        Mode::TeamQuest(id) => {
            team_quest_routes::send(
                state,
                uid,
                now,
                id,
                TeamQuestCommand::RefreshInvites,
                status,
            )
            .await
        }
        Mode::ArkHub => arkhub::refresh_invites(state, uid, clock).await,
        Mode::MultiplayV3(id) => multiplay_v3_routes::refresh_invites(state, uid, id, now).await,
        Mode::Other => json_ok(response::invite_refresh_list_body(EMPTY_DELTA)),
    }
}

pub(super) async fn send(
    state: &ServerState,
    uid: &str,
    body: &[u8],
    clock: Clock,
    status: u16,
) -> Reply {
    let Ok(req) = request::InviteRequest::parse(body) else {
        return bad_request();
    };
    let Some(target) = req
        .to_uid
        .as_deref()
        .filter(|id| valid_dev_uid(id) && *id != uid)
    else {
        return bad_request();
    };
    let Some(mode) = classify(
        state,
        req.invite_type.as_deref(),
        req.invite_id.as_deref().filter(|id| valid_id(id)),
    ) else {
        return bad_request();
    };
    let now = clock.server_time_seconds();
    let is_friend = || state.social().read(|social| social.has_friend(uid, target));
    match mode {
        Mode::AutoChess(id) if is_friend() => {
            autochess_routes::invite(
                state,
                target,
                id,
                now,
                "inviteReceive",
                json!({"fromUid":uid}),
            )
            .await
        }
        Mode::TeamQuest(id) => {
            let command = TeamQuestCommand::SendInvite {
                to_uid: target.to_owned(),
                is_friend: is_friend(),
            };
            team_quest_routes::send(state, uid, now, id, command, status).await
        }
        Mode::ArkHub => arkhub::send_invite(state, uid, Some(target), clock).await,
        Mode::MultiplayV3(id) => {
            multiplay_v3_routes::send_invite(state, uid, id, Some(target), now).await
        }
        Mode::AutoChess(_) | Mode::Other => json_ok(response::invite_send_body(3, EMPTY_DELTA)),
    }
}

pub(super) async fn process(
    state: &ServerState,
    uid: &str,
    body: &[u8],
    clock: Clock,
    status: u16,
) -> Reply {
    let Ok(req) = request::ProcessInviteRequest::parse(body) else {
        return bad_request();
    };
    let (Some(from), Some(index), Some(operate)) =
        (req.from_uid.as_deref(), req.from_idx, req.operate)
    else {
        return bad_request();
    };
    if !valid_dev_uid(from)
        || from == uid
        || !(0..=i64::from(i32::MAX)).contains(&index)
        || !matches!(operate, 0 | 1)
    {
        return bad_request();
    }
    let Some(mode) = classify(
        state,
        req.invite_type.as_deref(),
        req.invite_id.as_deref().filter(|id| valid_id(id)),
    ) else {
        return bad_request();
    };
    let now = clock.server_time_seconds();
    let can_accept = || operate == 0 || state.social().read(|social| social.has_friend(uid, from));
    match mode {
        Mode::AutoChess(id) => {
            autochess_routes::invite(
                state,
                uid,
                id,
                now,
                "inviteProcess",
                json!({
                    "fromUid":from, "fromIdx":index, "operate":operate, "canAccept":can_accept(),
                }),
            )
            .await
        }
        Mode::TeamQuest(id) => {
            let command = TeamQuestCommand::ProcessInvite {
                from_uid: from.to_owned(),
                from_idx: index,
                operate,
                can_accept: can_accept(),
            };
            team_quest_routes::send(state, uid, now, id, command, status).await
        }
        Mode::ArkHub => arkhub::process_invite(state, uid, req, clock).await,
        Mode::MultiplayV3(id) => {
            multiplay_v3_routes::process_invite(state, uid, id, &req, now).await
        }
        Mode::Other => json_ok(response::invite_process_body(2, EMPTY_DELTA)),
    }
}

pub(super) async fn switch_accept(
    state: &ServerState,
    uid: &str,
    body: &[u8],
    clock: Clock,
    status: u16,
) -> Reply {
    let Ok(req) = request::InvitedSettingRequest::parse(body) else {
        return bad_request();
    };
    let now = clock.server_time_seconds();
    let invite_type = match classify(state, req.invite_type.as_deref(), req.invite_id.as_deref())
        .unwrap_or(Mode::Other)
    {
        Mode::AutoChess(id) => {
            return autochess_routes::invite(
                state,
                uid,
                id,
                now,
                "inviteSwitch",
                json!({"operate":req.operate}),
            )
            .await;
        }
        Mode::TeamQuest(id) => {
            let Some(operate) = req.operate else {
                return bad_request();
            };
            return team_quest_routes::send(
                state,
                uid,
                now,
                id,
                TeamQuestCommand::SwitchInvite { operate },
                status,
            )
            .await;
        }
        Mode::MultiplayV3(id) => {
            return multiplay_v3_routes::switch_invite_accept(state, uid, id, req.operate, now)
                .await
        }
        Mode::ArkHub => {
            if !matches!(req.operate, Some(0 | 1)) {
                return bad_request();
            }
            "ACTIVITY".to_owned()
        }
        Mode::Other => req.invite_type.unwrap_or_default(),
    };
    let out = send_to_shard(state, uid, |reply| ShardRequest::InviteSwitchAccept {
        uid: uid.to_owned(),
        now,
        invite_type,
        invite_id: req.invite_id.unwrap_or_default(),
        operate: req.operate.unwrap_or(0),
        reply,
    })
    .await;
    shard_reply(out, status)
}
