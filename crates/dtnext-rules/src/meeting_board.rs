//! 会客室留言板 / 情报分享 / 访客信用（M2 第四十三切片）。
//!
//! 语义对齐参考实现 DoctorateTs app/game/modules/building/logic/misc.ts：
//! - messageLeave（留言板）挂在会客室（MEETING）首个槽位上：
//!   \{inUse, lastVisitTs, lastShowTs, lastUpdateSpTs, sp:{lastWeek, lastWeekSum, thisWeek, thisWeekSum}\}；
//! - getMessageBoardContent 懒初始化 messageLeave 并把 lastShowTs 推进到当前时间，
//!   返回 weeklyVisit = sp.thisWeek / lastWeekVisit = sp.lastWeekSum / lastWeekSpReward = sp.lastWeek；
//! - getOthersMessageBoardContent 只读对方存档的 messageLeave（不写对方状态）；
//! - confirmMessageBoardReward 领取 sp.lastWeek → status.socialPoint，并累计 lastWeekSum、清零 lastWeek；
//! - startInfoShare 推进 infoShare.ts = now 且刷新 infoShare.reward（socialReward 有未领取信用 → 1），
//!   同时推进会客室干员 AP 累积（_accrueCharAp）。
//!
//! 与参考实现的已知差异：
//! - 留言板访客明细（thisWeekVisitors / lastWeekVisitors / todayVisit）未建模——私服无真实访问
//!   记录，恒返回空列表 / 0（与参考实现当前行为一致）；
//! - startInfoShare 不 emit 任务事件（本仓库暂无任务系统）；
//! - 直接读内容包常数：clue_data.messageLeaveBoardConstData.visitorBonus / visitorBonusLimit、
//!   building_data.CreditInitiativeLimit / CreditGuaranteed；缺表/缺字段回退官方值。

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::clue::CLUE_TABLE;
use crate::ext::{ext_get, ext_get_i64, ext_set, ext_set_i64};
use crate::RuleError;

/// building_data 表与根记录类名。
const BUILDING_TABLE: &str = "building_data";
const BUILDING_ROOT_CLASS: &str = "clz_Torappu_BuildingData";
/// clue_data 根记录类名（与 clue.rs 同源）。
const CLUE_ROOT_CLASS: &str = "clz_Torappu_MeetingClueData";
/// messageLeaveBoardConstData 子表的类名。
const MESSAGE_LEAVE_CLASS: &str = "clz_Torappu_MeetingClueData_MessageLeaveBoardConstData";

/// 每位访客留言的社交点（官方 30）。
pub const DEFAULT_VISITOR_BONUS: i64 = 30;
/// 每周留言板社交点上限（官方 300）。
pub const DEFAULT_VISITOR_BONUS_LIMIT: i64 = 300;
/// 主动信用上限（official creditInitiativeLimit，实测 100）。
pub const DEFAULT_CREDIT_INITIATIVE_LIMIT: i64 = 100;
/// 被动信用上限（creditPassiveLimit，实测 100）。
pub const DEFAULT_CREDIT_PASSIVE_LIMIT: i64 = 100;
/// 保底每次访问信用（creditGuaranteed，实测 10）。
pub const DEFAULT_CREDIT_GUARANTEED: i64 = 10;

/// 会客室留言板/信用常数（从内容包读，逐项回退官方缺省值）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MeetingBoardConstants {
    /// 每位访客留言的社交点（messageLeaveBoardConstData.visitorBonus）。
    pub visitor_bonus: i64,
    /// 每周留言板社交点上限（visitorBonusLimit）。
    pub visitor_bonus_limit: i64,
    /// 主动信用（情报分享）每周上限（CreditInitiativeLimit）。
    pub credit_initiative_limit: i64,
    /// 被动信用（每日结算）上限（CreditPassiveLimit）。
    pub credit_passive_limit: i64,
    /// 每位访客的保底信用（CreditGuaranteed）。
    pub credit_guaranteed: i64,
}

impl Default for MeetingBoardConstants {
    fn default() -> Self {
        Self {
            visitor_bonus: DEFAULT_VISITOR_BONUS,
            visitor_bonus_limit: DEFAULT_VISITOR_BONUS_LIMIT,
            credit_initiative_limit: DEFAULT_CREDIT_INITIATIVE_LIMIT,
            credit_passive_limit: DEFAULT_CREDIT_PASSIVE_LIMIT,
            credit_guaranteed: DEFAULT_CREDIT_GUARANTEED,
        }
    }
}

