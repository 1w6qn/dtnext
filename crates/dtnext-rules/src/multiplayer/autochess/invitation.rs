use dtnext_state::PlayerState;
use serde_json::{json, Value};

use super::{season, AutoChessData};
use crate::RuleError;

pub fn execute(
    state: &mut PlayerState,
    data: &AutoChessData,
    activity: &str,
    now: i64,
    action: &str,
    args: &Value,
    room: Option<&str>,
    in_room: bool,
) -> Result<i64, RuleError> {
    let active = data.active_version(now).is_some_and(|(id, _)| id == activity);
    let phase_now = args["phaseNow"].as_i64().unwrap_or(now);
    let path = ["invite", "ACTIVITY", activity];
    let mut entry = state.get(&path).unwrap_or_else(|| json!({"closeAccept":false}));
    let mut inbox = entry["inviteList"].as_array().cloned().unwrap_or_default();
    let ttl = data.shared["constData"]["invitationValidityPeriod"].as_i64()
        .filter(|ttl| *ttl > 0)
        .or_else(|| data.shared["constData"]["matchTimeMax"].as_i64().filter(|ttl| *ttl > 0))
        .unwrap_or(120);
    inbox.retain(|row| active && row["ts"].as_i64().is_some_and(|ts| ts.saturating_add(ttl) > phase_now));
    let mut result = 0;
    let unavailable = |state: &mut PlayerState| -> Result<bool, RuleError> {
        Ok(in_room || season::check_entry(state, activity).is_err()
            || state.get_i64(&season::state_path(activity, &["match", "bannedUntilTs"])).unwrap_or(0) > phase_now
            || super::simulation::solo_blocks_invite(state, data, activity, now)?)
    };
    match action {
        "inviteRefresh" => {}
        "inviteSwitch" => entry["closeAccept"] = json!(!accept(args)?),
        "inviteReceive" => {
            let Some(room) = room.filter(|_| active && entry["closeAccept"] != true) else {
                return Ok(3);
            };
            if unavailable(state)? {
                return Ok(2);
            }
            let from = sender(args)?;
            let cooldown = data.shared["constData"]["invitationSendCd"].as_i64().unwrap_or(0);
            let cooldown_path = ["dnExt", "autochess", "inviteSendAt", activity, from];
            if state.get_i64(&cooldown_path).is_some_and(|ts| ts.saturating_add(cooldown) > phase_now) {
                return Ok(1);
            }
            let counter = ["dnExt", "autochess", "inviteIndex", activity];
            let index = state.get_i64(&counter).unwrap_or(0).checked_add(1)
                .filter(|&index| index <= i64::from(i32::MAX))
                .ok_or_else(|| RuleError::internal("卫戍协议邀请序号超限"))?;
            inbox.retain(|row| row["uid"] != from);
            if inbox.len() >= 50 {
                return Ok(2);
            }
            inbox.push(json!({"uid":from, "idx":index, "ts":phase_now, "msg":[room]}));
            state.set_value(&counter, json!(index))?;
            state.set_value(&cooldown_path, json!(phase_now))?;
        }
        "inviteProcess" => {
            let from = sender(args)?;
            let index = args["fromIdx"].as_i64()
                .ok_or_else(|| RuleError::bad_request("缺少卫戍协议邀请序号"))?;
            let accept = accept(args)?;
            if let Some(i) = inbox.iter().position(|row| row["uid"] == from && row["idx"] == index) {
                let entry = inbox.remove(i);
                if accept && (room.is_none() || entry["msg"][0].as_str() != room || unavailable(state)?) {
                    result = 2;
                }
            } else {
                result = 2;
            }
        }
        _ => return Err(RuleError::bad_request("无效的卫戍协议邀请操作")),
    }
    entry["newInvite"] = json!(!inbox.is_empty());
    entry["inviteList"] = json!(inbox);
    state.set_value(&path, entry)?;
    Ok(result)
}

fn accept(args: &Value) -> Result<bool, RuleError> {
    match args["operate"].as_i64() {
        Some(0) => Ok(false),
        Some(1) => Ok(true),
        _ => Err(RuleError::bad_request("无效的卫戍协议邀请操作")),
    }
}

fn sender(args: &Value) -> Result<&str, RuleError> {
    args["fromUid"].as_str().filter(|sender| !sender.is_empty())
        .ok_or_else(|| RuleError::bad_request("缺少卫戍协议邀请者"))
}
