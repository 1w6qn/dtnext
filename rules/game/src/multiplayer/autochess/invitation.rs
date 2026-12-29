use dtnext_rules_core::prelude::*;
use super::{season, AutoChessData};
use crate::multiplayer::invite::{Inbox, accepts};

const INVALID_OPERATION: &str = "无效的卫戍协议邀请操作";

pub fn execute(
    state: &mut PlayerState,
    data: &AutoChessData,
    activity: &str,
    now: i64,
    action: &str,
    args: &Value,
    room: Option<&str>,
    in_room: bool,
) -> RuleResult<i64> {
    let version = data.active_version(now).filter(|(id, _)| *id == activity);
    let active = version.is_some();
    let phase_now = args["phaseNow"].as_i64().unwrap_or(now);
    let ttl = data.match_seconds();
    let mut inbox = Inbox::load(
        state, activity, |entry| entry.unwrap_or_else(|| json!({"closeAccept":false})),
        |row| active && row["ts"].as_i64().is_some_and(|ts| ts.saturating_add(ttl) > phase_now),
    );
    let mut result = 0;
    let unavailable = |state: &mut PlayerState| -> RuleResult<bool> {
        let Some((_, version)) = version else { return Ok(true) };
        Ok(in_room || season::check_entry(state, activity).is_err()
            || state.get_i64_or_zero(&season::state_path(activity, &["match", "bannedUntilTs"])) > phase_now
            || super::simulation::has_current_solo(state, data, activity, version)?)
    };
    match action {
        "inviteRefresh" => {}
        "inviteSwitch" => inbox.entry["closeAccept"] = json!(!accepts(args, INVALID_OPERATION)?),
        "inviteReceive" => {
            let room = some_or!(room.filter(|_| active && inbox.entry["closeAccept"] != true), return Ok(3));
            if unavailable(state)? {
                return Ok(2);
            }
            let from = sender(args)?;
            let cooldown = data.shared["constData"]["invitationSendCd"].i64_or_zero();
            return inbox.receive(
                state, from, room, phase_now, cooldown,
                &["autochess", "inviteIndex", activity], &["autochess", "inviteSendAt", activity, from],
                "卫戍协议邀请序号超限",
            );
        }
        "inviteProcess" => {
            let from = sender(args)?;
            let index = args["fromIdx"].as_i64().or_bad_request("缺少卫戍协议邀请序号")?;
            result = inbox.process(from, index, accepts(args, INVALID_OPERATION)?, |target| {
                Ok(room.is_some() && target.as_str() == room && !unavailable(state)?)
            })?;
        }
        _ => return Err(RuleError::bad_request(INVALID_OPERATION)),
    }
    inbox.save(state)?;
    Ok(result)
}

fn sender(args: &Value) -> RuleResult<&str> {
    args["fromUid"].as_str().filter(|sender| !sender.is_empty()).or_bad_request("缺少卫戍协议邀请者")
}
