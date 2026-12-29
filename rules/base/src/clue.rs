//! 上板线索仍在库存中，以 inUse 标记。定时搜集受技能影响，每日线索均匀抽取。

mod accrual;
pub mod board;
mod gifts;
mod guarantee;
mod speed;
pub(crate) mod tendency;

pub use accrual::{accrue_meeting, initialize_collection, MeetingAccrual};
pub(crate) use accrual::{
    accrue_meeting_interval, collection_blocked, enable_remaining_points, next_clue_completion_at,
    refresh_collection, REMAINING_POINTS,
};
pub use gifts::{
    accept_clue_gift, ClueBoxOutcome, duplicate_giftable_clues, get_clue_box, held_clue_types,
    prepare_clue_gift, receive_clue_to_stock_at, ReceiveClueOutcome, refresh_received_clue_day,
};

use crate::timeline::ActivationFlag;
use dtnext_rules_core::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use crate::ext::{ext_get_i64, ext_read, ext_remove, ext_set_i64, ext_write};
use crate::skills::{buff_group_key, ActiveBuff, Operator};
use crate::room::room_members;
use crate::mood::{read_building_ap, MAX_AP, MOOD_AP_PER_POINT};
use crate::workshop::synthesis::load_char_names;

pub use tendency::{enable as enable_tendency, enabled as tendency_enabled, TENDENCY_SCOPE};

pub use dtnext_rules_core::tables::CLUE_TABLE;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClueConstants {
    pub inventory_limit: i64,
    pub output_basic_bonus: i64,
    pub output_operators_bonus: i64,
    pub transfer_bonus: i64,
    pub recycle_bonus: i64,
    pub expired_days: i64,
    pub factions: Vec<String>,
    numbers: BTreeMap<String, Vec<i64>>,
    clue_point_limit: i64,
    receive_bonuses: BTreeMap<i64, i64>,
}

impl ClueConstants {
    pub fn expiry_seconds(&self) -> i64 {
        self.expired_days * 86_400
    }

    pub fn gift_expiry(&self, sent: i64) -> i64 {
        // 收件箱与接收库沿用同一截止时间，抓包均落在到期日的国服 03:59:59。
        crate::reset::latest_game_day_start(sent)
            .saturating_add(self.expiry_seconds()).saturating_add(86_399)
    }

    pub fn receive_bonus(&self, nth: i64) -> i64 {
        self.receive_bonuses.get(&nth).copied().unwrap_or_default()
    }
}

fn receive_bonuses(root: Record<'_>) -> Option<BTreeMap<i64, i64>> {
    let rows = root.list("ReceiveTimeBonus")?;
    let mut bonuses = BTreeMap::new();
    for index in 0..rows.len() {
        let row = rows.table(index)?;
        let nth = row.i64("ReceiveTimes").filter(|n| *n > 0)?;
        let bonus = row.i64("ReceiveBonus")?;
        if bonus < 0 || bonuses.insert(nth, bonus).is_some() {
            return None;
        }
    }
    Some(bonuses)
}

pub fn load_clue_constants(package: &Package) -> RuleResult<std::sync::Arc<ClueConstants>> {
    package.cached_projection(|| parse_clue_constants(package).map(std::sync::Arc::new))
        .as_ref().clone()
}

fn parse_clue_constants(package: &Package) -> RuleResult<ClueConstants> {
    let root = package.root(CLUE_TABLE)
        .or_internal("内容包缺少线索配置")?;
    let nonnegative = |field, min| root.i64(field).filter(|&n| n >= min)
        .ok_or_else(|| RuleError::internal(format!("内容包线索参数缺失或无效：{field}")));
    let rows = root.list("ClueTypes").filter(|rows| !rows.is_empty())
        .or_internal("内容包缺少线索阵营")?;
    let mut factions: Vec<String> = Vec::with_capacity(rows.len());
    for index in 0..rows.len() {
        let faction = rows.table(index).and_then(|row| row.nonempty_str("ClueType"))
            .filter(|name| !factions.iter().any(|prior| prior.as_str() == *name))
            .or_internal("内容包线索阵营缺失或重复")?;
        factions.push(faction.to_owned());
    }
    let mut numbers: BTreeMap<_, Vec<i64>> = factions.iter().cloned()
        .map(|faction| (faction, Vec::new())).collect();
    for clue in root.records("Clues") {
        let variants = clue.nonempty_str("ClueType")
            .and_then(|faction| numbers.get_mut(faction))
            .or_internal("线索编号未关联已知阵营")?;
        let number = clue.i64("Number")
            .filter(|n| *n > 0 && !variants.contains(n))
            .or_internal("线索编号缺失或重复")?;
        variants.push(number);
    }
    if numbers.values().any(Vec::is_empty) {
        return Err(RuleError::internal("线索阵营缺少可生成的编号"));
    }
    let expired_days = nonnegative("ExpiredDays", 1)?;
    expired_days.checked_mul(86_400).or_internal("线索过期时间溢出")?;
    Ok(ClueConstants {
        inventory_limit: nonnegative("InventoryLimit", 1)?,
        output_basic_bonus: nonnegative("OutputBasicBonus", 0)?,
        output_operators_bonus: nonnegative("OutputOperatorsBonus", 0)?,
        transfer_bonus: nonnegative("TransferBonus", 0)?,
        recycle_bonus: nonnegative("RecycleBonus", 0)?,
        expired_days,
        factions,
        numbers,
        clue_point_limit: nonnegative("CluePointLimit", 1)?,
        receive_bonuses: receive_bonuses(root).or_internal("内容包线索接收奖励表缺失或档位无效")?,
    })
}

