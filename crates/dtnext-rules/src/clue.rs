//! 会客室与线索：线索盒/每日线索/收发/留言板/信用点（M2 第三十八切片）。
//!
//! 语义对齐参考实现 DoctorateTs app/game/modules/building/logic/meeting.ts：
//! - 会客室（MEETING）首个槽位的 ownStock（自有线索）/ receiveStock（好友赠送）/ board
//!   （留言板，{[阵营]: clueId}）/ dailyReward（当日线索）/ socialReward（信用点）/
//!   clueReceiveCount（当日接收计次）/ infoShare（情报分享会话）。
//! - 线索对象对齐官方存档：{id, type, number, uid, name, nickNum, chars, inUse, ts}；
//!   自有/接收线索都带绝对过期时间戳 ts（now + expiredDays×86400），过期即从库存移除；
//!   上板线索保留在 ownStock 里、以 inUse=1 标记（官方模型，不是移动）。
//! - 信用经济（clue_data 常数）：产出线索 +20（outputBasicBonus）、转赠 +20（transferBonus）、
//!   回收自有线索 +5（recycleBonus）、接收好友线索第 1/2/3 张 +15/10/5（receiveTimeBonus）。
//! - 红点：pushFlags.hasClues = 存在 inUse=0 的线索。
//!
//! 与参考实现的已知差异：
//! - 派系抽取用「均匀权重 + (uid, now, 库存) 派生的确定性伪随机」（参考实现按在岗干员技能加权、
//!   用全局随机数）；WAL 重放凭 now 与库存复现同一张线索，delta 逐字一致。
//! - 无社交/好友系统：sendClue 把线索投进本玩家的 receiveStock（与参考实现相同的简化），
//!   好友列表/访客/情报分享收益（getClueFriendList / getInfoShareReward）留待社交切片。
//! - getMeetingroomReward 按参考实现一次性发放 socialReward{daily+search} 并清零。

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::RuleError;

/// clue_data 表名与根记录类名。
pub const CLUE_TABLE: &str = "clue_data";
const CLUE_ROOT_CLASS: &str = "clz_Torappu_MeetingClueData";

/// 缺表/缺字段时的官方缺省值（与 clue_data.json 实测一致）。
const DEFAULT_INVENTORY_LIMIT: i64 = 10;
const DEFAULT_OUTPUT_BASIC_BONUS: i64 = 20;
const DEFAULT_TRANSFER_BONUS: i64 = 20;
const DEFAULT_RECYCLE_BONUS: i64 = 5;
const DEFAULT_EXPIRED_DAYS: i64 = 10;
/// 缺表时的阵营清单（clue_data.ClueTypes 实测 7 个）。
const DEFAULT_FACTIONS: [&str; 7] = [
    "RHINE",
    "PENGUIN",
    "BLACKSTEEL",
    "URSUS",
    "GLASGOW",
    "KJERAG",
    "RHODES",
];
/// 接收好友线索第 1/2/3 张的信用（receiveTimeBonus 实测 15/10/5）。
const DEFAULT_RECEIVE_BONUS: [i64; 3] = [15, 10, 5];

/// 会客室相关常数（从内容包读，逐项回退官方缺省值）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClueConstants {
    /// 自有线索库上限（clue_data.InventoryLimit，实测 10）。
    pub inventory_limit: i64,
    /// 每产出 1 张线索的信用（outputBasicBonus）。
    pub output_basic_bonus: i64,
    /// 转赠 1 张线索的信用（transferBonus）。
    pub transfer_bonus: i64,
    /// 回收 1 张自有线索的信用（recycleBonus）。
    pub recycle_bonus: i64,
    /// 线索过期天数（expiredDays）。
    pub expired_days: i64,
    /// 阵营清单（clue_data.ClueTypes 顺序）。
    pub factions: Vec<String>,
}

impl Default for ClueConstants {
    fn default() -> Self {
        Self {
            inventory_limit: DEFAULT_INVENTORY_LIMIT,
            output_basic_bonus: DEFAULT_OUTPUT_BASIC_BONUS,
            transfer_bonus: DEFAULT_TRANSFER_BONUS,
            recycle_bonus: DEFAULT_RECYCLE_BONUS,
            expired_days: DEFAULT_EXPIRED_DAYS,
            factions: DEFAULT_FACTIONS.iter().map(|f| f.to_string()).collect(),
        }
    }
}

