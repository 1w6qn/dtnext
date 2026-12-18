//! 基建分享与真实访客命令；由分片候选状态和 OP_SOCIAL_COMMIT 统一提交。
//! 历史 OP_CLUE 仍走旧规则，不能用新分享语义重放历史日志。

use dtnext_rules_core::tables::{CLUE_ROOT_CLASS, CLUE_TABLE};
use crate::ext::{ext_get, ext_get_i64, ext_set};
use crate::RuleError;
use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

/// 返回 None 时交还原社交命令；只接管本轮新增动作及真实访问收件。
pub fn apply(
    state: &mut PlayerState,
    package: &Package,
    uid: &str,
    now: i64,
    action: &str,
    args: &Value,
) -> Result<Option<Value>, RuleError> {
    match action {
        "buildingVisitors" => Ok(Some(crate::meeting_board::building_visitors(state, now))),
        "startShare" => {
            crate::social_credit::refresh_daily(state, package, now)?;
            crate::meeting_board::start_info_share_session(state, package, now)?;
            Ok(Some(Value::Null))
        }
        "shareReward" => {
            crate::social_credit::refresh_daily(state, package, now)?;
            let share = args
                .get("share")
                .and_then(Value::as_i64)
                .ok_or_else(|| RuleError::bad_request("缺少情报分享会话"))?;
            let claimed = crate::meeting_board::claim_info_share_reward(state, package, now, share)?;
            Ok(Some(json!({"claimed":claimed})))
        }
        "receive" if args.get("kind").and_then(Value::as_str) == Some("visit") => {
            receive_visit(state, package, uid, now, args)?;
            Ok(Some(Value::Null))
        }
        _ => Ok(None),
    }
}

fn receive_visit(
    state: &mut PlayerState,
    package: &Package,
    uid: &str,
    now: i64,
    event: &Value,
) -> Result<(), RuleError> {
    let id = event.get("id").and_then(Value::as_str).filter(|id| !id.is_empty())
        .ok_or_else(|| RuleError::bad_request("缺少访问事件标识"))?;
    if ext_get(state, &["socialReceipts", id]).is_some() {
        return Ok(());
    }
    let payload = event.get("payload").unwrap_or(&Value::Null);
    let visitor = payload.get("uid").and_then(Value::as_str)
        .filter(|visitor| !visitor.is_empty() && *visitor != uid)
        .ok_or_else(|| RuleError::bad_request("访问者无效"))?;
    let ts = event.get("ts").and_then(Value::as_i64)
        .filter(|ts| *ts > 0 && *ts <= now)
        .ok_or_else(|| RuleError::bad_request("访问时间无效"))?;
    if let Some(card) = payload.get("boardCard") {
        if crate::reset::game_week_key(ts) < crate::reset::game_week_key(now).saturating_sub(1) {
            return Ok(());
        }
        crate::social_events::prune_board_receipts(state, now)?;
        crate::meeting_board::record_board_visit(state, package, now, ts, visitor, card)?;
    }
    crate::social_credit::refresh_daily(state, package, now)?;
    let previous = ext_get_i64(state, &["socialRelations", "visitors", visitor]).unwrap_or(0);
    ext_set(state, &["socialRelations", "visitors", visitor], json!(previous.max(ts)))?;
    if let Some(slot) = state.object_keys(&["building", "rooms", "MEETING"])
        .and_then(|slots| slots.into_iter().next())
    {
        let share = state.get_i64(&["building", "rooms", "MEETING", &slot, "infoShare", "ts"]).unwrap_or(0);
        let duration = package.root_record(CLUE_TABLE, CLUE_ROOT_CLASS)
            .and_then(|root| root.i64("CommunicationDuration"))
            .filter(|value| *value > 0).unwrap_or(86_400);
        // 原始访问时刻决定会话归属；迟到投递不计入后续新分享。
        if share > 0 && ts < share && ts >= share.saturating_sub(duration)
            && payload.get("share").and_then(Value::as_i64) == Some(share)
        {
            if ext_get_i64(state, &["socialRelations", "shareVisitors", "share"]) != Some(share) {
                ext_set(state, &["socialRelations", "shareVisitors"], json!({"share":share,"visitors":{}}))?;
            }
            let previous = ext_get_i64(state, &["socialRelations", "shareVisitors", "visitors", visitor]).unwrap_or(0);
            ext_set(state, &["socialRelations", "shareVisitors", "visitors", visitor], json!(previous.max(ts)))?;
            let mut visitors = state.get(&["building", "rooms", "MEETING", &slot, "visitedUser"])
                .and_then(|value| value.as_array().cloned()).unwrap_or_default();
            if !visitors.iter().any(|value| value.as_str() == Some(visitor)) {
                visitors.push(json!(visitor));
                state.set_value(&["building", "rooms", "MEETING", &slot, "visitedUser"], Value::Array(visitors))?;
            }
        }
    }
    ext_set(state, &["socialReceipts", id], json!(ts))?;
    Ok(())
}
