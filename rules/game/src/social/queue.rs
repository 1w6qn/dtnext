use dtnext_rules_core::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use crate::{
    ext::{ext_get, ext_remove, ext_set},
    RuleError,
};

pub(crate) fn text<'a>(v: &'a Value, k: &str) -> RuleResult<&'a str> {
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
) -> RuleResult {
    ext_set(
        state,
        &["socialOutbox", id],
        json!({"id":id,"target":target,"kind":kind,"ts":now,"payload":payload}),
    )?;
    Ok(())
}
pub(crate) fn prune_board_receipts(state: &mut PlayerState, now: i64) -> RuleResult {
    let current_day = crate::reset::game_day_key(now);
    if ext_get(state,&["meetingBoard","receiptPruneDay"]).and_then(|v| v.as_i64()) != Some(current_day) {
        if let Some(Value::Object(mut receipts)) = ext_get(state,&["socialReceipts"]) {
            receipts.retain(|id,logged| {
                if !id.starts_with("board-visit:") && !id.starts_with("board-emoji:") { return true; }
                logged.as_i64().is_none_or(|at| crate::reset::game_week_key(at) >= crate::reset::game_week_key(now).saturating_sub(1))
            });
            ext_set(state,&["socialReceipts"],Value::Object(receipts))?;
        }
        ext_set(state,&["meetingBoard","receiptPruneDay"],json!(current_day))?;
    }
    Ok(())
}

// 先让尽可能多的好友各收到一份，再把剩余阵营分给仍缺少它们的好友。
fn auto_gifts(
    clues: Vec<(String, String)>,
    holdings: BTreeMap<String, BTreeSet<String>>,
    sent: &BTreeMap<String, BTreeSet<String>>,
) -> Vec<(String, String)> {
    fn assign(
        clue: usize,
        eligible: &[Vec<usize>],
        assigned: &mut [Option<usize>],
        visited: &mut [bool],
    ) -> bool {
        for &peer in &eligible[clue] {
            if visited[peer] { continue; }
            visited[peer] = true;
            if let Some(other) = assigned[peer] {
                if !assign(other, eligible, assigned, visited) { continue; }
            }
            assigned[peer] = Some(clue);
            return true;
        }
        false
    }

    let mut peers: Vec<_> = holdings.into_iter().collect();
    peers.sort_by_key(|(uid, _)| sent.get(uid).map_or(0, BTreeSet::len));
    let eligible: Vec<Vec<usize>> = clues.iter().map(|(_, ty)| {
        peers.iter().enumerate().filter_map(|(i, (uid, held))| {
            (!held.contains(ty) && !sent.get(uid).is_some_and(|types| types.contains(ty)))
                .then_some(i)
        }).collect()
    }).collect();
    let mut assigned = vec![None; peers.len()];
    for i in 0..clues.len() {
        assign(i, &eligible, &mut assigned, &mut vec![false; peers.len()]);
    }
    let mut targets = vec![None; clues.len()];
    let mut delivered = vec![BTreeSet::new(); peers.len()];
    for (peer, clue) in assigned.into_iter().enumerate() {
        if let Some(i) = clue {
            targets[i] = Some(peer);
            delivered[peer].insert(clues[i].1.clone());
        }
    }
    clues.into_iter().enumerate().filter_map(|(i, (id, ty))| {
        let peer = targets[i].or_else(|| eligible[i].iter().copied()
            .filter(|&p| !delivered[p].contains(&ty))
            .min_by_key(|&p| delivered[p].len()))?;
        delivered[peer].insert(ty);
        Some((id, peers[peer].0.clone()))
    }).collect()
}