/// 从内容包读会客室留言板/信用常数（缺表/缺字段逐项回退官方缺省值）。
pub fn load_meeting_board_constants(package: &Package) -> MeetingBoardConstants {
    let mut out = MeetingBoardConstants::default();
    if let Some(root) = package.root_record(CLUE_TABLE, CLUE_ROOT_CLASS) {
        if let Some(data) = root.table("MessageLeaveBoardConstData") {
            if let Some(v) = data.i64("VisitorBonus").filter(|v| *v >= 0) {
                out.visitor_bonus = v;
            }
            if let Some(v) = data.i64("VisitorBonusLimit").filter(|v| *v > 0) {
                out.visitor_bonus_limit = v;
            }
        }
    }
    if let Some(root) = package.root_record(BUILDING_TABLE, BUILDING_ROOT_CLASS) {
        if let Some(v) = root.i64("CreditInitiativeLimit").filter(|v| *v > 0) {
            out.credit_initiative_limit = v;
        }
        if let Some(v) = root.i64("CreditPassiveLimit").filter(|v| *v > 0) {
            out.credit_passive_limit = v;
        }
        if let Some(v) = root.i64("CreditGuaranteed").filter(|v| *v > 0) {
            out.credit_guaranteed = v;
        }
    }
    let _ = MESSAGE_LEAVE_CLASS;
    out
}

/// 留言板内容（客户端 BuildingPayloadGetMessageBoardContentResponse 的数值字段）。
///
/// 访客明细恒为空列表、todayVisit 恒 0（无真实访问记录），由调用方拼常量。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BoardContent {
    /// 本周访客数（sp.thisWeek）。
    pub weekly_visit: i64,
    /// 上周访客数（sp.lastWeekSum）。
    pub last_week_visit: i64,
    /// 上周可领取社交点（sp.lastWeek）。
    pub last_week_sp_reward: i64,
    /// 上次展示时间（leave.lastShowTs）。
    pub last_show_ts: i64,
}

/// 空留言板（缺会客室/无留言板记录时）。
pub fn empty_board(now: i64) -> BoardContent {
    BoardContent {
        weekly_visit: 0,
        last_week_visit: 0,
        last_week_sp_reward: 0,
        last_show_ts: now,
    }
}

/// 会客室首个槽位 id。
fn meeting_slot(state: &mut PlayerState) -> Option<String> {
    let rooms = state.get(&["building", "rooms", "MEETING"])?;
    rooms.as_object()?.keys().next().cloned()
}

/// 官方缺省 messageLeave（旧存档懒初始化用）。
pub fn default_message_leave() -> Value {
    json!({
        "inUse": false,
        "lastVisitTs": 0,
        "lastShowTs": 0,
        "lastUpdateSpTs": 0,
        "sp": { "lastWeek": 0, "lastWeekSum": 0, "thisWeek": 0, "thisWeekSum": 0 },
    })
}

/// 读 sp 里的数值字段（缺字段 → 0）。
fn sp_i64(leave: &Value, key: &str) -> i64 {
    leave
        .get("sp")
        .and_then(|sp| sp.get(key))
        .and_then(Value::as_i64)
        .unwrap_or(0)
}

/// 留言板字段数值（只读；不做懒初始化）。
fn board_of(leave: &Value) -> BoardContent {
    BoardContent {
        weekly_visit: sp_i64(leave, "thisWeek"),
        last_week_visit: sp_i64(leave, "lastWeekSum"),
        last_week_sp_reward: sp_i64(leave, "lastWeek"),
        last_show_ts: leave.get("lastShowTs").and_then(Value::as_i64).unwrap_or(0),
    }
}

/// 读与会客室 messageLeave 对象（缺房间/缺字段 → None）。
fn read_leave(state: &mut PlayerState, slot_id: &str) -> Option<Value> {
    state
        .get(&["building", "rooms", "MEETING", slot_id, "messageLeave"])
        .filter(Value::is_object)
}

