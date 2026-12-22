mod history;
pub use history::public_card as public_board_visitor;
pub use history::{visitor_card, visit as record_board_visit, emoji as record_board_emoji, emote_time};

use dtnext_rules_core::prelude::*;
use dtnext_rules_core::tables::{BUILDING_TABLE, BUILDING_ROOT_CLASS, CLUE_ROOT_CLASS, CLUE_TABLE};
use crate::ext::{ext_get, ext_get_i64, ext_set, ext_set_i64};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MeetingBoardConstants {
    pub visitor_bonus: i64,
    pub visitor_bonus_limit: i64,
    pub credit_initiative_limit: i64,
    pub credit_passive_limit: i64,
    pub credit_guaranteed: i64,
}

pub fn load_meeting_board_constants(package: &Package) -> Option<MeetingBoardConstants> {
    let clue = package.root_record(CLUE_TABLE, CLUE_ROOT_CLASS)?.table("MessageLeaveBoardConstData")?;
    let building = package.root_record(BUILDING_TABLE, BUILDING_ROOT_CLASS)?;
    Some(MeetingBoardConstants {
        visitor_bonus: clue.i64("VisitorBonus").filter(|n| *n >= 0)?,
        visitor_bonus_limit: clue.i64("VisitorBonusLimit").filter(|n| *n >= 0)?,
        credit_initiative_limit: building.i64("CreditInitiativeLimit").filter(|n| *n >= 0)?,
        credit_passive_limit: building.i64("CreditPassiveLimit").filter(|n| *n >= 0)?,
        credit_guaranteed: building.i64("CreditGuaranteed").filter(|n| *n >= 0)?,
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

fn social_reward(state: &mut PlayerState, slot: &str) -> Value {
    state.get(&["building", "rooms", "MEETING", slot, "socialReward"])
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({ "daily": 0, "search": 0 }))
}

fn update_info_share(state: &mut PlayerState, slot: &str, now: i64, reward: &Value) -> RuleResult {
    let daily = reward["daily"].i64_or_zero();
    let search = reward["search"].i64_or_zero();
    let path = ["building", "rooms", "MEETING", slot, "infoShare"];
    let mut share = state.get(&path).filter(Value::is_object).unwrap_or_else(|| json!({}));
    share["ts"] = json!(now);
    share["reward"] = json!(i64::from(daily.saturating_add(search) > 0));
    state.set_value(&path, share)?;
    Ok(())
}

pub fn start_info_share(state: &mut PlayerState, package: Option<&Package>, now: i64) -> RuleResult {
    crate::accrue::accrue_char_ap(state, now)?;
    let slot = some_or!(meeting_slot(state), return Ok(()));
    let reward = social_reward(state, &slot);
    update_info_share(state, &slot, now, &reward)?;
    if let Some(package) = package {
        crate::mission::on_start_info_share(state, package, now)?;
    }
    Ok(())
}

/// 客户端从 transferExpireTime 读取截止时间，从 transferringSocialPoint 读取发起者奖励。
fn info_share_constants(package: &Package) -> RuleResult<(i64, i64)> {
    let root = package.root_record(CLUE_TABLE, CLUE_ROOT_CLASS).or_internal("内容包缺少情报分享规则")?;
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
    let stock = room.field_array("ownStock").or_bad_request("自有线索库存不存在")?;
    let mut consumed = std::collections::BTreeSet::new();
    for faction in &constants.factions {
        let id = board.get(faction).and_then(Value::as_str).or_bad_request("情报线索尚未集齐")?;
        if !consumed.insert(id.to_string())
            || !stock.iter().any(|clue| {
                clue.field_str("id") == Some(id)
                    && clue.field_str("type") == Some(faction.as_str())
                    && clue.field_i64("inUse") == Some(1)
                    && clue.field_i64("ts").is_some_and(|ts| ts > now)
            })
        {
            return Err(RuleError::bad_request("线索板包含无效或过期线索"));
        }
    }
    let remaining = stock
        .iter()
        .filter(|clue| {
            !clue.field_str("id").is_some_and(|id| consumed.contains(id))
        })
        .cloned()
        .collect();
    let (duration, _) = info_share_constants(package)?;
    let deadline = now.saturating_add(duration);
    crate::accrue::accrue_char_ap(state, now)?;
    state.set_value(&["building", "rooms", "MEETING", &slot, "ownStock"], Value::Array(remaining))?;
    // 原生递归合并 modified，空对象不会移除旧键；逐项同步实际消耗前的板。
    for faction in board.keys() {
        state.remove_value_with_delta(&["building", "rooms", "MEETING", &slot, "board", faction])?;
    }
    state.set_value(&["building", "rooms", "MEETING", &slot, "board"], json!({}))?;
    state.set_value(&["building", "rooms", "MEETING", &slot, "visitedUser"], json!([]))?;
    state.set_value(&["building", "rooms", "MEETING", &slot, "infoShare"], json!({"ts":deadline,"reward":0}))?;
    ext_set(state, &["meetingBoard", "infoShare"], json!({"deadline":deadline}))?;
    ext_set(state, &["socialRelations", "shareVisitors"], json!({"share":deadline,"visitors":{}}))?;
    crate::mission::on_start_info_share(state, package, now)?;
    Ok(())
}

pub fn building_visitors(state: &mut PlayerState, now: i64) -> Value {
    let recent = ext_get(state, &["socialRelations", "visitors"]);
    let deadline = meeting_slot(state)
        .and_then(|slot| state.get_i64(&["building", "rooms", "MEETING", &slot, "infoShare", "ts"]))
        .unwrap_or(0);
    let sharing = ext_get(state, &["socialRelations", "shareVisitors"])
        .filter(|session| session["share"].as_i64() == Some(deadline))
        .and_then(|mut session| session.get_mut("visitors").map(Value::take));
    let valid = |visitors: Option<Value>| {
        let Some(Value::Object(mut visitors)) = visitors else { return json!({}); };
        visitors.retain(|uid, ts| {
            !uid.is_empty() && ts.as_i64().is_some_and(|ts| ts > 0 && ts <= now)
        });
        Value::Object(visitors)
    };
    let mut response = json!({"share": deadline});
    response["recent"] = valid(recent);
    response["sharing"] = valid(sharing);
    response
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
    let slot = state.find_map_str_field(&["building", "roomSlots"], "roomId", |id, room| {
        (room == "MEETING").then(|| id.to_owned())
    })?;
    Some(state.get_i64(&["building", "roomSlots", &slot, "level"]).unwrap_or(1))
}

/// PRTS《罗德岛基建/会客室》建造与升级：每级解锁对应的一个助战栏。
pub fn unlocked_assist_slots(state: &mut PlayerState) -> usize {
    meeting_slot_level(state)
        .and_then(|level| usize::try_from(level).ok())
        .unwrap_or(0)
}

/// Strict completed-room gate for writing or materializing the player’s assist slots.
pub fn completed_friend_assist_slots(state: &mut PlayerState) -> usize {
    let Some(Value::Object(slots)) = state.get(&["building", "roomSlots"]) else { return 0 };
    let mut meeting = slots.values().filter(|slot| slot["roomId"].as_str() == Some("MEETING"));
    let Some(slot) = meeting.next() else { return 0 };
    if meeting.next().is_some() {
        return 0;
    }
    match (slot["state"].as_i64(), slot["level"].as_i64()) {
        (Some(phase), Some(level)) => usize::try_from(crate::construction::completed_slot_level(phase, level)).unwrap_or(0),
        _ => 0,
    }
}

fn friend_slot_inc(package: &Package, level: i64) -> Option<i64> {
    let index = usize::try_from(level.checked_sub(1)?).ok()?;
    package.root_record(BUILDING_TABLE, BUILDING_ROOT_CLASS)?
        .table("MeetingData")?
        .list("Phases")?
        .table(index)?
        .i64("FriendSlotInc")
}

pub fn friend_limit(package: Option<&Package>, state: &mut PlayerState) -> RuleResult<usize> {
    let package = package.or_internal("好友上限需要内容包")?;
    let base = package
        .root_record(dtnext_rules_core::character::GAME_DATA_TABLE, dtnext_rules_core::character::GAME_DATA_CLASS)
        .and_then(|row| row.i64("BaseMaxFriendNum"))
        .and_then(|value| usize::try_from(value).ok())
        .filter(|value| *value > 0)
        .or_internal("内容包缺少好友上限")?;
    let Some(level) = meeting_slot_level(state) else { return Ok(base); };
    let extra = friend_slot_inc(package, level).and_then(|count| usize::try_from(count).ok())
        .or_internal("内容包缺少会客室好友扩容参数")?;
    base.checked_add(extra).or_internal("好友上限溢出")
}

fn credit_per_visit(package: &Package, state: &mut PlayerState, guaranteed: i64) -> RuleResult<i64> {
    let Some(level) = meeting_slot_level(state) else { return Ok(guaranteed); };
    friend_slot_inc(package, level).filter(|value| *value >= 0)
        .or_internal("内容包缺少会客室等级的拜访信用参数")
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InfoShareOutcome {
    pub friend_count: i64,
    pub credit_per_visit: i64,
    pub search_credit: i64,
}

pub fn get_info_share_reward(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    friend_count: i64,
) -> RuleResult<InfoShareOutcome> {
    let package = package.or_internal("情报信用需要内容包")?;
    let cfg = load_meeting_board_constants(package).or_internal("内容包缺少会客室信用参数")?;
    let per_visit = credit_per_visit(package, state, cfg.credit_guaranteed)?;
    crate::accrue::accrue_char_ap(state, now)?;
    let Some(slot) = meeting_slot(state) else {
        return Ok(InfoShareOutcome {
            friend_count,
            credit_per_visit: per_visit,
            search_credit: 0,
        });
    };
    let mut reward = social_reward(state, &slot);
    let current_search = reward["search"].i64_or_zero();
    let search_credit = if friend_count > 0 {
        current_search
            .saturating_add(friend_count.saturating_mul(per_visit))
            .min(cfg.credit_initiative_limit)
    } else {
        current_search
    };
    if search_credit != current_search {
        reward["search"] = json!(search_credit);
        state.set_value(&["building", "rooms", "MEETING", &slot, "socialReward"], &reward)?;
    }
    update_info_share(state, &slot, now, &reward)?;
    Ok(InfoShareOutcome {
        friend_count,
        credit_per_visit: per_visit,
        search_credit,
    })
}

/// 现行好友访问的信用与主人信息板奖励独立。活跃交流以截止时间标识，每场
/// 至多发一次；国服游戏日只重置计次，不清掉仍在进行的已领奖会话。
pub fn credit_active_share_visit(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    friend_id: &str,
    deadline: i64,
    previous_share_visit: i64,
) -> RuleResult<i64> {
    use dtnext_state::WalletCurrency::SocialPoint;

    const PATH: &[&str] = &["meetingBoard", "shareVisitCredit"];

    // 任务计真实好友访问，不依赖信用入账。
    crate::mission::on_visit_building(state, package)?;
    let clue = some_or!(package.root_record(CLUE_TABLE, CLUE_ROOT_CLASS), return Ok(0));
    let duration = some_or!(clue.i64("CommunicationDuration").filter(|value| *value > 0), return Ok(0));
    let start = deadline.saturating_sub(duration);
    if deadline <= 0 || now < start || now >= deadline {
        return Ok(0);
    }
    let bonus = some_or!(clue.i64("ParticipantsBonus").filter(|value| *value > 0), return Ok(0));

    let Some(daily_limit) = super::historical::share_visit_daily_limit(package) else { return Ok(0); };
    let day = crate::reset::game_day_key(now);
    let saved = ext_get(state, PATH).unwrap_or(Value::Null);
    let saved_day = saved["day"].as_i64().unwrap_or(day);
    if saved_day > day {
        return Ok(0);
    }
    let used = if saved_day == day {
        saved["used"].i64_or_zero().clamp(0, daily_limit)
    } else {
        0
    };
    let switched_at = saved["switchedAt"].as_i64().unwrap_or(now);
    let mut sessions: serde_json::Map<String, Value> = saved["sessions"].object_entries()
        .filter(|(_, row)| row["end"].as_i64().is_some_and(|end| end > now))
        .map(|(uid, row)| (uid.clone(), row.clone()))
        .collect();
    let prior = sessions
        .get(friend_id)
        .filter(|row| row["end"].as_i64() == Some(deadline));
    if prior.is_some_and(|row| row["processed"].as_bool() == Some(true)) {
        return Ok(0);
    }

    // 旧 UTC 账本不记录会话，不能推定真实历史奖励。切换前若该会话
    // 已有主机侧访问回执，保守去重；只保护正在进行的同一会话，不追扣/补发。
    let prior_visit = prior.is_none()
        && previous_share_visit > 0
        && previous_share_visit >= start
        && previous_share_visit < deadline
        && previous_share_visit <= switched_at;
    let awarded = if prior_visit || used >= daily_limit {
        0
    } else {
        crate::item::Resource::Wallet(SocialPoint).credit(state, bonus)?;
        bonus
    };
    // 新账本明确记录达到日上限而未发奖的会话；不能把同秒的
    // 主机访问回执误作旧版本已发奖，跨日仍可领取同场尚未拿到的信用。
    if awarded > 0 || prior_visit || prior.is_none() {
        sessions.insert(
            friend_id.to_owned(),
            json!({"end": deadline, "processed": awarded > 0 || prior_visit}),
        );
        ext_set(
            state,
            PATH,
            json!({
                "day": day, "used": used + i64::from(awarded > 0),
                "switchedAt": switched_at, "sessions": sessions,
            }),
        )?;
    }
    Ok(awarded)
}
