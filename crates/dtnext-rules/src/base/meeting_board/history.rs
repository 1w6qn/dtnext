//! 跨玩家到访与表情留言；使用国服周一 04:00 边界，保留本周及上周。
use super::{
    BoardContent, CLUE_ROOT_CLASS, CLUE_TABLE, load_meeting_board_constants, meeting_slot,
};
use crate::{
    RuleError,
    ext::{ext_get, ext_set},
};
use crate::reset::{game_day_key, game_week_key};
use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const HISTORY: &[&str] = &["meetingBoard", "history"];

#[derive(Default, Deserialize, Serialize)]
struct Week {
    total: i64,
    days: BTreeMap<i64, i64>,
    visitors: Vec<Visitor>,
    credit_visits: BTreeMap<i64, Vec<String>>,
    #[serde(default)]
    claimed: i64,
}

#[derive(Deserialize, Serialize)]
struct Visitor {
    uid: String,
    card: Value,
    last_visit: i64,
    count: i64,
    #[serde(default)]
    emoji: String,
    #[serde(default)]
    emoji_at: i64,
}

type History = BTreeMap<i64, Week>;

fn load(state: &mut PlayerState) -> History {
    ext_get(state, HISTORY)
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}
fn save(state: &mut PlayerState, history: History) -> Result<(), RuleError> {
    ext_set(
        state,
        HISTORY,
        serde_json::to_value(history).map_err(|e| RuleError::internal(e.to_string()))?,
    )?;
    Ok(())
}
fn limit(pkg: &Package, name: &str) -> usize {
    pkg.root_record(CLUE_TABLE, CLUE_ROOT_CLASS)
        .and_then(|row| row.table("MessageLeaveBoardConstData"))
        .and_then(|row| row.i64(name))
        .filter(|v| (1..=100).contains(v))
        .unwrap_or(10) as usize
}
fn credit_amounts(row: &Week, pkg: Option<&Package>) -> (i64, i64) {
    let cfg = pkg.map(load_meeting_board_constants).unwrap_or_default();
    let earned = (row.credit_visits.values().map(Vec::len).sum::<usize>() as i64)
        .saturating_mul(cfg.visitor_bonus)
        .min(cfg.visitor_bonus_limit);
    (earned.saturating_sub(row.claimed).max(0), earned)
}

pub(crate) fn visitor_card(state: &mut PlayerState, uid: &str) -> Value {
    let text = |state: &mut PlayerState, key| {
        state
            .get(&["status", key])
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default()
    };
    let nick = match state.get(&["status", "nickNumber"]) {
        Some(Value::String(value)) => value,
        Some(Value::Number(value)) => value.to_string(),
        _ => String::new(),
    };
    let avatar = state.get(&["status", "avatar"]).unwrap_or(Value::Null);
    let skin = state
        .get(&["nameCardStyle", "skin", "selected"])
        .unwrap_or_else(|| json!(""));
    let template = skin
        .as_str()
        .and_then(|key| state.get_i64(&["nameCardStyle", "skin", "tmpl", key]))
        .unwrap_or(0);
    let info = meeting_slot(state)
        .and_then(|slot| state.get_i64(&["building", "rooms", "MEETING", &slot, "infoShare", "ts"]))
        .unwrap_or(0);
    json!({
        "uid": uid, "nickName": text(state, "nickName"), "nickNumber": nick,
        "avatar": avatar, "secretary": text(state, "secretary"),
        "secretarySkinId": text(state, "secretarySkinId"),
        "secretarySkinSp": state.get(&["status","secretarySkinSp"]).is_some_and(|v| v.as_bool().unwrap_or(v.as_i64()==Some(1))),
        "nameCardSkin": skin.as_str().unwrap_or_default(), "nameCardSkinTmpl": template,
        "level": state.get_i64(&["status","level"]).unwrap_or(0), "infoShare": info
    })
}

