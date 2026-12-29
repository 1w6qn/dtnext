mod history;
pub use history::public_card as public_board_visitor;
pub use history::{visitor_card, visit as record_board_visit, emoji as record_board_emoji, emote_time};

use dtnext_rules_core::prelude::*;
use dtnext_rules_core::tables::{BUILDING_TABLE, CLUE_TABLE};
use crate::ext::{ext_get, ext_get_i64, ext_set, ext_set_i64};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MeetingBoardConstants {
    pub visitor_bonus: i64,
    pub visitor_bonus_limit: i64,
}

pub fn load_meeting_board_constants(package: &Package) -> Option<MeetingBoardConstants> {
    let clue = package.root(CLUE_TABLE)?.table("MessageLeaveBoardConstData")?;
    Some(MeetingBoardConstants {
        visitor_bonus: clue.i64("VisitorBonus").filter(|n| *n >= 0)?,
        visitor_bonus_limit: clue.i64("VisitorBonusLimit").filter(|n| *n >= 0)?,
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoardContent {
    pub weekly_visit: i64,
    pub last_week_visit: i64,
    pub last_week_sp_reward: i64,
    pub last_show_ts: i64,
    pub this_week: Vec<Value>,
    pub last_week: Vec<Value>,
    pub today_visit: i64,
    history_credit: i64,
    current_credit: Option<(i64, i64)>,
}

pub fn empty_board(now: i64) -> BoardContent {
    BoardContent {
        last_show_ts: now,
        ..BoardContent::default()
    }
}

fn meeting_slot(state: &mut PlayerState) -> Option<String> {
    let (slot, _) = state.object_rows(&["building", "rooms", "MEETING"])?.next()?;
    Some(slot.to_string())
}

fn default_board_credit() -> Value {
    json!({ "lastWeek": 0, "lastWeekSum": 0, "thisWeek": 0, "thisWeekSum": 0 })
}

fn board_credit(leave: &mut Value) -> &mut Value {
    if !leave["sp"].is_object() {
        leave["sp"] = default_board_credit();
    }
    &mut leave["sp"]
}

fn set_weekly_credit(leave: &mut Value, (available, earned): (i64, i64)) {
    let sp = board_credit(leave);
    sp["thisWeek"] = json!(available);
    sp["thisWeekSum"] = json!(earned);
}

pub fn default_message_leave() -> Value {
    json!({
        "inUse": false,
        "lastVisitTs": 0,
        "lastShowTs": 0,
        "lastUpdateSpTs": 0,
        "sp": default_board_credit(),
    })
}

fn sp_i64(leave: &Value, key: &str) -> i64 {
    leave
        .get("sp")
        .and_then(|sp| sp.get(key))
        .and_then(Value::as_i64)
        .unwrap_or(0)
}

fn board_of(leave: &Value) -> BoardContent {
    BoardContent {
        weekly_visit: sp_i64(leave, "thisWeek"),
        last_week_visit: sp_i64(leave, "lastWeekSum"),
        last_week_sp_reward: sp_i64(leave, "lastWeek"),
        last_show_ts: leave.field_i64("lastShowTs").unwrap_or(0),
        ..BoardContent::default()
    }
}

fn read_leave(state: &mut PlayerState, slot_id: &str) -> Option<Value> {
    state
        .get(&["building", "rooms", "MEETING", slot_id, "messageLeave"])
        .filter(Value::is_object)
}

fn store_leave(state: &mut PlayerState, slot_id: &str, leave: &Value) -> RuleResult {
    state.set_value(
        &["building", "rooms", "MEETING", slot_id, "messageLeave"],
        leave,
    )?;
    Ok(())
}

pub fn get_message_board_content(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
) -> RuleResult<BoardContent> {
    let slot_id = some_or!(meeting_slot(state), return Ok(empty_board(now)));
    let original = read_leave(state, &slot_id).unwrap_or_else(default_message_leave);
    let mut leave = original.clone();
    // 本次未读使用旧时间；上周弹窗仅展示本次实际到账的现代奖励。
    let mut board = board_of(&leave);
    history::decorate(state, package, now, &mut board)?;
    if board.history_credit > 0 {
        let reward = history::claim(state, package, crate::reset::game_week_key(now).saturating_sub(1))?;
        award_board_credit(state, &mut leave, now, reward)?;
        board.last_week_sp_reward = reward;
    }
    if let Some(credit) = board.current_credit {
        set_weekly_credit(&mut leave, credit);
    }
    if leave.field_i64("lastShowTs").is_none_or(|ts| ts < now) {
        leave["lastShowTs"] = json!(now);
    }
    if leave != original {
        store_leave(state, &slot_id, &leave)?;
    }
    Ok(board)
}

pub fn others_message_board_content(state: &mut PlayerState, now: i64) -> BoardContent {
    let mut board = BoardContent::default();
    if let Some(slot) = meeting_slot(state) {
        if let Some(leave) = read_leave(state, &slot) { board = board_of(&leave); }
        if let Err(error) = history::decorate(state, None, now, &mut board) {
            tracing::warn!(%error, "读取好友留言板历史失败");
        }
    }
    board
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BoardRewardOutcome {
    pub reward: i64,
}

pub fn confirm_message_board_reward(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
) -> RuleResult<BoardRewardOutcome> {
    let slot_id = some_or!(meeting_slot(state), return Ok(BoardRewardOutcome::default()));
    let mut leave = read_leave(state, &slot_id).unwrap_or_else(default_message_leave);
    let current = history::claim(state, package, crate::reset::game_week_key(now))?;
    let reward = if current > 0 {
        board_credit(&mut leave)["thisWeek"] = json!(0);
        current
    } else {
        // 旧显式待领字段不迁移、不与本周领取合并；上周现代流水从不走此分支。
        let legacy = sp_i64(&leave, "lastWeek").max(0);
        if legacy == 0 {
            return Ok(BoardRewardOutcome::default());
        }
        let credited = sp_i64(&leave, "lastWeekSum").saturating_add(legacy);
        leave["sp"]["lastWeek"] = json!(0);
        leave["sp"]["lastWeekSum"] = json!(credited);
        legacy
    };
    award_board_credit(state, &mut leave, now, reward)?;
    store_leave(state, &slot_id, &leave)?;
    Ok(BoardRewardOutcome { reward })
}

fn award_board_credit(state: &mut PlayerState, leave: &mut Value, now: i64, reward: i64) -> RuleResult {
    crate::item::Resource::Wallet(dtnext_state::WalletCurrency::SocialPoint).credit(state, reward)?;
    leave["lastUpdateSpTs"] = json!(now);
    Ok(())
}

/// 客户端从 transferExpireTime 读取截止时间，从 transferringSocialPoint 读取发起者奖励。
fn info_share_constants(package: &Package) -> RuleResult<(i64, i64)> {
    let root = package.root(CLUE_TABLE).or_internal("内容包缺少情报分享规则")?;
    let duration = root.i64("CommunicationDuration").filter(|value| *value > 0)
        .or_internal("内容包的情报分享时长无效")?;
    let bonus = root.i64("InitiatorBonus").filter(|value| *value >= 0)
        .or_internal("内容包的情报分享发起奖励无效")?;
    Ok((duration, bonus))
}

/// 只为本服已开始且未领取的分享推进到期红点；导入的历史截止时间不补发奖励。
pub fn accrue_info_share(
    state: &mut PlayerState,
    _package: Option<&Package>,
    now: i64,
) -> RuleResult<bool> {
    let slot = some_or!(meeting_slot(state), return Ok(false));
    let path = ["building", "rooms", "MEETING", slot.as_str(), "infoShare", "ts"];
    let deadline = state.get_i64_or_zero(&path);
    if deadline <= 0
        || deadline > now
        || ext_get_i64(state, &["meetingBoard", "infoShare", "deadline"]) != Some(deadline)
        || ext_get_i64(state, &["meetingBoard", "infoShare", "claimed"]) == Some(deadline)
    {
        return Ok(false);
    }
    Ok(state.set_i64(
        &["building", "rooms", "MEETING", &slot, "infoShare", "reward"],
        1,
    )?)
}

pub fn start_info_share_session(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    let constants = crate::clue::load_clue_constants(package)?;
    if crate::accrue::building_clock(state).is_some() {
        crate::accrue::accrue_building_outputs_to(state, Some(package), now)?;
    } else {
        crate::clue::accrue_meeting(state, Some(package), &constants, now)?;
    }
    accrue_info_share(state, Some(package), now)?;
    let slot = meeting_slot(state).or_bad_request("会客室不存在")?;
    let room = state.get(&["building", "rooms", "MEETING", &slot]).or_bad_request("会客室不存在")?;
    let share = room.get("infoShare").unwrap_or(&Value::Null);
    RuleError::reject_if(share.field_i64("ts").unwrap_or(0) > now, "情报分享仍在进行")?;
    RuleError::reject_if(share.field_i64("reward").unwrap_or(0) > 0, "请先领取上次情报分享奖励")?;
    let board = room.field_object("board").or_bad_request("情报线索尚未集齐")?;
    let mut consumed = std::collections::BTreeSet::new();
    for faction in &constants.factions {
        let id = board.get(faction).and_then(Value::as_str).or_bad_request("情报线索尚未集齐")?;
        if !consumed.insert(id.to_string())
            || !crate::clue::stocks(&room).any(|clue| {
                clue.field_str("id") == Some(id)
                    && clue.field_str("type") == Some(faction.as_str())
                    && clue.field_i64("inUse") == Some(1)
                    && clue.field_i64("ts").is_none_or(|ts| ts > now)
            })
        {
            return Err(RuleError::bad_request("线索板包含无效或过期线索"));
        }
    }
    let (duration, _) = info_share_constants(package)?;
    let deadline = now.saturating_add(duration);
    crate::accrue::accrue_char_ap(state, now)?;
    for key in crate::clue::STOCK_KEYS {
        let Some(stock) = room.field_array(key) else { continue };
        let remaining: Vec<_> = stock.iter().filter(|clue| {
            !clue.field_str("id").is_some_and(|id| consumed.contains(id))
        }).cloned().collect();
        if remaining.len() != stock.len() {
            state.set_value(&["building", "rooms", "MEETING", &slot, key], Value::Array(remaining))?;
        }
    }
    // 原生递归合并 modified，空对象不会移除旧键；逐项同步实际消耗前的板。
    for faction in board.keys() {
        state.remove_value_with_delta(&["building", "rooms", "MEETING", &slot, "board", faction])?;
    }
    state.set_value(&["building", "rooms", "MEETING", &slot, "board"], json!({}))?;
    state.set_value(&["building", "rooms", "MEETING", &slot, "visitedUser"], json!([]))?;
    state.set_value(&["building", "rooms", "MEETING", &slot, "infoShare"], json!({"ts":deadline,"reward":0}))?;
    ext_set(state, &["meetingBoard", "infoShare"], json!({"deadline":deadline}))?;
    ext_set(state, &["socialRelations", "shareVisitors"], json!({"share":deadline,"visitors":{}}))?;
    super::accrual::resume_collection(state, package, &constants, now)?;
    crate::mission::on_start_info_share(state, package, now)?;
    Ok(())
}

pub fn building_visitors(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult<Value> {
    let recent = ext_get(state, &["socialRelations", "visitors"]);
    let deadline = meeting_slot(state)
        .and_then(|slot| state.get_i64(&["building", "rooms", "MEETING", &slot, "infoShare", "ts"]))
        .unwrap_or(0);
    let sharing = ext_get(state, &["socialRelations", "shareVisitors"])
        .filter(|session| session["share"].as_i64() == Some(deadline))
        .and_then(|mut session| session.get_mut("visitors").map(Value::take));
    let valid = |visitors: Option<Value>, since: i64| {
        let Some(Value::Object(mut visitors)) = visitors else { return json!({}); };
        visitors.retain(|uid, ts| {
            !uid.is_empty() && ts.as_i64().is_some_and(|ts| ts > since && ts <= now)
        });
        Value::Object(visitors)
    };
    let mut response = json!({"share": deadline});
    // 访客助理仅展示 24 小时，交流结算则保留整个会话的访客。
    let mut recent = valid(recent, now.saturating_sub(86_400).max(0));
    if let (Some(level), Some(visitors)) = (meeting_slot_level(state), recent.as_object_mut()) {
        let limit = crate::construction::facility_phase(package, "MeetingData", level)
            .and_then(|row| row.i64("MaxVisitorNum"))
            .and_then(|n| usize::try_from(n).ok())
            .or_internal("内容包缺少会客室访客上限")?;
        if visitors.len() > limit {
            let mut ordered: Vec<_> = std::mem::take(visitors).into_iter().collect();
            ordered.sort_unstable_by(|(a, at), (b, bt)| bt.as_i64().cmp(&at.as_i64()).then_with(|| a.cmp(b)));
            visitors.extend(ordered.into_iter().take(limit));
        }
    }
    response["recent"] = recent;
    response["sharing"] = valid(sharing, 0);
    Ok(response)
}

/// 访客人数仅用于展示，发起者奖励固定为 InitiatorBonus。
pub fn claim_info_share_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    expected_share: i64,
) -> RuleResult<bool> {
    if crate::accrue::building_clock(state).is_some() {
        crate::accrue::accrue_building_outputs_to(state, Some(package), now)?;
    } else {
        let constants = crate::clue::load_clue_constants(package)?;
        crate::clue::accrue_meeting(state, Some(package), &constants, now)?;
        crate::accrue::accrue_char_ap(state, now)?;
    }
    accrue_info_share(state, Some(package), now)?;
    let Some(slot) = meeting_slot(state) else { return Ok(false); };
    let deadline = state.get_i64_or_zero(&["building", "rooms", "MEETING", &slot, "infoShare", "ts"]);
    if deadline <= 0 || deadline > now || deadline != expected_share
        || state.get_i64_or_zero(&["building", "rooms", "MEETING", &slot, "infoShare", "reward"]) <= 0
        || ext_get_i64(state, &["meetingBoard", "infoShare", "claimed"]) == Some(deadline)
    {
        return Ok(false);
    }
    let (_, bonus) = info_share_constants(package)?;
    crate::item::Resource::Wallet(dtnext_state::WalletCurrency::SocialPoint).credit(state, bonus)?;
    state.set_i64(&["building", "rooms", "MEETING", &slot, "infoShare", "reward"], 0)?;
    ext_set_i64(state, &["meetingBoard", "infoShare", "claimed"], deadline)?;
    Ok(true)
}

fn meeting_slot_level(state: &mut PlayerState) -> Option<i64> {
    i64::try_from(completed_friend_assist_slots(state)).ok().filter(|&level| level > 0)
}

pub fn completed_friend_assist_slots(state: &mut PlayerState) -> usize {
    usize::try_from(crate::construction::unique_level(state, "MEETING")).unwrap_or_default()
}

fn friend_slot_inc(package: &Package, level: i64) -> Option<i64> {
    crate::construction::facility_phase(package, "MeetingData", level)?.i64("FriendSlotInc")
}

pub fn friend_limit(package: Option<&Package>, state: &mut PlayerState) -> RuleResult<usize> {
    let package = package.or_internal("好友上限需要内容包")?;
    let base = package
        .root(dtnext_rules_core::character::GAME_DATA_TABLE)
        .and_then(|row| row.i64("BaseMaxFriendNum"))
        .and_then(|value| usize::try_from(value).ok())
        .filter(|value| *value > 0)
        .or_internal("内容包缺少好友上限")?;
    let Some(level) = meeting_slot_level(state) else { return Ok(base); };
    let extra = friend_slot_inc(package, level).and_then(|count| usize::try_from(count).ok())
        .or_internal("内容包缺少会客室好友扩容参数")?;
    base.checked_add(extra).or_internal("好友上限溢出")
}

/// PRTS「信用」规定每场交流仅计首次拜访，国服 04:00 刷新每日十次额度。
pub fn credit_active_share_visit(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    friend_id: &str,
    deadline: i64,
    previous_share_visit: i64,
) -> RuleResult<i64> {
    const DAILY_VISITS: i64 = 10;
    crate::mission::on_visit_building(state, package)?;
    if deadline <= now {
        return Ok(0);
    }
    let clue = package.root(CLUE_TABLE).or_internal("内容包缺少线索交流规则")?;
    let duration = clue.i64("CommunicationDuration").filter(|value| *value > 0)
        .or_internal("内容包的线索交流时长无效")?;
    let start = deadline.saturating_sub(duration);
    let session = ["meetingBoard", "visitedShare", friend_id];
    // 对方的访客列表可能还在等待跨分片投递。用本方已提交的会话截止时间补足去重。
    if now < start || (start..deadline).contains(&previous_share_visit)
        || ext_get_i64(state, &session) == Some(deadline)
    {
        return Ok(0);
    }
    ext_set_i64(state, &session, deadline)?;
    let day = crate::reset::game_day_key(now);
    let visits = if ext_get_i64(state, &["meetingBoard", "shareVisits", "day"]) == Some(day) {
        ext_get_i64(state, &["meetingBoard", "shareVisits", "count"]).or_internal("线索交流拜访次数缺失")?
    } else {
        0
    };
    if visits >= DAILY_VISITS {
        return Ok(0);
    }
    let bonus = clue.i64("ParticipantsBonus").filter(|value| *value >= 0)
        .or_internal("内容包的线索交流拜访奖励无效")?;
    crate::item::Resource::Wallet(dtnext_state::WalletCurrency::SocialPoint).credit(state, bonus)?;
    ext_set(state, &["meetingBoard", "shareVisits"], json!({"day":day, "count":visits + 1}))?;
    Ok(bonus)
}
