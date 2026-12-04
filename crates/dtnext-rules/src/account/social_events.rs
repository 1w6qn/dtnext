//! 社交跨玩家命令：纯规则计算；分片以同一 WAL 提交源变更及待投递记录。
use crate::{
    ext::{ext_get, ext_remove, ext_set},
    RuleError,
};
use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

fn text<'a>(v: &'a Value, k: &str) -> Result<&'a str, RuleError> {
    v.get(k)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| RuleError::bad_request(format!("缺少社交字段: {k}")))
}
pub(crate) fn queue(
    state: &mut PlayerState,
    id: &str,
    target: &str,
    kind: &str,
    now: i64,
    payload: Value,
) -> Result<(), RuleError> {
    ext_set(
        state,
        &["socialOutbox", id],
        json!({"id":id,"target":target,"kind":kind,"ts":now,"payload":payload}),
    )?;
    Ok(())
}
pub(crate) fn prune_board_receipts(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    let current_day = crate::reset::game_day_key(now);
    if ext_get(state,&["meetingBoard","receiptPruneDay"]).and_then(|v| v.as_i64()) != Some(current_day) {
        if let Some(Value::Object(mut receipts)) = ext_get(state,&["socialReceipts"]) {
            receipts.retain(|id,logged| {
                if !id.starts_with("board-visit:") && !id.starts_with("board-emoji:") { return true; }
                logged.as_i64().is_none_or(|at| crate::meeting_board::board_week(at) >= crate::meeting_board::board_week(now).saturating_sub(1))
            });
            ext_set(state,&["socialReceipts"],Value::Object(receipts))?;
        }
        ext_set(state,&["meetingBoard","receiptPruneDay"],json!(current_day))?;
    }
    Ok(())
}