pub(crate) fn visit(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    ts: i64,
    uid: &str,
    card: &Value,
) -> Result<(), RuleError> {
    let Some(slot) = meeting_slot(state) else {
        return Ok(());
    };
    if ts > now || game_week_key(ts) < game_week_key(now).saturating_sub(1) {
        return Ok(());
    }
    let mut leave = super::read_leave(state, &slot).unwrap_or_else(super::default_message_leave);
    if leave["lastVisitTs"].as_i64().is_none_or(|last| last < ts) {
        leave["lastVisitTs"] = json!(ts);
        super::store_leave(state, &slot, &leave)?;
    }
    let mut history = load(state);
    history.retain(|w, _| *w >= game_week_key(now).saturating_sub(1) && *w <= game_week_key(now));
    let current = history.entry(game_week_key(ts)).or_default();
    current.total = current.total.saturating_add(1);
    let daily = current.days.entry(game_day_key(ts)).or_default();
    *daily = daily.saturating_add(1);
    let cfg = load_meeting_board_constants(pkg);
    if cfg.visitor_bonus > 0
        && (current.credit_visits.values().map(Vec::len).sum::<usize>() as i64)
            .saturating_mul(cfg.visitor_bonus)
            < cfg.visitor_bonus_limit
    {
        let credited = current.credit_visits.entry(game_day_key(ts)).or_default();
        if !credited.iter().any(|who| who == uid) {
            credited.push(uid.to_string());
        }
    }
    if let Some(row) = current.visitors.iter_mut().find(|v| v.uid == uid) {
        row.count = row.count.saturating_add(1);
        if ts >= row.last_visit {
            row.last_visit = ts;
            if card.is_object() {
                row.card = card.clone();
            }
        }
    } else if current.visitors.len() < limit(pkg, "VisitorToWeek") {
        current.visitors.push(Visitor {
            uid: uid.to_string(),
            card: card
                .as_object()
                .map(|_| card.clone())
                .unwrap_or_else(|| json!({"uid":uid})),
            last_visit: ts,
            count: 1,
            emoji: String::new(),
            emoji_at: 0,
        });
    }
    if let Some(current) = history.get(&game_week_key(now)) {
        let (available, earned) = credit_amounts(current, Some(pkg));
        if !leave["sp"].is_object() {
            leave["sp"] = super::default_message_leave()["sp"].clone();
        }
        leave["sp"]["thisWeek"] = json!(available);
        leave["sp"]["thisWeekSum"] = json!(earned);
        super::store_leave(state, &slot, &leave)?;
    }
    save(state, history)
}

pub(crate) fn emoji(
    state: &mut PlayerState,
    now: i64,
    ts: i64,
    uid: &str,
    emoji: &str,
) -> Result<(), RuleError> {
    if ts > now || game_week_key(ts) != game_week_key(now) {
        return Ok(());
    }
    let mut history = load(state);
    if let Some(row) = history
        .get_mut(&game_week_key(ts))
        .and_then(|week| week.visitors.iter_mut().find(|r| r.uid == uid))
    {
        if ts >= row.emoji_at {
            row.emoji = emoji.to_string();
            row.emoji_at = ts;
            save(state, history)?;
        }
    }
    Ok(())
}

pub(crate) fn emote_time(pkg: &Package) -> i64 {
    pkg.root_record(super::BUILDING_TABLE, super::BUILDING_ROOT_CLASS)
        .and_then(|root| root.i64("MeetingMessageBoardEmoteTime"))
        .filter(|n| *n > 0)
        .unwrap_or(10)
}

pub(crate) fn decorate(
    state: &mut PlayerState,
    pkg: Option<&Package>,
    now: i64,
    board: &mut BoardContent,
) {
    let history = load(state);
    let current = history.get(&game_week_key(now));
    let previous = history.get(&game_week_key(now).saturating_sub(1));
    if !history.is_empty() {
        board.weekly_visit = current.map_or(0, |w| w.total);
        board.last_week_visit = previous.map_or(0, |w| w.total);
        board.current_credit = Some(current.map_or((0, 0), |w| credit_amounts(w, pkg)));
    }
    if let Some(current) = current {
        let today = game_day_key(now);
        board.today_visit = current.days.get(&today).copied().unwrap_or(0);
        board.this_week = current
            .visitors
            .iter()
            .map(|v| {
                let mut data = v.card.clone();
                data["lastVisitTs"] = json!(v.last_visit);
                data["visitCount"] = json!(v.count);
                data["emoji"] = json!(v.emoji);
                data["recentVisited"] = ext_get(state, &["socialRelations", "lastVisits", &v.uid])
                    .and_then(|ts| ts.as_i64())
                    .is_some_and(|ts| game_day_key(ts) == today)
                    .into();
                data
            })
            .collect();
    }
    if let Some(last) = previous {
        board.history_credit = credit_amounts(last, pkg).0;
        board.last_week = last
            .visitors
            .iter()
            .take(pkg.map_or(10, |p| limit(p, "VisitorPreWeek")))
            .map(|v| {
                let mut card = public_card(&v.card, false);
                card["lastVisitTs"] = json!(v.last_visit);
                card
            })
            .collect();
    }
    board.last_week_sp_reward = board
        .last_week_sp_reward
        .saturating_add(board.history_credit);
}

pub fn public_card(card: &Value, with_level: bool) -> Value {
    let mut out = serde_json::Map::new();
    for field in [
        "uid",
        "nickName",
        "nickNumber",
        "avatar",
        "secretary",
        "secretarySkinId",
        "secretarySkinSp",
        "lastVisitTs",
    ] {
        if let Some(value) = card.get(field) {
            out.insert(field.to_string(), value.clone());
        }
    }
    if with_level {
        out.insert(
            "level".to_string(),
            card.get("level").cloned().unwrap_or_else(|| json!(0)),
        );
    }
    Value::Object(out)
}

pub(crate) fn claim(
    state: &mut PlayerState,
    pkg: Option<&Package>,
    which_week: i64,
) -> Result<i64, RuleError> {
    let mut history = load(state);
    let Some(row) = history.get_mut(&which_week) else {
        return Ok(0);
    };
    let (remaining, _) = credit_amounts(row, pkg);
    if remaining > 0 {
        row.claimed = row.claimed.saturating_add(remaining);
        save(state, history)?;
    }
    Ok(remaining)
}