impl ClueConstants {
    /// 线索过期秒数（expiredDays × 86400）。
    pub fn expiry_seconds(&self) -> i64 {
        self.expired_days.max(1) * 86_400
    }

    /// 本日接收第 n 张好友线索的信用（n 从 1 起；第 4 张起 0）。
    pub fn receive_bonus(&self, nth: i64) -> i64 {
        if nth <= 0 || nth as usize > DEFAULT_RECEIVE_BONUS.len() {
            return 0;
        }
        DEFAULT_RECEIVE_BONUS[(nth - 1) as usize]
    }
}

/// 从内容包读会客室常数（缺表/缺字段逐项回退官方缺省值）。
pub fn load_clue_constants(package: &Package) -> ClueConstants {
    let mut out = ClueConstants::default();
    let Some(root) = package.root_record(CLUE_TABLE, CLUE_ROOT_CLASS) else {
        return out;
    };
    if let Some(v) = root.i64("InventoryLimit").filter(|v| *v > 0) {
        out.inventory_limit = v;
    }
    if let Some(v) = root.i64("OutputBasicBonus").filter(|v| *v >= 0) {
        out.output_basic_bonus = v;
    }
    if let Some(v) = root.i64("TransferBonus").filter(|v| *v >= 0) {
        out.transfer_bonus = v;
    }
    if let Some(v) = root.i64("RecycleBonus").filter(|v| *v >= 0) {
        out.recycle_bonus = v;
    }
    if let Some(v) = root.i64("ExpiredDays").filter(|v| *v > 0) {
        out.expired_days = v;
    }
    if let Some(types) = root.list("ClueTypes") {
        let mut factions = Vec::with_capacity(types.len());
        for i in 0..types.len() {
            if let Some(ty) = types.table(i).and_then(|row| row.str("ClueType")) {
                factions.push(ty.to_string());
            }
        }
        if !factions.is_empty() {
            out.factions = factions;
        }
    }
    out
}

/// 会客室库存字段（比较后只写真正变化的字段，delta 保持叶子级）。
const ROOM_FIELDS: [&str; 8] = [
    "ownStock",
    "receiveStock",
    "board",
    "dailyReward",
    "socialReward",
    "infoShare",
    "expiredReward",
    "received",
];

/// 读取会客室首个槽位：(slotId, room 对象克隆)。
fn load_meeting(state: &mut PlayerState) -> Option<(String, Value)> {
    let rooms = state.get(&["building", "rooms", "MEETING"])?;
    let map = rooms.as_object()?;
    let (slot_id, room) = map.iter().next()?;
    Some((slot_id.clone(), room.clone()))
}

/// 写会客室槽位的单个字段（叶子路径，delta 只带这个字段）。
fn store_room(
    state: &mut PlayerState,
    slot_id: &str,
    field: &str,
    value: Value,
) -> Result<(), RuleError> {
    state.set_value(
        &["building", "rooms", "MEETING", slot_id, field],
        value,
    )?;
    Ok(())
}

/// 把改动过的会客室字段落库（只写与旧值不同的字段）。
fn commit_room(
    state: &mut PlayerState,
    slot_id: &str,
    old: &Value,
    new: &Value,
) -> Result<(), RuleError> {
    for field in ROOM_FIELDS {
        let before = old.get(field).cloned().unwrap_or(Value::Null);
        let after = new.get(field).cloned().unwrap_or(Value::Null);
        if before != after {
            store_room(state, slot_id, field, after)?;
        }
    }
    Ok(())
}

/// 会客室红点：存在未上板（inUse=0）线索时为 1，否则 0。
fn refresh_clue_flag(state: &mut PlayerState, room: &Value) -> Result<(), RuleError> {
    let mut pending = false;
    for key in ["ownStock", "receiveStock"] {
        if let Some(list) = room.get(key).and_then(Value::as_array) {
            for clue in list {
                if clue.get("inUse").and_then(Value::as_i64).unwrap_or(0) == 0 {
                    pending = true;
                }
            }
        }
    }
    let target = i64::from(pending);
    if state.get_i64(&["pushFlags", "hasClues"]) != Some(target) {
        if state.get(&["pushFlags"]).is_none() {
            state.set_value(&["pushFlags"], json!({ "hasClues": target }))?;
        } else {
            state.set_i64(&["pushFlags", "hasClues"], target)?;
        }
    }
    Ok(())
}

