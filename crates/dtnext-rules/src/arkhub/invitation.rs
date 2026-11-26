use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use super::{invalid, write, ACTIVITY_ID};
use crate::RuleError;

const PATH: &[&str] = &["invite", "ACTIVITY", ACTIVITY_ID];
const GRANTS: &[&str] = &["dnExt", "arkhub", "acceptedInvitations"];
const MAX_INVITATIONS: usize = 50;

pub(super) fn execute(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    action: &str,
    args: &Value,
) -> Result<Value, RuleError> {
    let constants = package
        .and_then(super::configuration)
        .and_then(|row| row.table("ConstData"));
    let ttl = constants
        .and_then(|row| row.i64("InvitationValidityPeriod"))
        .filter(|&n| n > 0)
        .unwrap_or(180);
    let cooldown = constants
        .and_then(|row| row.i64("InvitationSendCd"))
        .filter(|&n| n > 0)
        .unwrap_or(10);
    let from = args["fromUid"].as_str().unwrap_or_default();
    if matches!(action, "receiveHallInvite" | "processHallInvite")
        && (from.is_empty() || from.len() > 64)
    {
        return Err(invalid());
    }
    let mut entry = state.get(PATH).unwrap_or_else(|| json!({}));
    let mut list = entry["inviteList"].as_array().cloned().unwrap_or_default();
    list.retain(|row| {
        row["ts"]
            .as_i64()
            .is_some_and(|ts| ts > now.saturating_sub(ttl))
    });
    let mut grants = state
        .get(GRANTS)
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    grants.retain(|_, grant| {
        grant["expires"]
            .as_i64()
            .is_some_and(|expires| expires > now)
    });
    let mut result = json!({"result": 0});
    match action {
        "refreshHallInvites" => {}
        "receiveHallInvite" => {
            if entry["closeAccept"] == true
                || list.iter().any(|row| {
                    row["uid"] == from
                        && row["ts"]
                            .as_i64()
                            .is_some_and(|ts| ts > now.saturating_sub(cooldown))
                })
            {
                return Ok(json!({"result": 1}));
            }
            let room = args["roomId"]
                .as_u64()
                .and_then(|id| u32::try_from(id).ok())
                .filter(|&id| id > 0)
                .ok_or_else(invalid)?;
            let idx = i64::from(room & i32::MAX as u32);
            list.retain(|row| row["uid"] != from);
            if list.len() >= MAX_INVITATIONS {
                list.remove(0);
            }
            list.push(json!({"uid": from, "idx": idx, "ts": now, "msg": [room.to_string()]}));
        }
        "processHallInvite" => {
            let idx = args["index"].as_i64().ok_or_else(invalid)?;
            if let Some(index) = list
                .iter()
                .position(|row| row["uid"] == from && row["idx"] == idx)
            {
                let row = list.remove(index);
                if args["accept"] == true {
                    let room = row["msg"][0].as_str().ok_or_else(invalid)?;
                    if grants.len() >= MAX_INVITATIONS && !grants.contains_key(room) {
                        if let Some(first) = grants
                            .iter()
                            .min_by_key(|(_, grant)| grant["expires"].as_i64())
                            .map(|(key, _)| key.clone())
                        {
                            grants.remove(&first);
                        }
                    }
                    grants.insert(
                        room.to_owned(),
                        json!({"uid": from, "expires": row["ts"].as_i64().unwrap_or(now).saturating_add(ttl)}),
                    );
                }
            } else {
                result["result"] = json!(2);
            }
        }
        "joinInvitedHall" => {
            let room = args["roomId"].as_u64().ok_or_else(invalid)?.to_string();
            if let Some(grant) = grants.remove(&room) {
                result["accepted"] = json!(true);
                result["fromUid"] = grant["uid"].clone();
            } else {
                result["accepted"] = json!(false);
            }
        }
        _ => return Err(invalid()),
    }
    entry["newInvite"] = json!(!list.is_empty());
    entry["inviteList"] = json!(list);
    write(state, PATH, entry)?;
    write(state, GRANTS, Value::Object(grants))?;
    Ok(result)
}