/// 整字段写回 messageLeave（读改写，避免把对象写成 Raw 叶子）。
fn store_leave(state: &mut PlayerState, slot_id: &str, leave: &Value) -> Result<(), RuleError> {
    state.set_value(
        &["building", "rooms", "MEETING", slot_id, "messageLeave"],
        leave.clone(),
    )?;
    Ok(())
}

/// 读取留言板内容并推进 lastShowTs（客户端每次打开留言板都会拉一次）。
pub fn get_message_board_content(
    state: &mut PlayerState,
    now: i64,
) -> Result<BoardContent, RuleError> {
    let Some(slot_id) = meeting_slot(state) else {
        return Ok(empty_board(now));
    };
    let mut leave = read_leave(state, &slot_id).unwrap_or_else(default_message_leave);
    if leave.get("lastShowTs").and_then(Value::as_i64) != Some(now) {
        if let Some(object) = leave.as_object_mut() {
            object.insert("lastShowTs".to_string(), json!(now));
        }
        store_leave(state, &slot_id, &leave)?;
    }
    Ok(board_of(&leave))
}

/// 读取他人留言板内容（只读，不推进 lastShowTs、不写对方状态）。
pub fn others_message_board_content(state: &mut PlayerState, now: i64) -> BoardContent {
    let Some(slot_id) = meeting_slot(state) else {
        return empty_board(now);
    };
    match read_leave(state, &slot_id) {
        Some(leave) => board_of(&leave),
        None => BoardContent {
            last_show_ts: 0,
            ..empty_board(now)
        },
    }
}

/// 确认留言板奖励结果。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BoardRewardOutcome {
    /// 本次领取的社交点（0 = 无可领）。
    pub reward: i64,
}

/// 领取上周留言板社交点（sp.lastWeek → status.socialPoint）。
pub fn confirm_message_board_reward(
    state: &mut PlayerState,
    now: i64,
) -> Result<BoardRewardOutcome, RuleError> {
    let Some(slot_id) = meeting_slot(state) else {
        return Ok(BoardRewardOutcome::default());
    };
    let Some(mut leave) = read_leave(state, &slot_id) else {
        return Ok(BoardRewardOutcome::default());
    };
    let reward = sp_i64(&leave, "lastWeek");
    if reward <= 0 {
        return Ok(BoardRewardOutcome::default());
    }
    let social_point = state.get_i64(&["status", "socialPoint"]).unwrap_or(0);
    state.set_i64(
        &["status", "socialPoint"],
        social_point.saturating_add(reward),
    )?;
    let last_week_sum = sp_i64(&leave, "lastWeekSum").saturating_add(reward);
    if let Some(object) = leave.as_object_mut() {
        object.insert("lastUpdateSpTs".to_string(), json!(now));
        if let Some(sp) = object.get_mut("sp").and_then(Value::as_object_mut) {
            sp.insert("lastWeek".to_string(), json!(0));
            sp.insert("lastWeekSum".to_string(), json!(last_week_sum));
        }
    }
    store_leave(state, &slot_id, &leave)?;
    Ok(BoardRewardOutcome { reward })
}

/// 会客室 socialReward 是否有未领取信用（infoShare.reward = 0/1）。
fn info_share_reward_flag(room: &Value) -> i64 {
    let mut pending = 0i64;
    if let Some(reward) = room.get("socialReward").and_then(Value::as_object) {
        for key in ["daily", "search"] {
            pending = pending.saturating_add(reward.get(key).and_then(Value::as_i64).unwrap_or(0));
        }
    }
    i64::from(pending > 0)
}

/// 开始情报分享：推进 infoShare.ts / reward，并推进会客室干员 AP 累积。
pub fn start_info_share(
    state: &mut PlayerState,
    package: Option<&dtnext_data::Package>,
    now: i64,
) -> Result<(), RuleError> {
    // 会客室干员 AP 随时间累积（参考实现 _accrueCharAp）。
    crate::accrue::accrue_char_ap(state, now)?;
    let Some(slot_id) = meeting_slot(state) else {
        return Ok(());
    };
    let Some(room) = state.get(&["building", "rooms", "MEETING", slot_id.as_str()]) else {
        return Ok(());
    };
    let mut info_share = match room.get("infoShare").filter(|v| v.is_object()) {
        Some(value) => value.clone(),
        None => json!({ "ts": 0, "reward": 0 }),
    };
    let reward = info_share_reward_flag(&room);
    if let Some(object) = info_share.as_object_mut() {
        object.insert("ts".to_string(), json!(now));
        object.insert("reward".to_string(), json!(reward));
    }
    state.set_value(
        &[
            "building",
            "rooms",
            "MEETING",
            slot_id.as_str(),
            "infoShare",
        ],
        info_share,
    )?;
    // 任务事件：开启情报分享（参考实现 misc.ts 在写档后 emit StartInfoShare）。
    if let Some(package) = package {
        crate::mission::on_start_info_share(state, package, now)?;
    }
    Ok(())
}

