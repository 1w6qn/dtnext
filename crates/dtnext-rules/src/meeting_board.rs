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

use crate::clue::{CLUE_TABLE};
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
fn store_leave(
    state: &mut PlayerState,
    slot_id: &str,
    leave: &Value,
) -> Result<(), RuleError> {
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
    state.set_i64(&["status", "socialPoint"], social_point.saturating_add(reward))?;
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
pub fn start_info_share(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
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
        &["building", "rooms", "MEETING", slot_id.as_str(), "infoShare"],
        info_share,
    )?;
    Ok(())
}
