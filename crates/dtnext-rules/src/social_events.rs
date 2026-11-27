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
fn meeting(state: &mut PlayerState) -> Option<String> {
    state
        .object_keys(&["building", "rooms", "MEETING"])?
        .into_iter()
        .next()
}

pub fn apply(
    state: &mut PlayerState,
    package: &Package,
    uid: &str,
    now: i64,
    action: &str,
    args: &Value,
) -> Result<Value, RuleError> {
    let vote_event = action == "receive"
        && args.get("kind").and_then(Value::as_str) == Some(crate::act20side::VOTE_EVENT_KIND);
    if matches!(action, "gift" | "visit" | "receive") && !vote_event {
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
            crate::meeting_board::visit_building(state, Some(package), now, target)?;
            ext_set(
                state,
                &["socialRelations", "lastVisits", target],
                json!(now),
            )?;
            let share = args.get("share").and_then(Value::as_i64).unwrap_or(0);
            let day = now.saturating_add(14_400).div_euclid(86_400);
            let event = format!("visit:{uid}:{target}:{day}:{share}");
            queue(
                state,
                &event,
                target,
                "visit",
                now,
                json!({"uid":uid,"share":share}),
            )?;
            Ok(json!({"id":event}))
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
                "visit" => {
                    let visitor = text(payload, "uid")?;
                    ext_set(state, &["socialRelations", "visitors", visitor], json!(ts))?;
                    if let Some(slot) = meeting(state) {
                        let share = state
                            .get_i64(&["building", "rooms", "MEETING", &slot, "infoShare", "ts"])
                            .unwrap_or(0);
                        if share > 0 && payload.get("share").and_then(Value::as_i64) == Some(share)
                        {
                            let mut visitors = state
                                .get(&["building", "rooms", "MEETING", &slot, "visitedUser"])
                                .and_then(|v| v.as_array().cloned())
                                .unwrap_or_default();
                            if !visitors.iter().any(|v| v.as_str() == Some(visitor)) {
                                visitors.push(json!(visitor));
                                state.set_value(
                                    &["building", "rooms", "MEETING", &slot, "visitedUser"],
                                    Value::Array(visitors),
                                )?;
                            }
                        }
                    }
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
