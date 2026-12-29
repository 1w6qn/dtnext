//! 跨玩家到访与表情留言；使用国服周一 04:00 边界，保留本周及上周。
use super::{
    BoardContent, CLUE_TABLE, MeetingBoardConstants, load_meeting_board_constants,
    meeting_slot,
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
    imported_credit: i64,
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

fn credit_history(state: &mut PlayerState, leave: &Value, now: i64) -> RuleResult<History> {
    let mut history = load(state)?;
    if !history.is_empty() {
        return Ok(history);
    }
    // 导入档没有逐人到访记录，按导入日所属周保留已领和待领，不由信用倒推访客人数。
    let week = game_week_key(crate::reset::imported_day(state)
        .map(crate::reset::game_day_start_from_key).unwrap_or(now));
    for (key, available, sum) in [(week, "thisWeek", "thisWeekSum"), (week - 1, "lastWeek", "lastWeekSum")] {
        let pending = leave["sp"].field_i64(available).unwrap_or(0);
        let claimed = leave["sp"].field_i64(sum).unwrap_or(0);
        if pending > 0 || claimed > 0 {
            history.insert(key, Week {
                imported_credit: pending.saturating_add(claimed), claimed, ..Week::default()
            });
        }
    }
    if !history.is_empty() {
        ext_write(state, HISTORY, &history)?;
    }
    Ok(history)
}

fn limit(pkg: &Package, name: &str) -> Option<usize> {
    pkg.root(CLUE_TABLE)?
        .table("MessageLeaveBoardConstData")?.i64(name)
        .filter(|v| (1..=100).contains(v)).map(|v| v as usize)
}

impl Week {
    fn earned(&self, cfg: &MeetingBoardConstants) -> i64 {
        (self.credit_visits.values().map(Vec::len).sum::<usize>() as i64)
            .saturating_mul(cfg.visitor_bonus)
            .saturating_add(self.imported_credit)
            .min(cfg.visitor_bonus_limit)
    }

    fn pending(&self, cfg: &MeetingBoardConstants) -> i64 {
        self.earned(cfg).saturating_sub(self.claimed).max(0)
    }
}

fn project_credit(history: &History, cfg: &MeetingBoardConstants, week: i64, leave: &mut Value) {
    let credit = |key| history.get(&key).map_or((0, 0), |row| (row.pending(cfg), row.claimed));
    let (current, current_sum) = credit(week);
    let (previous, previous_sum) = credit(week - 1);
    leave["sp"] = json!({
        "thisWeek": current, "thisWeekSum": current_sum,
        "lastWeek": previous, "lastWeekSum": previous_sum,
    });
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
    let mut leave = super::read_leave(state, &slot).unwrap_or_else(super::default_message_leave);
    let mut history = credit_history(state, &leave, now)?;
    history.retain(|w, _| *w >= week.saturating_sub(1) && *w <= week);
    let current = history.entry(game_week_key(ts)).or_default();
    current.total = current.total.saturating_add(1);
    let daily = current.days.entry(day).or_default();
    *daily = daily.saturating_add(1);
    let cfg = load_meeting_board_constants(pkg).or_internal("内容包缺少留言板信用配置")?;
    if cfg.visitor_bonus > 0 && current.earned(&cfg) < cfg.visitor_bonus_limit {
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
    if leave["lastVisitTs"].as_i64().is_none_or(|last| last < ts) {
        leave["lastVisitTs"] = json!(ts);
    }
    project_credit(&history, &cfg, week, &mut leave);
    super::store_leave(state, &slot, &leave)?;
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
    pkg.root(super::BUILDING_TABLE)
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
    let week = game_week_key(now);
    let current = history.get(&week);
    let previous = history.get(&week.saturating_sub(1));
    board.weekly_visit = current.map_or(0, |w| w.total);
    board.last_week_visit = previous.map_or(0, |w| w.total);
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
        if let Some(max) = pkg.and_then(|pkg| limit(pkg, "VisitorPreWeek")) {
            board.last_week = last.visitors.iter().take(max).map(|v| {
                let mut card = public_card(&v.card, false);
                card["lastVisitTs"] = json!(v.last_visit);
                card
            }).collect();
        }
    }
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

pub(super) fn settle_credit(
    state: &mut PlayerState,
    pkg: Option<&Package>,
    now: i64,
    leave: &mut Value,
    claim_week: Option<i64>,
) -> RuleResult<i64> {
    let mut history = credit_history(state, leave, now)?;
    if history.is_empty() {
        return Ok(0);
    }
    let cfg = pkg.and_then(load_meeting_board_constants).or_internal("内容包缺少留言板信用配置")?;
    let mut reward = 0;
    if let Some(row) = claim_week.and_then(|week| history.get_mut(&week)) {
        reward = row.pending(&cfg);
        if reward > 0 {
            crate::item::Resource::Wallet(dtnext_state::WalletCurrency::SocialPoint).credit(state, reward)?;
            leave["lastUpdateSpTs"] = json!(now);
            row.claimed += reward;
            ext_write(state, HISTORY, &history)?;
        }
    }
    project_credit(&history, &cfg, game_week_key(now), leave);
    Ok(reward)
}