const ROOM_FIELDS: [&str; 12] = [
    "ownStock",
    "receiveStock",
    "board",
    "dailyReward",
    "socialReward",
    "infoShare",
    "received",
    "state",
    "speed",
    "processPoint",
    "lastUpdateTime",
    "completeWorkTime",
];

fn load_meeting(state: &mut PlayerState) -> Option<(String, Value)> {
    let (slot_id, room) = state.object_rows(&["building", "rooms", "MEETING"])?.next()?;
    Some((slot_id.to_string(), room.to_value()))
}

fn commit_room(state: &mut PlayerState, slot_id: &str, old: &Value, new: &Value) -> RuleResult {
    for field in ROOM_FIELDS {
        let before = &old[field];
        let after = &new[field];
        if before == after {
            continue;
        }
        if field == "board" {
            if let Some(entries) = before.as_object() {
                for key in entries.keys().filter(|key| after.get(key.as_str()).is_none()) {
                    state.remove_value_with_delta(&[
                        "building", "rooms", "MEETING", slot_id, "board", key,
                    ])?;
                }
            }
        }
        state.set_value(&["building", "rooms", "MEETING", slot_id, field], after)?;
    }
    Ok(())
}

fn add_social_point(state: &mut PlayerState, amount: i64) -> RuleResult<i64> {
    if amount == 0 {
        return Ok(state.get_i64_or_zero(&["status", "socialPoint"]));
    }
    crate::item::Resource::Wallet(dtnext_state::WalletCurrency::SocialPoint).credit(state, amount)
}

fn roll(uid: &str, now: i64, salt: u64) -> f64 {
    let hash = crate::random::fnv1a(&[uid.as_bytes()]);
    let mut x = hash
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add((now as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9))
        .wrapping_add(salt.wrapping_mul(0x94D0_49BB_1331_11EB));
    crate::random::next_f64(&mut x)
}

fn pick_faction(constants: &ClueConstants, uid: &str, now: i64, salt: u64) -> String {
    let factions = &constants.factions;
    let index = ((roll(uid, now, salt) * factions.len() as f64) as usize)
        .min(factions.len().saturating_sub(1));
    factions[index].clone()
}

/// 每份线索的基准时长（秒）：20 小时 @100% 速度（PRTS 会客室页）。
pub const CLUE_BASE_SECONDS: i64 = 72_000;

/// 会客室等级基础效率（107% / 109% / 111%，PRTS 会客室页）。
pub const MEETING_PHASE_EFFICIENCY: [f64; 3] = [1.07, 1.09, 1.11];

const DAILY_CLUE_DAY: [&str; 2] = ["clue", "day"];
const GUARANTEE_ENABLED_AT: &[&str] = &["clue", "guaranteeEnabledAt"];
pub const ELAPSED_IDLE: ActivationFlag = ActivationFlag(&["clue", "elapsedIdleSince"]);

activation_switch!(GUARANTEE_ENABLED_AT, guarantee_enabled, enable_guarantee);

