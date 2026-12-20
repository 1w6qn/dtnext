use dtnext_state::PlayerState;
use serde_json::{Value, json};

use crate::{
    RuleError,
    ext::{ext_get_i64, ext_set_i64},
};

use super::{Action, EXT, Season, number, string};

const INBOX_LIMIT: usize = 50;
const ROOM_SECONDS: i64 = 15 * 60;

pub(super) fn execute(
    state: &mut PlayerState,
    season: &Season,
    now: i64,
    action: Action,
    args: &Value,
) -> Result<Value, RuleError> {
    let id = season.id.as_str();
    let path = ["invite", "ACTIVITY", id];
    let mut entry = state
        .get(&path)
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    let mut inbox = entry["inviteList"].as_array().cloned().unwrap_or_default();
    inbox.retain(|row| now < season.end && number(row, "ts").saturating_add(ROOM_SECONDS) > now);
    let mut result = 0;
    match action {
        Action::InviteRefresh => {}
        Action::InviteSwitch => {
            entry["closeAccept"] = json!(!operation(args)?);
        }
        Action::InviteReceive => {
            let from = string(args, "fromUid")?;
            let room = string(args, "teamId")?;
            if entry["closeAccept"] == true {
                return Ok(json!({"result":3}));
            }
            let cooldown = number(&season.data["ConstData"], "InvitationSendCd");
            let cooldown_path = [EXT, id, "inviteSendAt", from];
            if ext_get_i64(state, &cooldown_path)
                .is_some_and(|last| last.saturating_add(cooldown) > now)
            {
                return Ok(json!({"result":1}));
            }
            let index = ext_get_i64(state, &[EXT, id, "inviteIndex"])
                .unwrap_or(0)
                .checked_add(1)
                .filter(|index| *index <= i64::from(i32::MAX))
                .ok_or_else(|| RuleError::internal("促融共竞邀请序号超限"))?;
            inbox.retain(|row| row["uid"] != from);
            if inbox.len() >= INBOX_LIMIT {
                return Ok(json!({"result":2}));
            }
            inbox.push(json!({"uid":from,"idx":index,"ts":now,"msg":[room]}));
            ext_set_i64(state, &[EXT, id, "inviteIndex"], index)?;
            ext_set_i64(state, &cooldown_path, now)?;
        }
        Action::InviteProcess => {
            let from = string(args, "fromUid")?;
            let index = args["fromIdx"].as_i64()
                .ok_or_else(|| RuleError::bad_request("缺少邀请序号"))?;
            let accept = operation(args)?;
            if let Some(offset) = inbox
                .iter()
                .position(|row| row["uid"] == from && row["idx"] == index)
            {
                let row = inbox.remove(offset);
                if accept && (args["teamId"].is_null() || args["teamId"] != row["msg"][0]) {
                    result = 2;
                }
            } else {
                result = 2;
            }
        }
        _ => unreachable!("invite action dispatched separately"),
    }
    entry["newInvite"] = json!(!inbox.is_empty());
    entry["inviteList"] = json!(inbox);
    state.set_value(&path, entry)?;
    Ok(if action == Action::InviteRefresh {
        json!({})
    } else {
        json!({"result":result})
    })
}

fn operation(args: &Value) -> Result<bool, RuleError> {
    match args["operate"].as_i64() {
        Some(0) => Ok(false),
        Some(1) => Ok(true),
        _ => Err(RuleError::bad_request("无效的促融共竞邀请操作")),
    }
}