/// 原生 `transferExpireTime` 读取截止时间，`transferringSocialPoint` 读取 InitiatorBonus。
/// 历史 start_info_share/get_info_share_reward 仍供旧 OP_CLUE WAL 重放；
/// 新请求由 social_events 候选状态和 OP_SOCIAL_COMMIT 原子提交，避免改变旧日志语义。
fn info_share_constants(package: Option<&Package>) -> (i64, i64) {
    let root = package.and_then(|package| package.root_record(CLUE_TABLE, CLUE_ROOT_CLASS));
    let duration = root
        .as_ref()
        .and_then(|root| root.i64("CommunicationDuration"))
        .filter(|value| *value > 0)
        .unwrap_or(86_400);
    let bonus = root
        .as_ref()
        .and_then(|root| root.i64("InitiatorBonus"))
        .filter(|value| *value >= 0)
        .unwrap_or(210);
    (duration, bonus)
}

/// 只为本服已开始且未领取的分享推进到期红点；导入的历史截止时间不补发奖励。
pub fn accrue_info_share(
    state: &mut PlayerState,
    _package: Option<&Package>,
    now: i64,
) -> Result<bool, RuleError> {
    let Some(slot) = meeting_slot(state) else {
        return Ok(false);
    };
    let path = ["building", "rooms", "MEETING", slot.as_str(), "infoShare", "ts"];
    let deadline = state.get_i64(&path).unwrap_or(0);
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

/// 开启一次真实分享：验证完整线索板后消费七张线索，并记录可恢复的单次会话。
pub fn start_info_share_session(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let constants = crate::clue::load_clue_constants(package);
    if crate::accrue::building_clock(state).is_some() {
        crate::accrue::accrue_building_outputs_to(state, Some(package), now)?;
    } else {
        crate::clue::accrue_meeting(state, Some(package), &constants, now)?;
    }
    accrue_info_share(state, Some(package), now)?;
    let slot = meeting_slot(state).ok_or_else(|| RuleError::bad_request("会客室不存在"))?;
    let room = state
        .get(&["building", "rooms", "MEETING", &slot])
        .ok_or_else(|| RuleError::bad_request("会客室不存在"))?;
    let share = room.get("infoShare").unwrap_or(&Value::Null);
    if share.get("ts").and_then(Value::as_i64).unwrap_or(0) > now {
        return Err(RuleError::bad_request("情报分享仍在进行"));
    }
    if share.get("reward").and_then(Value::as_i64).unwrap_or(0) > 0 {
        return Err(RuleError::bad_request("请先领取上次情报分享奖励"));
    }
    let board = room
        .get("board")
        .and_then(Value::as_object)
        .ok_or_else(|| RuleError::bad_request("情报线索尚未集齐"))?;
    let stock = room
        .get("ownStock")
        .and_then(Value::as_array)
        .ok_or_else(|| RuleError::bad_request("自有线索库存不存在"))?;
    let mut consumed = std::collections::BTreeSet::new();
    for faction in &constants.factions {
        let id = board
            .get(faction)
            .and_then(Value::as_str)
            .ok_or_else(|| RuleError::bad_request("情报线索尚未集齐"))?;
        if !consumed.insert(id.to_string())
            || !stock.iter().any(|clue| {
                clue.get("id").and_then(Value::as_str) == Some(id)
                    && clue.get("type").and_then(Value::as_str) == Some(faction.as_str())
                    && clue.get("inUse").and_then(Value::as_i64) == Some(1)
                    && clue.get("ts").and_then(Value::as_i64).is_some_and(|ts| ts > now)
            })
        {
            return Err(RuleError::bad_request("线索板包含无效或过期线索"));
        }
    }
    let remaining = stock
        .iter()
        .filter(|clue| {
            !clue.get("id").and_then(Value::as_str).is_some_and(|id| consumed.contains(id))
        })
        .cloned()
        .collect();
    let (duration, _) = info_share_constants(Some(package));
    let deadline = now.saturating_add(duration);
    crate::accrue::accrue_char_ap(state, now)?;
    state.set_value(&["building", "rooms", "MEETING", &slot, "ownStock"], Value::Array(remaining))?;
    state.set_value(&["building", "rooms", "MEETING", &slot, "board"], json!({}))?;
    state.set_value(&["building", "rooms", "MEETING", &slot, "visitedUser"], json!([]))?;
    state.set_value(&["building", "rooms", "MEETING", &slot, "infoShare"], json!({"ts":deadline,"reward":0}))?;
    ext_set(state, &["meetingBoard", "infoShare"], json!({"deadline":deadline}))?;
    ext_set(state, &["socialRelations", "shareVisitors"], json!({"share":deadline,"visitors":{}}))?;
    crate::mission::on_start_info_share(state, package, now)?;
    Ok(())
}

/// 只暴露真实投递的访客事实给 net；名片字段仍由所属分片读取并按客户端白名单投影。
pub fn building_visitors(state: &mut PlayerState, now: i64) -> Value {
    let recent = ext_get(state, &["socialRelations", "visitors"])
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    let deadline = meeting_slot(state)
        .and_then(|slot| state.get_i64(&["building", "rooms", "MEETING", &slot, "infoShare", "ts"]))
        .unwrap_or(0);
    let session = ext_get(state, &["socialRelations", "shareVisitors"]).unwrap_or(Value::Null);
    let sharing = if session.get("share").and_then(Value::as_i64) == Some(deadline) {
        session.get("visitors").and_then(Value::as_object).cloned().unwrap_or_default()
    } else {
        serde_json::Map::new()
    };
    let valid = |visitors: serde_json::Map<String, Value>| -> Value {
        Value::Object(visitors.into_iter().filter(|(uid, ts)| {
            !uid.is_empty() && ts.as_i64().is_some_and(|ts| ts > 0 && ts <= now)
        }).collect())
    };
    json!({"share":deadline,"recent":valid(recent),"sharing":valid(sharing)})
}

/// 到期发起者奖励固定为内容包 InitiatorBonus；同一截止时间只允许领取一次。
/// 访客人数只用于展示，不再参与奖励数值，亦不重新填充 socialReward.search。
pub fn claim_info_share_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    expected_share: i64,
) -> Result<bool, RuleError> {
    if crate::accrue::building_clock(state).is_some() {
        crate::accrue::accrue_building_outputs_to(state, Some(package), now)?;
    } else {
        let constants = crate::clue::load_clue_constants(package);
        crate::clue::accrue_meeting(state, Some(package), &constants, now)?;
        crate::accrue::accrue_char_ap(state, now)?;
    }
    accrue_info_share(state, Some(package), now)?;
    let Some(slot) = meeting_slot(state) else { return Ok(false); };
    let deadline = state.get_i64(&["building", "rooms", "MEETING", &slot, "infoShare", "ts"]).unwrap_or(0);
    if deadline <= 0 || deadline > now || deadline != expected_share
        || state.get_i64(&["building", "rooms", "MEETING", &slot, "infoShare", "reward"]).unwrap_or(0) <= 0
        || ext_get_i64(state, &["meetingBoard", "infoShare", "claimed"]) == Some(deadline)
    {
        return Ok(false);
    }
    let (_, bonus) = info_share_constants(Some(package));
    let point = state.get_i64(&["status", "socialPoint"]).unwrap_or(0);
    state.set_i64(&["status", "socialPoint"], point.saturating_add(bonus))?;
    state.set_i64(&["building", "rooms", "MEETING", &slot, "infoShare", "reward"], 0)?;
    ext_set_i64(state, &["meetingBoard", "infoShare", "claimed"], deadline)?;
    Ok(true)
}

