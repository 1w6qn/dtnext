use dtnext_rules_core::prelude::*;
use crate::multiplayer::invite::{Inbox, accepts};
use super::{Action, EXT, Season, number, string};

const ROOM_SECONDS: i64 = 15 * 60;
const INVALID_OPERATION: &str = "无效的促融共竞邀请操作";

pub(super) fn execute(
    state: &mut PlayerState,
    season: &Season,
    now: i64,
    action: Action,
    args: &Value,
) -> RuleResult<Value> {
    let id = season.id.as_str();
    let mut inbox = Inbox::load(
        state, id, |entry| entry.filter(Value::is_object).unwrap_or_else(|| json!({})),
        |row| now <= season.end && number(row, "ts").saturating_add(ROOM_SECONDS) > now,
    );
    let mut result = 0;
    match action {
        Action::InviteRefresh => {}
        Action::InviteSwitch => inbox.entry["closeAccept"] = json!(!accepts(args, INVALID_OPERATION)?),
        Action::InviteReceive => {
            let from = string(args, "fromUid")?;
            let room = string(args, "teamId")?;
            if inbox.entry["closeAccept"] == true {
                return Ok(json!({"result":3}));
            }
            let cooldown = number(&season.data["ConstData"], "InvitationSendCd");
            let result = inbox.receive(
                state, from, room, now, cooldown, &[EXT, id, "inviteIndex"], &[EXT, id, "inviteSendAt", from],
                "促融共竞邀请序号超限",
            )?;
            return Ok(json!({"result":result}));
        }
        Action::InviteProcess => {
            let from = string(args, "fromUid")?;
            let index = args["fromIdx"].as_i64().or_bad_request("缺少邀请序号")?;
            result = inbox.process(from, index, accepts(args, INVALID_OPERATION)?, |target| {
                Ok(!args["teamId"].is_null() && args["teamId"] == *target)
            })?;
        }
        _ => unreachable!("invite action dispatched separately"),
    }
    inbox.save(state)?;
    Ok(if action == Action::InviteRefresh { json!({}) } else { json!({"result":result}) })
}