pub(crate) fn apply_sender(
    state: &mut PlayerState,
    package: &Package,
    uid: &str,
    now: i64,
    action: &str,
    args: &Value,
) -> RuleResult<Value> {
    if matches!(action, "gift" | "visit") {
        crate::credit_shop::settle_daily_carryover(state, package, now)?;
        crate::social_credit::refresh_daily(state, package, now)?;
    }
    match action {
        "ack" => {
            let id = text(args, "id")?;
            ext_remove(state, &["socialOutbox", id])?;
            Ok(Value::Null)
        }
        "gift" => {
            if crate::accrue::building_clock(state).is_some() {
                crate::accrue::accrue_building_outputs_to(state, Some(package), now)?;
            }
            state.set_value(&["status", "uid"], json!(uid))?;
            let constants = crate::clue::load_clue_constants(package)?;
            let mut sent = crate::social_profile::sent_clue_types(state, now)?;
            let plan = if let Some(holdings) = args.get("holdings") {
                auto_gifts(
                    crate::clue::duplicate_giftable_clues(state, now),
                    serde_json::from_value(holdings.clone())?,
                    &sent,
                )
            } else {
                vec![(text(args, "clueId")?.to_owned(), text(args, "target")?.to_owned())]
            };
            if plan.is_empty() {
                return Ok(json!({"count":0, "soptAdd":0}));
            }
            let sender_uid = uid.parse::<i32>().ok().filter(|uid| *uid > 0)
                .or_bad_request("线索赠送者不符合原生账号类型")?;
            let name = crate::social_profile::nickname(state);
            let number = crate::social_profile::nickname_number(state);
            let count = plan.len() as i64;
            for (id, target) in plan {
                let mut gift = crate::clue::prepare_clue_gift(
                    state, &constants, package, &id, &target, now,
                )?;
                let faction = text(&gift, "type")?.to_owned();
                sent.entry(target.clone()).or_default().insert(faction);
                // 裸线索 ID 由各玩家分别生成，投递 ID 同时用作待领箱 ID 和重试回执。
                let event = format!("clue:{uid}:{target}:{id}");
                gift["id"] = json!(event);
                gift["uid"] = json!(sender_uid);
                gift["name"] = json!(name);
                gift["nickNum"] = json!(number);
                queue(state, &event, &target, "clue", now, gift)?;
            }
            ext_set(state, &["clue", "sent"], json!({
                "day":crate::reset::game_day_key(now), "friends":sent,
            }))?;
            Ok(json!({"count":count, "soptAdd":count * constants.transfer_bonus}))
        }
        "visit" => {
            let target = text(args, "target")?;
            crate::accrue::accrue_building_outputs_to(state, Some(package), now)?;
            let share = args["share"].as_i64().or_bad_request("缺少线索交流时间")?;
            let earlier = args["previousShareVisit"].as_i64().or_bad_request("缺少上次拜访时间")?;
            let awarded = crate::meeting_board::credit_active_share_visit(
                state, package, now, target, share, earlier,
            )?;
            ext_set(
                state,
                &["socialRelations", "lastVisits", target],
                json!(now),
            )?;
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
            if let Some(required) = args["unlockItems"].as_array().filter(|items| !items.is_empty()) {
                let owned = state.get(&["emoticon","unlockTheme"]).unwrap_or(Value::Null);
                if !owned.as_array().is_some_and(|owned| required.iter().any(|item| owned.contains(item))) {
                    return Err(RuleError::bad_request("表情套组尚未解锁"));
                }
            }
            let last_visit = ext_get(state, &["socialRelations","lastVisits",target]).and_then(|v|v.as_i64());
            if last_visit.is_none_or(|v| v > now || crate::reset::game_week_key(v) != crate::reset::game_week_key(now)) {
                return Err(RuleError::bad_request("请先拜访该好友的会客室"));
            }
            let path = ["meetingBoard","nextEmoji",target];
            let next = ext_get(state,&path).and_then(|v| v.as_i64()).unwrap_or(0);
            if now < next { return Ok(json!({"nextTs":next})); }
            let next = now.saturating_add(crate::meeting_board::emote_time(package)?);
            let id = format!("board-emoji:{uid}:{target}:{now}");
            queue(state,&id,target,"boardEmoji",now,json!({"uid":uid,"emoji":emoji}))?;
            ext_set(state,&path,json!(next))?;
            Ok(json!({"nextTs":next}))
        }
        "assist" => {
            let event = text(args, "event")?;
            crate::social_credit::record_assist_use(state, package, now, event)?;
            ext_set(state, &["socialAssistLastBattle"], json!(event))?;
            if let Some(target) = args.field_str("target")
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
        _ => Err(RuleError::bad_request("未知社交命令")),
    }
}