/// 加社交点（信用）。
fn add_social_point(state: &mut PlayerState, amount: i64) -> Result<i64, RuleError> {
    if amount == 0 {
        return Ok(state.get_i64(&["status", "socialPoint"]).unwrap_or(0));
    }
    let current = state.get_i64(&["status", "socialPoint"]).unwrap_or(0);
    let next = current.saturating_add(amount);
    state.set_i64(&["status", "socialPoint"], next)?;
    Ok(next)
}

/// 会客室是否有进驻干员（空会客室不发放每日线索）。
fn meeting_staffed(state: &mut PlayerState) -> bool {
    let Some(slots) = state.get(&["building", "roomSlots"]) else {
        return false;
    };
    let Some(map) = slots.as_object() else {
        return false;
    };
    map.values().any(|slot| {
        slot.get("roomId").and_then(Value::as_str) == Some("MEETING")
            && slot
                .get("charInstIds")
                .and_then(Value::as_array)
                .map(|list| !list.is_empty())
                .unwrap_or(false)
    })
}

/// 确定性伪随机数（splitmix64）：同 uid/时刻/库存 → 同一张线索（WAL 重放逐字一致）。
fn roll(uid: &str, now: i64, salt: u64) -> f64 {
    let mut hash: u64 = 0xCBF2_9CE4_8422_2325;
    for byte in uid.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
    }
    let mut x = hash
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add((now as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9))
        .wrapping_add(salt.wrapping_mul(0x94D0_49BB_1331_11EB));
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = x;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    ((z >> 11) as f64) / ((1u64 << 53) as f64)
}

/// 按阵营清单均匀抽一个派系（确定性）。
fn pick_faction(constants: &ClueConstants, uid: &str, now: i64, salt: u64) -> String {
    let factions = &constants.factions;
    if factions.is_empty() {
        return "RHINE".to_string();
    }
    let index = ((roll(uid, now, salt) * factions.len() as f64) as usize)
        .min(factions.len().saturating_sub(1));
    factions[index].clone()
}

fn array_of<'a>(room: &'a Value, key: &str) -> Vec<Value> {
    room.get(key)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn find_clue(list: &[Value], id: &str) -> Option<usize> {
    list.iter()
        .position(|clue| clue.get("id").and_then(Value::as_str) == Some(id))
}

fn board_of(room: &Value) -> Value {
    room.get("board")
        .filter(|value| value.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}))
}

/// 清理留言板中指向指定线索 id 的条目（board = {[type]: clueId}）。
fn clear_board_entry(room: &mut Value, clue_id: &str) -> bool {
    let mut board = board_of(room);
    let mut changed = false;
    if let Some(map) = board.as_object_mut() {
        let dead: Vec<String> = map
            .iter()
            .filter(|(_, id)| id.as_str() == Some(clue_id))
            .map(|(ty, _)| ty.clone())
            .collect();
        for ty in dead {
            map.remove(&ty);
            changed = true;
        }
    }
    if changed {
        room["board"] = board;
    }
    changed
}

/// 每日线索结果。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DailyClueOutcome {
    /// 是否真的发放了一张线索。
    pub granted: bool,
    /// 抽中的阵营。
    pub faction: String,
    /// 新线索 id。
    pub clue_id: String,
    /// 发放后的社交点（日志用）。
    pub social_point: i64,
}

