use dtnext_contract::{encode::EMPTY_DELTA, request, response};
use dtnext_rules::autochess::data::{ACTIVITY_ID, is_legacy_activity};
use dtnext_shard::ARKHUB_ACTIVITY_ID;
use dtnext_shard::player_ops::activity::InviteSwitchAccept;
use dtnext_shard::player_ops::team_quest::TeamQuestCommand;
use serde_json::json;

use super::{autochess, multiplay_v3, team_quest};
use crate::bindings::PlayerResponse;
use crate::server::{PostContext, bad_request, json_ok};
use crate::{ServerState, arkhub, state::valid_dev_uid};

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
    } else if state.router.is_team_quest(id) {
        Mode::TeamQuest(id)
    } else if id == ARKHUB_ACTIVITY_ID {
        Mode::ArkHub
    } else if state.router.is_multiplay_v3(id) {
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

pub(crate) async fn refresh(
    ctx: PostContext<'_>,
    req: request::InvitedRefreshRequest,
) -> PlayerResponse {
    match classify(ctx.state, req.invite_type.as_deref(), req.invite_id.as_deref())
        .unwrap_or(Mode::Other)
    {
        Mode::AutoChess(id) => autochess::invite(&ctx, &ctx.uid, id, "inviteRefresh", json!({})).await,
        Mode::TeamQuest(id) => team_quest::send(&ctx, id, TeamQuestCommand::RefreshInvites).await,
        Mode::ArkHub => arkhub::refresh_invites(&ctx).await,
        Mode::MultiplayV3(id) => multiplay_v3::refresh_invites(&ctx, id).await,
        Mode::Other => json_ok(response::invite_refresh_body(EMPTY_DELTA)),
    }
}

pub(crate) async fn send(ctx: PostContext<'_>, req: request::InviteRequest) -> PlayerResponse {
    let uid = ctx.uid.as_str();
    let state = ctx.state;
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
    let is_friend = || state.social.read(|social| social.has_friend(uid, target));
    let result = match mode {
        Mode::AutoChess(id) if is_friend() => {
            return autochess::invite(&ctx, target, id, "inviteReceive", json!({"fromUid": uid})).await;
        }
        Mode::TeamQuest(id) => {
            let command = TeamQuestCommand::SendInvite {
                to_uid: target.to_owned(),
                is_friend: is_friend(),
            };
            return team_quest::send(&ctx, id, command).await;
        }
        Mode::ArkHub => arkhub::send_invite(&ctx, target).await,
        Mode::MultiplayV3(id) => multiplay_v3::send_invite(&ctx, id, target).await,
        Mode::AutoChess(_) | Mode::Other => Ok(3),
    };
    match result {
        Ok(code) => json_ok(response::invite_send_body(code, EMPTY_DELTA)),
        Err(reply) => reply,
    }
}

pub(crate) async fn process(
    ctx: PostContext<'_>,
    req: request::ProcessInviteRequest,
) -> PlayerResponse {
    let uid = ctx.uid.as_str();
    let state = ctx.state;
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
    let can_accept = || operate == 0 || state.social.read(|social| social.has_friend(uid, from));
    match mode {
        Mode::AutoChess(id) => {
            autochess::invite(
                &ctx,
                uid,
                id,
                "inviteProcess",
                json!({"fromUid": from, "fromIdx": index, "operate": operate, "canAccept": can_accept()}),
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
            team_quest::send(&ctx, id, command).await
        }
        Mode::ArkHub => arkhub::process_invite(&ctx, from, index, operate == 1).await,
        Mode::MultiplayV3(id) => multiplay_v3::process_invite(&ctx, id, from, index, operate).await,
        Mode::Other => json_ok(response::invite_process_body(2, EMPTY_DELTA)),
    }
}

pub(crate) async fn switch_accept(
    ctx: PostContext<'_>,
    req: request::InvitedSettingRequest,
) -> PlayerResponse {
    match classify(ctx.state, req.invite_type.as_deref(), req.invite_id.as_deref())
        .unwrap_or(Mode::Other)
    {
        Mode::AutoChess(id) => {
            autochess::invite(&ctx, &ctx.uid, id, "inviteSwitch", json!({"operate": req.operate})).await
        }
        Mode::TeamQuest(id) => {
            let Some(operate) = req.operate else {
                return bad_request();
            };
            team_quest::send(&ctx, id, TeamQuestCommand::SwitchInvite { operate }).await
        }
        Mode::MultiplayV3(id) => multiplay_v3::switch_invite_accept(&ctx, id, req.operate).await,
        Mode::ArkHub => {
            let Some(operate @ (0 | 1)) = req.operate else {
                return bad_request();
            };
            ctx.player().execute(InviteSwitchAccept {
                invite_type: "ACTIVITY".to_owned(),
                invite_id: ARKHUB_ACTIVITY_ID.to_owned(),
                operate,
            }).await
        }
        Mode::Other => json_ok(response::invite_switch_accept_body(1, EMPTY_DELTA)),
    }
}