/// 会客室槽位等级（building.roomSlots 里 roomId == MEETING 的第一个槽位，缺省 1）。
fn meeting_slot_level(state: &mut PlayerState) -> Option<i64> {
    let slots = state.get(&["building", "roomSlots"])?;
    for (_, slot) in slots.as_object()? {
        if slot.get("roomId").and_then(Value::as_str) == Some("MEETING") {
            return Some(slot.get("level").and_then(Value::as_i64).unwrap_or(1));
        }
    }
    None
}

/// 好友位以内容包的基础上限和已建会客室的当前相位为准。
pub fn friend_limit(package: Option<&Package>, state: &mut PlayerState) -> usize {
    const BASE: usize = 115;
    let Some(package) = package else {
        return BASE;
    };
    let base = package
        .root_record(crate::battle::GAME_DATA_TABLE, crate::battle::GAME_DATA_CLASS)
        .and_then(|row| row.i64("BaseMaxFriendNum"))
        .and_then(|value| usize::try_from(value).ok())
        .filter(|value| *value > 0)
        .unwrap_or(BASE);
    let extra = meeting_slot_level(state)
        .and_then(|level| level.checked_sub(1))
        .and_then(|index| usize::try_from(index).ok())
        .and_then(|index| {
            package.root_record(BUILDING_TABLE, BUILDING_ROOT_CLASS)?
                .table("MeetingData")?
                .list("Phases")?
                .table(index)?
                .i64("FriendSlotInc")
        })
        .and_then(|value| usize::try_from(value).ok())
        .unwrap_or(0);
    base.saturating_add(extra)
}