pub fn apply(
    state: &mut PlayerState,
    package: &Package,
    uid: &str,
    now: i64,
    action: &str,
    args: &Value,
) -> Result<Value, RuleError> {
    let activity_event = action == "receive" && matches!(args["kind"].as_str(),
        Some(crate::act20side::VOTE_EVENT_KIND | crate::multiplay_v3::LIKE_EVENT));
    if matches!(action, "gift" | "visit" | "receive") && !activity_event {
        crate::social_credit::refresh_daily(state, package, now)?;
    }
    match action {
        "refresh" => {
            crate::social_credit::refresh_daily(state, package, now)?;
            Ok(Value::Null)
        }
        "flag" => {
            let flag = args
                .get("hasRequest")
                .and_then(Value::as_bool)
                .ok_or_else(|| RuleError::bad_request("缺少申请状态"))?;
            state.set_i64(&["pushFlags", "hasFriendRequest"], i64::from(flag))?;
            Ok(Value::Null)
        }
        "ack" => {
            let id = text(args, "id")?;
            ext_remove(state, &["socialOutbox", id])?;
            Ok(Value::Null)
        }
        "gift" => {
            let target = text(args, "target")?;
            if target == uid {
                return Err(RuleError::bad_request("不能向自己赠送线索"));
            }
            if crate::accrue::building_clock(state).is_some() {
                crate::accrue::accrue_building_outputs_to(state, Some(package), now)?;
            }
            state.set_value(&["status", "uid"], json!(uid))?;
            let constants = crate::clue::load_clue_constants(package);
            let manual = args.get("manual").and_then(Value::as_bool).unwrap_or(true);
            let id = match args
                .get("clueId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                Some(id) => id.to_string(),
                None if !manual => crate::clue::first_giftable_clue_id(state, now)
                    .ok_or_else(|| RuleError::bad_request("没有可赠送线索"))?,
                None => return Err(RuleError::bad_request("未选择赠送线索")),
            };
            let sender_uid = uid
                .parse::<i32>()
                .ok()
                .filter(|uid| *uid > 0)
                .ok_or_else(|| RuleError::bad_request("线索赠送者不符合原生账号类型"))?;
            let mut gift = crate::clue::prepare_clue_gift(
                state,
                &constants,
                Some(package),
                &id,
                target,
                now,
                manual,
            )?;
            gift["uid"] = json!(sender_uid);
            gift["name"] = json!(state.get_str(&["status", "nickName"]).unwrap_or_default());
            gift["nickNum"] = match state.get(&["status", "nickNumber"]) {
                Some(Value::String(number)) => json!(number),
                Some(Value::Number(number)) => json!(number.to_string()),
                _ => json!(""),
            };
            let event = format!("clue:{uid}:{target}:{id}");
            // 玩家各自生成的裸 id 可能相同；接收盒 id 必须在跨玩家投递后仍唯一且稳定。
            gift["id"] = json!(event);
            queue(state, &event, target, "clue", now, gift)?;
            Ok(json!({"id":event}))
        }
        "visit" => {
            let target = text(args, "target")?;
            let before = state.get_i64(&["status", "socialPoint"]).unwrap_or(0);
            let visit = crate::meeting_board::visit_building(state, Some(package), now, target)?;
            let awarded = visit.social_point.saturating_sub(before).max(0);
            ext_set(
                state,
                &["socialRelations", "lastVisits", target],
                json!(now),
            )?;
            let share = args.get("share").and_then(Value::as_i64).unwrap_or(0);
            let card = crate::meeting_board::visitor_card(state, uid);
            let event = format!("board-visit:{uid}:{target}:{now}");
            queue(
                state,
                &event,
                target,
                "visit",
                now,
                json!({"uid":uid,"share":share,"boardCard": card}),
            )?;
            Ok(json!({"id":event,"awarded":awarded}))
        }
        "boardEmoji" => {
            let target = text(args, "target")?;
            let emoji = text(args, "emoji")?;
            if emoji.len() > 96 || !emoji.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')) {
                return Err(RuleError::bad_request("无效会客室表情 ID"));
            }
            if let Some(required) = args["unlockItems"].as_array().filter(|items| !items.is_empty()) {
                let owned = state.get(&["emoticon","unlockTheme"]).unwrap_or(Value::Null);
                if !owned.as_array().is_some_and(|owned| required.iter().any(|item| owned.contains(item))) {
                    return Err(RuleError::bad_request("表情套组尚未解锁"));
                }
            }
            let last_visit = ext_get(state, &["socialRelations","lastVisits",target]).and_then(|v|v.as_i64());
            if target == uid || last_visit.is_none_or(|v| v > now || crate::meeting_board::board_week(v) != crate::meeting_board::board_week(now)) {
                return Err(RuleError::bad_request("请先拜访该好友的会客室"));
            }
            let path = ["meetingBoard","nextEmoji",target];
            let next = ext_get(state,&path).and_then(|v| v.as_i64()).unwrap_or(0);
            if now < next { return Ok(json!({"nextTs":next})); }
            let next = now.saturating_add(crate::meeting_board::emote_time(package));
            let id = format!("board-emoji:{uid}:{target}:{now}");
            queue(state,&id,target,"boardEmoji",now,json!({"uid":uid,"emoji":emoji}))?;
            ext_set(state,&path,json!(next))?;
            Ok(json!({"nextTs":next}))
        }
        "assist" => {
            let event = text(args, "event")?;
            crate::social_credit::record_assist_use(state, package, now, event)?;
            ext_set(state, &["socialAssistLastBattle"], json!(event))?;
            if let Some(target) = args
                .get("target")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty() && *s != uid)
            {
                queue(
                    state,
                    &format!("assist:{uid}:{event}"),
                    target,
                    "assist",
                    now,
                    json!({"event":format!("{uid}:{event}")}),
                )?;
            }
            Ok(Value::Null)
        }
        "assistBind" => {
            let battle = text(args, "battleId")?;
            ext_set(state, &["socialAssist", battle], args.clone())?;
            Ok(Value::Null)
        }
        "receive" => {
            let event = text(args, "id")?;
            if ext_get(state, &["socialReceipts", event]).is_some() {
                return Ok(Value::Null);
            }
            let ts = args.get("ts").and_then(Value::as_i64).unwrap_or(now);
            let payload = args.get("payload").unwrap_or(&Value::Null);
            if (event.starts_with("board-visit:") || event.starts_with("board-emoji:"))
                && crate::meeting_board::board_week(ts) < crate::meeting_board::board_week(now).saturating_sub(1) {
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
                    crate::meeting_board::record_board_emoji(state, now, ts, text(payload,"uid")?, text(payload,"emoji")?)?;
                }
                "assist" => {
                    crate::social_credit::record_delivered_assist(
                        state,
                        package,
                        now,
                        ts,
                        text(payload, "event")?,
                    )?;
                }
                crate::multiplay_v3::LIKE_EVENT => {
                    crate::multiplay_v3::deliver_like(state, package, uid, now, ts, payload)?;
                }
                crate::act20side::VOTE_EVENT_KIND => {
                    crate::act20side::receive_exhibition_vote(
                        state,
                        package,
                        text(payload, "activityId")?,
                        now,
                        ts,
                    )?;
                }
                _ => return Err(RuleError::bad_request("未知社交投递类型")),
            }
            ext_set(state, &["socialReceipts", event], json!(ts))?;
            Ok(Value::Null)
        }
        _ => Err(RuleError::bad_request("未知社交命令")),
    }
}