fn refresh_daily_boundary(
    state: &mut PlayerState,
    slot: &str,
    room: &mut Value,
    constants: &ClueConstants,
    now: i64,
) -> RuleResult<bool> {
    let today = crate::reset::game_day_key(now);
    let previous = ext_get_i64(state, &DAILY_CLUE_DAY).or_else(|| crate::reset::imported_day(state));
    if previous.is_some_and(|day| day >= today) {
        return Ok(false);
    }
    ext_set_i64(state, &DAILY_CLUE_DAY, today)?;
    // 未记录导入日期时，保留同日尚未领取的线索和已领取的信用状态。
    if previous.is_none() && room["dailyReward"].is_object()
        && room.field_i64("lastUpdateTime").is_some_and(|ts| crate::reset::game_day_key(ts) == today)
    {
        return Ok(false);
    }
    let staffed = crate::construction::completed_room_level(state, slot, "MEETING").is_some_and(|level| level > 0)
        && room_members(state, slot).next().is_some();
    if staffed {
        let producers = clue_producers(state, slot)?;
        room["dailyReward"] = make_clue(state, constants, now, (now, [1, 2, 3]), None, None, producers)?;
        room["socialReward"]["daily"] = json!(constants.output_basic_bonus);
    } else {
        room["dailyReward"] = Value::Null;
    }
    Ok(true)
}

fn clue_producers(state: &mut PlayerState, slot: &str) -> RuleResult<Vec<Value>> {
    room_members(state, slot).map(|inst| {
        let key = inst.to_string();
        let operator = Operator::read(state, &key).or_internal("会客室进驻干员不存在")?;
        let mut producer = json!({
            "charId": operator.id,
            "level": operator.level,
            "evolvePhase": operator.phase,
        });
        if let Some(skin) = state.get_str(&["troop", "chars", &key, "skin"]) {
            producer["skin"] = Value::String(skin);
        }
        Ok(producer)
    }).collect()
}

fn make_clue(
    state: &mut PlayerState,
    constants: &ClueConstants,
    now: i64,
    (seed_time, [faction_salt, number_salt, serial_salt]): (i64, [u64; 3]),
    stable_serial: Option<i64>,
    guaranteed: Option<&str>,
    producers: Vec<Value>,
) -> RuleResult<Value> {
    let uid = state.uid()
        .unwrap_or_else(|| "0".to_string());
    let nick_name = state.get_str(&["status", "nickName"]).unwrap_or_default();
    let nick_number = match state.get(&["status", "nickNumber"]) {
        Some(Value::String(text)) => text,
        Some(Value::Number(number)) => number.to_string(),
        _ => String::new(),
    };
    let faction =
        guaranteed.map_or_else(|| pick_faction(constants, &uid, seed_time, faction_salt), str::to_owned);
    let variants = constants.numbers.get(&faction).or_internal("线索阵营未配置")?;
    let number = variants[(roll(&uid, seed_time, number_salt) * variants.len() as f64) as usize];
    let serial = stable_serial.map(|serial| 10_000_u64 + serial as u64)
        .unwrap_or_else(|| 1000 + (roll(&uid, seed_time, serial_salt) * 9000.0) as u64);
    let clue_id = format!("{uid}#{serial}#{now}");
    // 原生线索的 uid 为 int，本地非数字账号仍保留自己的标识。
    let sender = uid.parse::<i32>().map(Value::from).unwrap_or_else(|_| Value::String(uid));
    Ok(json!({
        "id": clue_id,
        "type": faction,
        "number": number,
        "uid": sender,
        "name": nick_name,
        "nickNum": nick_number,
        "chars": producers,
        "inUse": 0,
    }))
}

pub(crate) const STOCK_KEYS: [&str; 2] = ["ownStock", "receiveStock"];

pub(crate) fn stocks(room: &Value) -> impl Iterator<Item = &Value> {
    STOCK_KEYS.into_iter().filter_map(move |key| room.field_array(key)).flatten()
}

fn take_stock(room: &mut Value, key: &str) -> Vec<Value> {
    room.get_mut(key)
        .and_then(Value::as_array_mut)
        .map(std::mem::take)
        .unwrap_or_default()
}

fn find_clue(list: &[Value], id: &str) -> Option<usize> {
    list.iter()
        .position(|clue| clue.field_str("id") == Some(id))
}

fn board_of(room: &Value) -> Value {
    room.get("board")
        .filter(|value| value.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}))
}