/// 单次情报分享/访问的信用量：building_data.MeetingData.Phases[level-1].FriendSlotInc，
/// 缺相位/值 <=0 时回退 creditGuaranteed（参考实现 _meetingCreditPerVisit）。
pub fn meeting_credit_per_visit(package: Option<&Package>, state: &mut PlayerState) -> i64 {
    let constants = match package {
        Some(package) => load_meeting_board_constants(package),
        None => MeetingBoardConstants::default(),
    };
    let level = meeting_slot_level(state).unwrap_or(1).max(1);
    if let Some(root) =
        package.and_then(|package| package.root_record(BUILDING_TABLE, BUILDING_ROOT_CLASS))
    {
        if let Some(phases) = root
            .table("MeetingData")
            .and_then(|data| data.list("Phases"))
        {
            if let Some(phase) = phases.table((level - 1) as usize) {
                if let Some(value) = phase.i64("FriendSlotInc").filter(|value| *value > 0) {
                    return value;
                }
            }
        }
    }
    constants.credit_guaranteed.max(1)
}

/// 情报分享结果（getInfoShareReward）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InfoShareOutcome {
    /// 本次有效访客数（好友列表长度，net 侧统计）。
    pub friend_count: i64,
    /// 每位访客入账的主动信用（friendSlotInc，缺省 creditGuaranteed）。
    pub credit_per_visit: i64,
    /// 入账后的 socialReward.search。
    pub search_credit: i64,
}

/// 读取会客室 socialReward（缺字段 → {daily:0,search:0}）。
fn social_reward_of(room: &Value) -> Value {
    match room.get("socialReward").filter(|value| value.is_object()) {
        Some(value) => value.clone(),
        None => json!({ "daily": 0, "search": 0 }),
    }
}

