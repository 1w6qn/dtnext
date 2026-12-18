//! 收件按事件类型分发。跨玩法投递与社交回执在同一候选态生效。

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::account::social_events::{apply_sender, prune_board_receipts, text};
use crate::ext::{ext_get, ext_set};
use crate::RuleError;

pub fn apply(
    state: &mut PlayerState,
    package: &Package,
    uid: &str,
    now: i64,
    action: &str,
    args: &Value,
) -> Result<Value, RuleError> {
    if action != "receive" {
        return apply_sender(state, package, uid, now, action, args);
    }
    if !matches!(
        args["kind"].as_str(),
        Some(crate::act20side::VOTE_EVENT_KIND | crate::multiplay_v3::LIKE_EVENT)
    ) {
        crate::social_credit::refresh_daily(state, package, now)?;
    }
    let event = text(args, "id")?;
    if ext_get(state, &["socialReceipts", event]).is_some() {
        return Ok(Value::Null);
    }
    let ts = args.get("ts").and_then(Value::as_i64).unwrap_or(now);
    let payload = args.get("payload").unwrap_or(&Value::Null);
    if (event.starts_with("board-visit:") || event.starts_with("board-emoji:"))
        && crate::reset::game_week_key(ts) < crate::reset::game_week_key(now).saturating_sub(1)
    {
        return Ok(Value::Null);
    }
    if event.starts_with("board-visit:") || event.starts_with("board-emoji:") {
        prune_board_receipts(state, now)?;
    }
    match text(args, "kind")? {
        "clue" => {
            if payload
                .get("ts")
                .and_then(Value::as_i64)
                .is_some_and(|end| end > now)
            {
                let constants = crate::clue::load_clue_constants(package);
                state.set_value(&["status", "uid"], json!(uid))?;
                crate::clue::accept_clue_gift(state, &constants, payload, now)?;
            }
        }
        "boardEmoji" => {
            crate::meeting_board::record_board_emoji(
                state,
                now,
                ts,
                text(payload, "uid")?,
                text(payload, "emoji")?,
            )?;
        }
        "assist" => {
            crate::social_credit::record_delivered_assist(state, package, now, ts, text(payload, "event")?)?;
        }
        crate::multiplay_v3::LIKE_EVENT => {
            crate::multiplay_v3::deliver_like(state, package, uid, now, ts, payload)?;
        }
        crate::act20side::VOTE_EVENT_KIND => {
            crate::act20side::receive_exhibition_vote(state, package, text(payload, "activityId")?, now, ts)?;
        }
        _ => return Err(RuleError::bad_request("未知社交投递类型")),
    }
    ext_set(state, &["socialReceipts", event], json!(ts))?;
    Ok(Value::Null)
}