/// 获取每日线索（每日一条；空会客室/已领/满库时不发放）。
pub fn get_daily_clue(
    state: &mut PlayerState,
    constants: &ClueConstants,
    now: i64,
) -> Result<DailyClueOutcome, RuleError> {
    let mut outcome = DailyClueOutcome::default();
    let Some((slot_id, old)) = load_meeting(state) else {
        return Ok(outcome);
    };
    // 当日已有 dailyReward（官方存档为对象；历史存档可能是 null）→ 已领
    if old.get("dailyReward").map(|v| !v.is_null()).unwrap_or(false) {
        return Ok(outcome);
    }
    if !meeting_staffed(state) {
        return Ok(outcome);
    }
    let mut room = old.clone();
    let mut own = array_of(&room, "ownStock");
    if own.len() as i64 >= constants.inventory_limit {
        return Ok(outcome);
    }
    let uid = state
        .get_str(&["status", "uid"])
        .unwrap_or_else(|| "0".to_string());
    let nick_name = state.get_str(&["status", "nickName"]).unwrap_or_default();
    let nick_number = state.get_str(&["status", "nickNumber"]).unwrap_or_default();
    let faction = pick_faction(constants, &uid, now, 1);
    let number = 1 + (roll(&uid, now, 2) * 3.0) as i64;
    let serial = 1000 + (roll(&uid, now, 3) * 9000.0) as i64;
    let clue_id = format!("{uid}#{serial}#{now}");
    let clue = json!({
        "id": clue_id,
        "type": faction,
        "number": number,
        "uid": uid,
        "name": nick_name,
        "nickNum": nick_number,
        "chars": [],
        "inUse": 0,
        "ts": now.saturating_add(constants.expiry_seconds()),
    });
    own.push(clue.clone());
    room["ownStock"] = Value::Array(own);
    room["dailyReward"] = clue.clone();
    commit_room(state, &slot_id, &old, &room)?;
    let social_point = add_social_point(state, constants.output_basic_bonus)?;
    refresh_clue_flag(state, &room)?;
    outcome.granted = true;
    outcome.faction = faction;
    outcome.clue_id = clue_id;
    outcome.social_point = social_point;
    Ok(outcome)
}

/// 发送线索结果。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SendClueOutcome {
    /// 是否真的送出了一张线索。
    pub sent: bool,
    /// 送出的线索 id（空 = 未发送）。
    pub clue_id: String,
    /// 发送后的社交点（日志用）。
    pub social_point: i64,
}

/// 发送线索（ownStock → receiveStock，uid 改记为接收方）。
pub fn send_clue(
    state: &mut PlayerState,
    constants: &ClueConstants,
    clue_id: &str,
    friend_id: &str,
    now: i64,
) -> Result<SendClueOutcome, RuleError> {
    let mut outcome = SendClueOutcome::default();
    if clue_id.is_empty() {
        return Ok(outcome);
    }
    let Some((slot_id, old)) = load_meeting(state) else {
        return Ok(outcome);
    };
    let mut room = old.clone();
    let mut own = array_of(&room, "ownStock");
    let Some(index) = find_clue(&own, clue_id) else {
        return Ok(outcome);
    };
    let mut clue = own.remove(index);
    if friend_id.is_empty() {
        return Ok(outcome);
    }
    clue["uid"] = Value::String(friend_id.to_string());
    clue["ts"] = json!(now.saturating_add(constants.expiry_seconds()));
    let mut receive = array_of(&room, "receiveStock");
    receive.push(clue);
    room["ownStock"] = Value::Array(own);
    room["receiveStock"] = Value::Array(receive);
    commit_room(state, &slot_id, &old, &room)?;
    let social_point = add_social_point(state, constants.transfer_bonus)?;
    refresh_clue_flag(state, &room)?;
    outcome.sent = true;
    outcome.clue_id = clue_id.to_string();
    outcome.social_point = social_point;
    Ok(outcome)
}

/// 自动发送线索（送出库存里的第一张）。
pub fn send_clue_auto(
    state: &mut PlayerState,
    constants: &ClueConstants,
    now: i64,
) -> Result<SendClueOutcome, RuleError> {
    let mut outcome = SendClueOutcome::default();
    let Some((_, room)) = load_meeting(state) else {
        return Ok(outcome);
    };
    let own = array_of(&room, "ownStock");
    let Some(first) = own.first() else {
        return Ok(outcome);
    };
    let clue_id = first
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    // 自动发送沿用线索自身 uid（参考实现同样不动 uid）
    let friend_id = first
        .get("uid")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    outcome = send_clue(state, constants, &clue_id, &friend_id, now)?;
    Ok(outcome)
}

/// 接收线索结果。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ReceiveClueOutcome {
    /// 实际接收的线索数。
    pub received: i64,
    /// 本次发放的信用合计。
    pub social_point: i64,
}

