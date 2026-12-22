//! 跨玩家到访与表情留言；使用国服周一 04:00 边界，保留本周及上周。
use super::{
    BoardContent, CLUE_ROOT_CLASS, CLUE_TABLE, MeetingBoardConstants, load_meeting_board_constants,
    meeting_slot, set_weekly_credit,
};
use crate::{
    ext::{ext_get, ext_read, ext_write},
};
use crate::reset::{game_day_key, game_week_key};
use dtnext_rules_core::prelude::*;
use serde::{Deserialize, Serialize};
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

fn load(state: &mut PlayerState) -> RuleResult<History> {
    Ok(ext_read(state, HISTORY)?.unwrap_or_default())
}

fn limit(pkg: &Package, name: &str) -> Option<usize> {
    pkg.root_record(CLUE_TABLE, CLUE_ROOT_CLASS)?
        .table("MessageLeaveBoardConstData")?.i64(name)
        .filter(|v| (1..=100).contains(v)).map(|v| v as usize)
}

impl Week {
    fn earned(&self, cfg: &MeetingBoardConstants) -> i64 {
        (self.credit_visits.values().map(Vec::len).sum::<usize>() as i64)
            .saturating_mul(cfg.visitor_bonus)
            .min(cfg.visitor_bonus_limit)
    }

    fn credit_amounts(&self, cfg: &MeetingBoardConstants) -> (i64, i64) {
        let earned = self.earned(cfg);
        (earned.saturating_sub(self.claimed).max(0), earned)
    }
}

pub fn visitor_card(state: &mut PlayerState, uid: &str) -> Value {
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

pub fn visit(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    ts: i64,
    uid: &str,
    card: &Value,
) -> RuleResult {
    let slot = some_or!(meeting_slot(state), return Ok(()));
    let week = game_week_key(now);
    let day = game_day_key(ts);
    let mut history = load(state)?;
    history.retain(|w, _| *w >= week.saturating_sub(1) && *w <= week);
    let current = history.entry(game_week_key(ts)).or_default();
    current.total = current.total.saturating_add(1);
    let daily = current.days.entry(day).or_default();
    *daily = daily.saturating_add(1);
    let cfg = load_meeting_board_constants(pkg);
    if cfg.as_ref().is_some_and(|cfg| cfg.visitor_bonus > 0 && current.earned(cfg) < cfg.visitor_bonus_limit) {
        let credited = current.credit_visits.entry(day).or_default();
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
    } else if limit(pkg, "VisitorToWeek").is_some_and(|max| current.visitors.len() < max) {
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
    let mut leave = super::read_leave(state, &slot).unwrap_or_else(super::default_message_leave);
    let newer = leave["lastVisitTs"].as_i64().is_none_or(|last| last < ts);
    if newer {
        leave["lastVisitTs"] = json!(ts);
    }
    let this_week = history.get(&week);
    if let (Some(current), Some(cfg)) = (this_week, cfg.as_ref()) {
        set_weekly_credit(&mut leave, current.credit_amounts(cfg));
    }
    if newer || this_week.is_some() {
        super::store_leave(state, &slot, &leave)?;
    }
    ext_write(state, HISTORY, &history)?;
    Ok(())
}

pub fn emoji(state: &mut PlayerState, now: i64, ts: i64, uid: &str, emoji: &str) -> RuleResult {
    if ts > now || game_week_key(ts) != game_week_key(now) {
        return Ok(());
    }
    let mut history = load(state)?;
    if let Some(row) = history
        .get_mut(&game_week_key(ts))
        .and_then(|week| week.visitors.iter_mut().find(|r| r.uid == uid))
    {
        if ts >= row.emoji_at {
            row.emoji = emoji.to_string();
            row.emoji_at = ts;
            ext_write(state, HISTORY, &history)?;
        }
    }
    Ok(())
}

pub fn emote_time(pkg: &Package) -> RuleResult<i64> {
    pkg.root_record(super::BUILDING_TABLE, super::BUILDING_ROOT_CLASS)
        .and_then(|root| root.i64("MeetingMessageBoardEmoteTime"))
        .filter(|n| *n > 0)
        .or_internal("内容包缺少会客室留言冷却时间")
}

pub(crate) fn decorate(
    state: &mut PlayerState,
    pkg: Option<&Package>,
    now: i64,
    board: &mut BoardContent,
) -> RuleResult {
    let history = load(state)?;
    if history.is_empty() {
        return Ok(());
    }
    let cfg = pkg.and_then(load_meeting_board_constants);
    let week = game_week_key(now);
    let current = history.get(&week);
    let previous = history.get(&week.saturating_sub(1));
    board.weekly_visit = current.map_or(0, |w| w.total);
    board.last_week_visit = previous.map_or(0, |w| w.total);
    board.current_credit = cfg.as_ref().map(|cfg| current.map_or((0, 0), |w| w.credit_amounts(cfg)));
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
        if let Some(cfg) = cfg.as_ref() { board.history_credit = last.credit_amounts(cfg).0; }
        if let Some(max) = pkg.and_then(|pkg| limit(pkg, "VisitorPreWeek")) {
            board.last_week = last.visitors.iter().take(max).map(|v| {
                let mut card = public_card(&v.card, false);
                card["lastVisitTs"] = json!(v.last_visit);
                card
            }).collect();
        }
    }
    board.last_week_sp_reward = board
        .last_week_sp_reward
        .saturating_add(board.history_credit);
    Ok(())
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
) -> RuleResult<i64> {
    let mut history = load(state)?;
    let row = some_or!(history.get_mut(&which_week), return Ok(0));
    let Some(cfg) = pkg.and_then(load_meeting_board_constants) else { return Ok(0); };
    let (remaining, _) = row.credit_amounts(&cfg);
    if remaining > 0 {
        row.claimed = row.claimed.saturating_add(remaining);
        ext_write(state, HISTORY, &history)?;
    }
    Ok(remaining)
}