/// 情报分享：结算会客室干员 AP、推进 infoShare 会话、按访客数累积主动信用。
///
/// 对齐参考实现 getInfoShareReward（logic/meeting.ts:566）：validList 为好友名片列表，
/// 信用累积 = socialReward.search + friendCount × friendSlotInc，封顶 creditInitiativeLimit；
/// infoShare.reward = (daily + search > 0 ? 1 : 0)。
pub fn get_info_share_reward(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    friend_count: i64,
) -> Result<InfoShareOutcome, RuleError> {
    crate::accrue::accrue_char_ap(state, now)?;
    let constants = match package {
        Some(package) => load_meeting_board_constants(package),
        None => MeetingBoardConstants::default(),
    };
    let per_visit = meeting_credit_per_visit(package, state);
    let Some(slot_id) = meeting_slot(state) else {
        return Ok(InfoShareOutcome {
            friend_count,
            credit_per_visit: per_visit,
            search_credit: 0,
        });
    };
    let Some(room) = state.get(&["building", "rooms", "MEETING", slot_id.as_str()]) else {
        return Ok(InfoShareOutcome {
            friend_count,
            credit_per_visit: per_visit,
            search_credit: 0,
        });
    };
    let mut social_reward = social_reward_of(&room);
    let current_search = social_reward
        .get("search")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let search_credit = if friend_count > 0 {
        current_search
            .saturating_add(friend_count.saturating_mul(per_visit))
            .min(constants.credit_initiative_limit.max(1))
    } else {
        current_search
    };
    if search_credit != current_search {
        if let Some(object) = social_reward.as_object_mut() {
            object.insert("search".to_string(), json!(search_credit));
        }
        state.set_value(
            &[
                "building",
                "rooms",
                "MEETING",
                slot_id.as_str(),
                "socialReward",
            ],
            social_reward.clone(),
        )?;
    }
    let daily = social_reward
        .get("daily")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let reward = i64::from(daily.saturating_add(search_credit) > 0);
    let mut info_share = match room.get("infoShare").filter(|value| value.is_object()) {
        Some(value) => value.clone(),
        None => json!({ "ts": 0, "reward": 0 }),
    };
    if let Some(object) = info_share.as_object_mut() {
        object.insert("ts".to_string(), json!(now));
        object.insert("reward".to_string(), json!(reward));
    }
    state.set_value(
        &[
            "building",
            "rooms",
            "MEETING",
            slot_id.as_str(),
            "infoShare",
        ],
        info_share,
    )?;
    Ok(InfoShareOutcome {
        friend_count,
        credit_per_visit: per_visit,
        search_credit,
    })
}

/// 访问好友基建结果。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VisitOutcome {
    /// 本次是否计入访客信用（非好友/超限/重复访问 → false，不写状态）。
    pub credited: bool,
    /// 入账后的 status.socialPoint。
    pub social_point: i64,
}

/// 访问好友基建：访问方获得 visitorBonus 信用，每日上限 10 次、同一好友每日只计 1 次。
///
/// 对齐参考实现 visitBuilding（logic/misc.ts:631）：dayKey = floor(now/86400)，计数与
/// 已计次好友列表按自然日重置；每日计数落服务端专用分区
/// `dnExt.meetingBoard.visitCredit*`（不下发客户端）。好友关系由调用方（net）校验，规则层只做限次判定。
pub fn visit_building(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    friend_id: &str,
) -> Result<VisitOutcome, RuleError> {
    // 任务事件：访问好友基建（VisitBuilding）——参考实现在请求入口无条件计 1（不看是否计入信用）。
    if let Some(package) = package {
        crate::mission::on_visit_building(state, package)?;
    }
    let constants = match package {
        Some(package) => load_meeting_board_constants(package),
        None => MeetingBoardConstants::default(),
    };
    let social_point = state.get_i64(&["status", "socialPoint"]).unwrap_or(0);
    if friend_id.is_empty() {
        return Ok(VisitOutcome {
            credited: false,
            social_point,
        });
    }
    let day_key = now.div_euclid(86_400);
    let same_day = ext_get_i64(state, &["meetingBoard", "visitCreditDay"]) == Some(day_key);
    let used = if same_day {
        ext_get_i64(state, &["meetingBoard", "visitCreditCount"])
            .unwrap_or(0)
            .max(0)
    } else {
        0
    };
    let credited: Vec<String> = if same_day {
        match ext_get(state, &["meetingBoard", "visitCreditIds"]) {
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(|item| match item {
                    Value::String(text) => Some(text.clone()),
                    Value::Number(number) => Some(number.to_string()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        }
    } else {
        Vec::new()
    };
    if used >= 10 || credited.iter().any(|id| id == friend_id) {
        return Ok(VisitOutcome {
            credited: false,
            social_point,
        });
    }
    let bonus = constants.visitor_bonus.max(0);
    let next_point = social_point.saturating_add(bonus);
    state.set_i64(&["status", "socialPoint"], next_point)?;
    ext_set_i64(state, &["meetingBoard", "visitCreditDay"], day_key)?;
    ext_set_i64(
        state,
        &["meetingBoard", "visitCreditCount"],
        used.saturating_add(1),
    )?;
    let mut ids = credited;
    ids.push(friend_id.to_string());
    ext_set(
        state,
        &["meetingBoard", "visitCreditIds"],
        Value::Array(ids.into_iter().map(Value::String).collect()),
    )?;
    Ok(VisitOutcome {
        credited: true,
        social_point: next_point,
    })
}