/// 接收线索到库存（receiveStock → ownStock，按当日计次发信用）。
pub fn receive_clue_to_stock(
    state: &mut PlayerState,
    constants: &ClueConstants,
    clue_ids: &[String],
) -> Result<ReceiveClueOutcome, RuleError> {
    let mut outcome = ReceiveClueOutcome::default();
    if clue_ids.is_empty() {
        return Ok(outcome);
    }
    let Some((slot_id, old)) = load_meeting(state) else {
        return Ok(outcome);
    };
    let mut room = old.clone();
    let mut own = array_of(&room, "ownStock");
    let mut receive = array_of(&room, "receiveStock");
    // 当日接收计次属于服务端扩展（旧版写 room.clueReceiveCount，客户端契约里没有）。
    let mut receive_count =
        crate::ext::ext_get_i64(state, &["clue", "receiveCount", slot_id.as_str()]).unwrap_or(0);
    let mut credits = 0i64;
    for id in clue_ids {
        let Some(index) = find_clue(&receive, id) else {
            continue;
        };
        let clue = receive.remove(index);
        own.push(clue);
        let bonus = constants.receive_bonus(receive_count + 1);
        if bonus > 0 {
            credits = credits.saturating_add(bonus);
            receive_count += 1;
        }
        outcome.received += 1;
    }
    if outcome.received == 0 {
        return Ok(outcome);
    }
    room["ownStock"] = Value::Array(own);
    room["receiveStock"] = Value::Array(receive);
    if receive_count > 0 {
        crate::ext::ext_set_i64(state, &["clue", "receiveCount", slot_id.as_str()], receive_count)?;
    }
    commit_room(state, &slot_id, &old, &room)?;
    let social_point = add_social_point(state, credits)?;
    refresh_clue_flag(state, &room)?;
    outcome.social_point = social_point;
    Ok(outcome)
}

/// 留言板操作结果。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BoardOutcome {
    /// 是否有线索因此上板/取下。
    pub changed: bool,
    /// 本次上板的线索数（取回时恒 0）。
    pub count: usize,
}

/// 放置线索到留言板（board[阵营] = clueId，库存里 inUse=1）。
pub fn put_clue_to_the_board(
    state: &mut PlayerState,
    clue_id: &str,
) -> Result<BoardOutcome, RuleError> {
    let mut outcome = BoardOutcome::default();
    if clue_id.is_empty() {
        return Ok(outcome);
    }
    let Some((slot_id, old)) = load_meeting(state) else {
        return Ok(outcome);
    };
    let mut room = old.clone();
    let mut own = array_of(&room, "ownStock");
    let Some(index) = find_clue(&own, clue_id) else {
        return Ok(outcome);
    };
    let Some(ty) = own[index].get("type").and_then(Value::as_str) else {
        return Ok(outcome);
    };
    let ty = ty.to_string();
    own[index]["inUse"] = json!(1);
    let mut board = board_of(&room);
    board[&ty] = Value::String(clue_id.to_string());
    room["ownStock"] = Value::Array(own);
    room["board"] = board;
    commit_room(state, &slot_id, &old, &room)?;
    refresh_clue_flag(state, &room)?;
    outcome.changed = true;
    outcome.count = 1;
    Ok(outcome)
}

/// 自动放置全部可上板线索。
pub fn put_clue_to_the_board_auto(state: &mut PlayerState) -> Result<BoardOutcome, RuleError> {
    let mut outcome = BoardOutcome::default();
    let Some((slot_id, old)) = load_meeting(state) else {
        return Ok(outcome);
    };
    let mut room = old.clone();
    let mut own = array_of(&room, "ownStock");
    let mut board = board_of(&room);
    let mut placed = 0usize;
    for clue in own.iter_mut() {
        let Some(ty) = clue.get("type").and_then(Value::as_str) else {
            continue;
        };
        let Some(id) = clue.get("id").and_then(Value::as_str) else {
            continue;
        };
        let (ty, id) = (ty.to_string(), id.to_string());
        board[&ty] = Value::String(id);
        clue["inUse"] = json!(1);
        placed += 1;
    }
    if placed == 0 {
        return Ok(outcome);
    }
    room["ownStock"] = Value::Array(own);
    room["board"] = board;
    commit_room(state, &slot_id, &old, &room)?;
    refresh_clue_flag(state, &room)?;
    outcome.changed = true;
    outcome.count = placed;
    Ok(outcome)
}