fn clear_board_entries(room: &mut Value, remove: impl Fn(&str) -> bool) {
    let map = some_or!(room.get_mut("board").and_then(Value::as_object_mut), return);
    let dead: Vec<_> = map.iter()
        .filter(|(_, id)| id.as_str().is_some_and(&remove))
        .map(|(ty, _)| ty.clone())
        .collect();
    for ty in dead {
        map.remove(&ty);
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DailyClueOutcome {
    pub granted: bool,
    pub faction: String,
    pub clue_id: String,
}

pub fn get_daily_clue(
    state: &mut PlayerState,
    constants: &ClueConstants,
    now: i64,
) -> RuleResult<DailyClueOutcome> {
    let mut outcome = DailyClueOutcome::default();
    let (slot_id, old) = some_or!(load_meeting(state), return Ok(outcome));
    let mut room = old.clone();
    refresh_daily_boundary(state, &slot_id, &mut room, constants, now)?;
    if room["dailyReward"].is_object()
        && (room.field_array("ownStock").map_or(0, Vec::len) as i64) < constants.inventory_limit
    {
        let clue = room["dailyReward"].take();
        let id = clue.field_str("id").or_internal("每日线索缺少 ID")?;
        let mut own = take_stock(&mut room, "ownStock");
        if find_clue(&own, id).is_none() {
            outcome.clue_id = id.to_owned();
            outcome.faction = clue.field_str("type").or_internal("每日线索缺少阵营")?.to_owned();
            outcome.granted = true;
            own.push(clue);
        }
        room["ownStock"] = Value::Array(own);
    }
    commit_room(state, &slot_id, &old, &room)?;
    Ok(outcome)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BoardOutcome {
    pub changed: bool,
    pub count: usize,
}

fn release_board_clue(room: &mut Value, clue_id: &str) {
    for key in STOCK_KEYS {
        let list = some_or!(room.get_mut(key).and_then(Value::as_array_mut), continue);
        if let Some(index) = find_clue(list, clue_id) {
            list[index]["inUse"] = json!(0);
        }
    }
}

pub fn put_clue_to_the_board(state: &mut PlayerState, clue_id: &str, now: i64) -> RuleResult<BoardOutcome> {
    let mut outcome = BoardOutcome::default();
    if clue_id.is_empty() {
        return Ok(outcome);
    }
    let (slot_id, old) = some_or!(load_meeting(state), return Ok(outcome));
    let mut room = old.clone();
    let Some((key, index)) = STOCK_KEYS.into_iter().find_map(|key| {
        let index = find_clue(room.field_array(key)?, clue_id)?;
        Some((key, index))
    }) else {
        return Ok(outcome);
    };
    let clue = &room[key][index];
    if clue.field_i64("ts").is_some_and(|ts| ts <= now) {
        return Ok(outcome);
    }
    let ty = some_or!(clue.field_str("type"), return Ok(outcome));
    let ty = ty.to_string();
    let mut board = board_of(&room);
    if let Some(previous) = board[&ty].as_str().filter(|id| *id != clue_id) {
        release_board_clue(&mut room, previous);
    }
    room[key][index]["inUse"] = json!(1);
    board[&ty] = Value::String(clue_id.to_string());
    room["board"] = board;
    commit_room(state, &slot_id, &old, &room)?;
    outcome.changed = true;
    outcome.count = 1;
    Ok(outcome)
}

/// 快捷置入只填空槽；同一阵营优先使用到期最早的已持有线索。
pub fn put_clue_to_the_board_auto(
    state: &mut PlayerState,
    constants: &ClueConstants,
    now: i64,
) -> RuleResult<BoardOutcome> {
    let mut outcome = BoardOutcome::default();
    let (slot_id, old) = some_or!(load_meeting(state), return Ok(outcome));
    let mut room = old.clone();
    let mut board = board_of(&room);
    for faction in &constants.factions {
        if board.get(faction).and_then(Value::as_str).is_some_and(|id| !id.is_empty()) {
            continue;
        }
        let next = STOCK_KEYS.into_iter().filter_map(|key| {
            let (expires, index) = room.field_array(key)?.iter().enumerate().filter_map(|(index, clue)| {
                if clue.field_str("type") != Some(faction.as_str())
                    || clue.field_str("id").is_none_or(str::is_empty)
                    || clue.field_i64("inUse").unwrap_or(0) != 0
                {
                    return None;
                }
                let expires = clue.field_i64("ts").unwrap_or(i64::MAX);
                (expires > now).then_some((expires, index))
            }).min()?;
            Some((expires, key, index))
        }).min_by_key(|&(expires, _, _)| expires);
        let Some((_, key, index)) = next else {
            continue;
        };
        board[faction] = room[key][index]["id"].clone();
        room[key][index]["inUse"] = json!(1);
        outcome.count += 1;
    }
    if outcome.count == 0 {
        return Ok(outcome);
    }
    room["board"] = board;
    commit_room(state, &slot_id, &old, &room)?;
    outcome.changed = true;
    Ok(outcome)
}

pub fn take_clue_from_board(state: &mut PlayerState, ty: &str) -> RuleResult<BoardOutcome> {
    let mut outcome = BoardOutcome::default();
    if ty.is_empty() {
        return Ok(outcome);
    }
    let (slot_id, old) = some_or!(load_meeting(state), return Ok(outcome));
    let mut room = old.clone();
    let mut board = board_of(&room);
    let map = some_or!(board.as_object_mut(), return Ok(outcome));
    let clue_id = some_or!(map.remove(ty).and_then(|v| v.as_str().map(str::to_string)), return Ok(outcome));
    room["board"] = board;
    release_board_clue(&mut room, &clue_id);
    commit_room(state, &slot_id, &old, &room)?;
    outcome.changed = true;
    Ok(outcome)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DeleteClueOutcome {
    pub deleted: bool,
    pub social_point: i64,
}

pub fn delete_own_clue(
    state: &mut PlayerState,
    constants: &ClueConstants,
    clue_id: &str,
    package: Option<&Package>,
    now: i64,
) -> RuleResult<DeleteClueOutcome> {
    let outcome = delete_clue(state, clue_id, "ownStock", Some(constants.recycle_bonus))?;
    if outcome.deleted {
        let package = package.or_internal("线索回收需要内容包")?;
        accrual::resume_collection(state, package, constants, now)?;
    }
    Ok(outcome)
}

pub fn delete_receive_clue(state: &mut PlayerState, clue_id: &str) -> RuleResult<DeleteClueOutcome> {
    delete_clue(state, clue_id, "receiveStock", None)
}

fn delete_clue(
    state: &mut PlayerState, clue_id: &str, stock: &str, bonus: Option<i64>,
) -> RuleResult<DeleteClueOutcome> {
    let mut outcome = DeleteClueOutcome::default();
    if clue_id.is_empty() {
        return Ok(outcome);
    }
    let (slot_id, old) = some_or!(load_meeting(state), return Ok(outcome));
    let mut room = old.clone();
    let list = some_or!(room.get_mut(stock).and_then(Value::as_array_mut), return Ok(outcome));
    let before = list.len();
    list.retain(|clue| clue.field_str("id") != Some(clue_id));
    if list.len() == before {
        return Ok(outcome);
    }
    clear_board_entries(&mut room, |id| id == clue_id);
    commit_room(state, &slot_id, &old, &room)?;
    if let Some(bonus) = bonus {
        outcome.social_point = add_social_point(state, bonus)?;
    }
    outcome.deleted = true;
    Ok(outcome)
}

fn purge_expired(room: &mut Value, now: i64) -> usize {
    let mut removed = 0;
    for key in STOCK_KEYS {
        let Some(list) = room.get_mut(key).and_then(Value::as_array_mut) else { continue };
        let before = list.len();
        // 原生自有线索没有 ts，不能在打开收件箱时给它们加上失效时间。
        list.retain(|clue| clue.field_i64("ts").is_none_or(|ts| ts > now));
        removed += before - list.len();
    }
    if removed > 0 {
        let alive: BTreeSet<_> = stocks(room).filter_map(|clue| clue.field_str("id").map(str::to_owned)).collect();
        clear_board_entries(room, |id| !alive.contains(id));
    }
    removed
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MeetingRewardOutcome {
    pub rewards: Vec<crate::RewardBundle>,
}

fn pending_credit(value: &Value, unit: i64) -> i64 {
    match value {
        Value::Bool(true) => unit,
        _ => value.as_i64().unwrap_or(0),
    }
}

pub fn get_meetingroom_reward(
    state: &mut PlayerState, constants: &ClueConstants, types: &[i64],
) -> RuleResult<MeetingRewardOutcome> {
    let mut outcome = MeetingRewardOutcome::default();
    let (slot_id, old) = some_or!(load_meeting(state), return Ok(outcome));
    let mut pending = old["socialReward"].clone();
    let mut amount = 0i64;
    // 客户端按来源请求，结算时新产生的其他来源信用留待下次领取。
    for (ty, key, bonus) in [
        (0, "daily", constants.output_basic_bonus),
        (1, "search", constants.output_operators_bonus),
    ] {
        if !types.contains(&ty) {
            continue;
        }
        let credit = pending_credit(&pending[key], bonus);
        if credit > 0 {
            amount = amount.checked_add(credit).or_internal("会客室待领信用溢出")?;
            pending[key] = json!(0);
            outcome.rewards.push(crate::RewardBundle::new("SOCIAL_PT", credit, "SOCIAL_PT"));
        }
    }
    if amount > 0 {
        add_social_point(state, amount)?;
        state.set_value(&["building", "rooms", "MEETING", &slot_id, "socialReward"], pending)?;
    }
    Ok(outcome)
}