/// 从留言板取回线索（board 删除条目，库存里 inUse=0）。
pub fn take_clue_from_board(
    state: &mut PlayerState,
    ty: &str,
) -> Result<BoardOutcome, RuleError> {
    let mut outcome = BoardOutcome::default();
    if ty.is_empty() {
        return Ok(outcome);
    }
    let Some((slot_id, old)) = load_meeting(state) else {
        return Ok(outcome);
    };
    let mut room = old.clone();
    let mut board = board_of(&room);
    let Some(map) = board.as_object_mut() else {
        return Ok(outcome);
    };
    let Some(clue_id) = map.remove(ty).and_then(|v| v.as_str().map(str::to_string)) else {
        return Ok(outcome);
    };
    room["board"] = board;
    for key in ["ownStock", "receiveStock"] {
        let mut list = array_of(&room, key);
        let mut touched = false;
        if let Some(index) = find_clue(&list, &clue_id) {
            list[index]["inUse"] = json!(0);
            touched = true;
        }
        if touched {
            room[key] = Value::Array(list);
        }
    }
    commit_room(state, &slot_id, &old, &room)?;
    refresh_clue_flag(state, &room)?;
    outcome.changed = true;
    Ok(outcome)
}

/// 删除线索结果。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DeleteClueOutcome {
    /// 是否真的删掉了一条线索。
    pub deleted: bool,
    /// 删除后的社交点（日志用）。
    pub social_point: i64,
}

/// 删除自己持有的线索（回收信用 + 清理留言板孤儿条目）。
pub fn delete_own_clue(
    state: &mut PlayerState,
    constants: &ClueConstants,
    clue_id: &str,
) -> Result<DeleteClueOutcome, RuleError> {
    let mut outcome = DeleteClueOutcome::default();
    if clue_id.is_empty() {
        return Ok(outcome);
    }
    let Some((slot_id, old)) = load_meeting(state) else {
        return Ok(outcome);
    };
    let mut room = old.clone();
    let own = array_of(&room, "ownStock");
    if find_clue(&own, clue_id).is_none() {
        return Ok(outcome);
    }
    let kept: Vec<Value> = own
        .into_iter()
        .filter(|clue| clue.get("id").and_then(Value::as_str) != Some(clue_id))
        .collect();
    room["ownStock"] = Value::Array(kept);
    clear_board_entry(&mut room, clue_id);
    commit_room(state, &slot_id, &old, &room)?;
    let social_point = add_social_point(state, constants.recycle_bonus)?;
    refresh_clue_flag(state, &room)?;
    outcome.deleted = true;
    outcome.social_point = social_point;
    Ok(outcome)
}

/// 删除接收到的线索（清理留言板孤儿条目）。
pub fn delete_receive_clue(
    state: &mut PlayerState,
    clue_id: &str,
) -> Result<DeleteClueOutcome, RuleError> {
    let mut outcome = DeleteClueOutcome::default();
    if clue_id.is_empty() {
        return Ok(outcome);
    }
    let Some((slot_id, old)) = load_meeting(state) else {
        return Ok(outcome);
    };
    let mut room = old.clone();
    let receive = array_of(&room, "receiveStock");
    if find_clue(&receive, clue_id).is_none() {
        return Ok(outcome);
    }
    let kept: Vec<Value> = receive
        .into_iter()
        .filter(|clue| clue.get("id").and_then(Value::as_str) != Some(clue_id))
        .collect();
    room["receiveStock"] = Value::Array(kept);
    clear_board_entry(&mut room, clue_id);
    commit_room(state, &slot_id, &old, &room)?;
    refresh_clue_flag(state, &room)?;
    outcome.deleted = true;
    Ok(outcome)
}

/// 清理会客室库存里的过期线索（返回移除数量）。
///
/// - 无 ts 的历史线索补写 ts = now + expiry（进入过期机制）；
/// - 已过期线索移除，上板线索同步清理留言板条目；
/// - 最后清掉留言板里指向不存在线索的孤儿条目。
fn purge_expired(room: &mut Value, constants: &ClueConstants, now: i64) -> usize {
    let mut removed = 0usize;
    let expiry = constants.expiry_seconds();
    let board_snapshot = board_of(room);
    for key in ["ownStock", "receiveStock"] {
        let list = array_of(room, key);
        if list.is_empty() {
            continue;
        }
        let mut kept = Vec::with_capacity(list.len());
        for mut clue in list {
            let ts = clue.get("ts").and_then(Value::as_i64);
            match ts {
                None => {
                    clue["ts"] = json!(now.saturating_add(expiry));
                    kept.push(clue);
                }
                Some(ts) if ts > now => kept.push(clue),
                Some(_) => {
                    if clue.get("inUse").and_then(Value::as_i64) == Some(1) {
                        if let Some(id) = clue.get("id").and_then(Value::as_str) {
                            clear_board_entry(room, id);
                        }
                    }
                    removed += 1;
                }
            }
        }
        room[key] = Value::Array(kept);
    }
    // 防御：清掉留言板上指向已不存在线索的孤儿条目
    let alive: Vec<String> = ["ownStock", "receiveStock"]
        .iter()
        .flat_map(|key| array_of(room, key))
        .filter_map(|clue| clue.get("id").and_then(Value::as_str).map(str::to_string))
        .collect();
    let mut board = board_of(room);
    let mut changed = false;
    if let Some(map) = board.as_object_mut() {
        let dead: Vec<String> = map
            .iter()
            .filter(|(_, id)| {
                id.as_str()
                    .map(|id| !alive.iter().any(|alive| alive == id))
                    .unwrap_or(false)
            })
            .map(|(ty, _)| ty.clone())
            .collect();
        for ty in dead {
            map.remove(&ty);
            changed = true;
        }
    }
    if changed || board_snapshot != board {
        room["board"] = board;
    }
    removed
}

/// 线索盒结果。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClueBoxOutcome {
    /// ownStock + receiveStock 的深拷贝（响应 box 字段）。
    pub boxed: Vec<Value>,
    /// 本次清理掉的过期线索数。
    pub purged: usize,
}

/// 获取线索盒（读取前清理过期线索；返回全部线索）。
pub fn get_clue_box(
    state: &mut PlayerState,
    constants: &ClueConstants,
    now: i64,
) -> Result<ClueBoxOutcome, RuleError> {
    let mut outcome = ClueBoxOutcome::default();
    let Some((slot_id, old)) = load_meeting(state) else {
        return Ok(outcome);
    };
    let mut room = old.clone();
    outcome.purged = purge_expired(&mut room, constants, now);
    commit_room(state, &slot_id, &old, &room)?;
    if outcome.purged > 0 {
        refresh_clue_flag(state, &room)?;
    }
    for key in ["ownStock", "receiveStock"] {
        outcome.boxed.extend(array_of(&room, key));
    }
    Ok(outcome)
}

/// 会客室奖励结果。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MeetingRewardOutcome {
    /// 本次发放的信用合计（0 = 无可领）。
    pub granted: i64,
}

/// 获取会客室奖励（socialReward.daily + search 一次性发放并清零）。
pub fn get_meetingroom_reward(
    state: &mut PlayerState,
) -> Result<MeetingRewardOutcome, RuleError> {
    let mut outcome = MeetingRewardOutcome::default();
    let Some((slot_id, old)) = load_meeting(state) else {
        return Ok(outcome);
    };
    let mut room = old.clone();
    let mut granted = 0i64;
    if let Some(reward) = room.get("socialReward").and_then(Value::as_object) {
        for key in ["daily", "search"] {
            granted = granted.saturating_add(reward.get(key).and_then(Value::as_i64).unwrap_or(0));
        }
    }
    if granted <= 0 {
        return Ok(outcome);
    }
    room["socialReward"] = json!({ "daily": 0, "search": 0 });
    if room.get("infoShare").map(|v| v.is_object()).unwrap_or(false) {
        room["infoShare"]["reward"] = json!(0);
    }
    commit_room(state, &slot_id, &old, &room)?;
    add_social_point(state, granted)?;
    outcome.granted = granted;
    Ok(outcome)
}
