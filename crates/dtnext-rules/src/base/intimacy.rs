//! 干员信赖（/building/gainIntimacy、/building/gainAllIntimacy、/building/gainAssistIntimacy、
//! /building/confirmPrivateDormIntimacy）与基建信赖气泡生成。
//!
//! 新请求只消费 `building.chars[instId].bubble.{normal,assist,private}.add`：
//! - 客户端 `PlayerBuildingCharBubble.IsEmpty` 按 add < 0 判空，0 也是待领取气泡；
//! - 所选种类消费后 add=-1、ts=0；私人宿舍还要求 owners/privateRooms 双向关联；
//! - 消费现有 add 后同步 troop.chars / charGroup，封顶且不降低导入档已有的更高信赖。
//! - 官服 syncData_res_1004 与 gainAllIntimacy_res_1068：五名助理准确增加 add（125/500），
//!   且消费后 add=-1、ts=0。
//!
//! 气泡生成（时钟载荷 v40 起，`building.favorBubblesSince` 标记）按 PRTS《信赖值》：
//! - normal：每日 04:00；按全部宿舍氛围总值，单次上限 100；
//! - assist：每日 04:00/16:00；`building.assist[0]` 为中枢副手按全部宿舍总值、上限 500，
//!   `[1..]` 为楼层副手（B1→B4，按布局楼层解锁顺序）按该层宿舍氛围，单间上限 125；
//! - private：每日 04:00/16:00；按所属活动室氛围，单次上限 125；
//! - 未领取的气泡在下一次同种生成时覆盖；生成只写 add/ts，不直接改 favorPoint。
//!
//! 点数换算：真实官服档活动室氛围 3000 → private.add=93，而 5000/楼层 5000/宿舍总值 20000
//! 分别落在 125/125/500 上限。`floor(氛围 / 32)` 同时满足该非封顶样本与全部封顶样本，
//! 因此三种气泡共用 1/32 的线性换算；normal/assist 没有非封顶官服样本，该共用费率仍是
//! 本轮推断。
//!
//! 下列旧函数仅保留历史 WAL 行为（旧段均检查点化后才可移除），正常请求使用 consume_*：
//! 旧行为来自 DoctorateTs app/game/modules/building/logic/chars.ts：
//! - `_addFavor`：同时写 `troop.chars[instId].favorPoint` 与 `troop.charGroup[charId].favorPoint`（不封顶）；
//! - `_intimacyGain` = `round(basicFavorPerDay / 60)`（720 → 每次 12 点），下限 1；
//! - `gainAllIntimacy` 遍历 roomSlots 里的在岗干员（去重）+ building.assist 助战列表（去重），
//!   响应返回 normal / assist 计数（客户端 `BuildingGainAllIntimacyResponse`）；
//! - `confirmPrivateDormIntimacy` 把指定干员的信赖直接抬到上限 `FavorTable.maxFavor`（官方 25570）。
//!
//! 一手证据：2.7.71 C# PlayerBuildingCharBubble.cs / PlayerBuildingChar.cs；
//! 2.7.91 本机 IsEmpty RVA 0x2263960（mov eax,[rcx+0x10]; shr eax,31; ret）；
//! 真实导入档 DoctorateTs/data/user/databases/1.json（add=-1/正数及独立三类气泡；
//! 活动室 3000→93、5000→125，楼层副手 125、中枢副手 500，ts 均为 16:00 本地边界）；
//! PRTS《信赖值》r430483 与《控制中枢》r448307（气泡种类、刷新时间、上限与副手位解锁顺序）。

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::Value;

use crate::ext::{ext_get_i64, ext_set_i64};
use crate::RuleError;

/// `favor_table` 根记录类名（字段 `MaxFavor`，官方 25570）。
const FAVOR_TABLE: &str = "favor_table";
const FAVOR_ROOT_CLASS: &str = "clz_Torappu_FavorTable";
/// 信赖上限缺省值（官方 `FavorTable.maxFavor`）。
pub const DEFAULT_MAX_FAVOR: i64 = 25570;
/// 旧 WAL 的固定领取基准分母（参考实现 `basicFavorPerDay / 60`）。
const FAVOR_PER_GAIN_DIVISOR: f64 = 60.0;

/// 气泡生成游标（上次结算到的业务秒）；无标记时沿用旧的按时长累积。
const BUBBLES: &[&str] = &["building", "favorBubblesSince"];
/// 气泡点数 = floor(氛围 / 32)；32 由真实官服档活动室 3000→93 的唯一非封顶样本确定。
const FAVOR_BUBBLE_DIVISOR: i64 = 32;
const NORMAL_BUBBLE_CAP: i64 = 100;
const ASSIST_MAIN_BUBBLE_CAP: i64 = 500;
const ASSIST_FLOOR_BUBBLE_CAP: i64 = 125;
const PRIVATE_BUBBLE_CAP: i64 = 125;

/// 是否已切换到官服信赖气泡生成（旧 WAL 与旧档没有该标记，继续按时长累积）。
pub fn favor_bubbles_enabled(state: &mut PlayerState) -> bool {
    ext_get_i64(state, BUBBLES).is_some()
}

/// 安装气泡生成并只从当前时刻起算；不追溯生成启用前已经过的刷新点。
///
/// 游标取 `now - 1`，使恰在 04:00/16:00 的首次同步仍能生成该边界的气泡。
pub fn enable_favor_bubbles(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    ext_set_i64(state, BUBBLES, now.saturating_sub(1)).map(|_| ())
}

/// 从内容包读信赖上限（缺表/缺字段回退 25570）。
pub fn load_max_favor(package: &Package) -> i64 {
    let Some(root) = package.root_record(FAVOR_TABLE, FAVOR_ROOT_CLASS) else {
        return DEFAULT_MAX_FAVOR;
    };
    root.i64("MaxFavor")
        .filter(|value| *value > 0)
        .unwrap_or(DEFAULT_MAX_FAVOR)
}

/// 单次领取的信赖点数（`round(basicFavorPerDay / 60)`，下限 1）。
pub fn intimacy_gain(basic_favor_per_day: i64) -> i64 {
    let value = (basic_favor_per_day.max(0) as f64 / FAVOR_PER_GAIN_DIVISOR).round() as i64;
    value.max(1)
}

/// 一次信赖写入的结果。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct IntimacyOutcome {
    /// 新入口表示已消费气泡（含 add=0 或满信赖）；旧入口表示已固定发点。
    pub applied: bool,
    pub char_inst_id: i64,
    pub char_id: Option<String>,
    /// 写入后的信赖点数。
    pub favor: f64,
    /// 本次增加的整数点数（新入口封顶后的不足 1 点部分不计，实际写入保留小数）。
    pub gain: i64,
    assist_reached_cap: bool,
}

/// 一次「全部信赖」领取的结果（按消费气泡数计数，含 add=0 或已达上限者）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AllIntimacyOutcome {
    pub normal: i64,
    pub assist: i64,
    pub private_related: i64,
    pub full_favor_assists: Vec<i64>,
}

/// 一次「助战信赖」写入的结果。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AssistIntimacyOutcome {
    pub assist: i64,
    pub reached_cap: bool,
}

/// 一次「确认私人宿舍信赖」的结果。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PrivateDormIntimacyOutcome {
    pub applied: bool,
    pub char_inst_id: i64,
    pub char_id: Option<String>,
    pub favor: i64,
}

/// 旧 WAL 专用信赖写入（`_addFavor`）：chars 与 charGroup 同步加，不封顶。
pub fn add_favor(
    state: &mut PlayerState,
    char_inst_id: i64,
    gain: i64,
) -> Result<Option<IntimacyOutcome>> {
    if char_inst_id <= 0 || gain <= 0 {
        return Ok(None);
    }
    let key = char_inst_id.to_string();
    let Some(char_id) = state.get_str(&["troop", "chars", key.as_str(), "charId"]) else {
        return Ok(None);
    };
    let char_id = char_id.to_string();
    let favor = state
        .get(&["troop", "chars", key.as_str(), "favorPoint"])
        .and_then(|value| number_f64(&value))
        .unwrap_or(0.0);
    let next = favor + gain as f64;
    state.set_value(
        &["troop", "chars", key.as_str(), "favorPoint"],
        number_value(next),
    )?;
    if !char_id.is_empty() {
        if let Some(group) = state
            .get(&["troop", "charGroup", char_id.as_str(), "favorPoint"])
            .and_then(|value| number_f64(&value))
        {
            state.set_value(
                &["troop", "charGroup", char_id.as_str(), "favorPoint"],
                number_value(group + gain as f64),
            )?;
        }
    }
    Ok(Some(IntimacyOutcome {
        applied: true,
        char_inst_id,
        char_id: Some(char_id),
        favor: next,
        gain,
        assist_reached_cap: false,
    }))
}

/// 旧 WAL 专用 `/building/gainIntimacy`：给单名干员加固定信赖。
pub fn gain_intimacy(
    state: &mut PlayerState,
    basic_favor_per_day: i64,
    char_inst_id: i64,
) -> Result<IntimacyOutcome> {
    let gain = intimacy_gain(basic_favor_per_day);
    match add_favor(state, char_inst_id, gain)? {
        Some(outcome) => Ok(outcome),
        None => Ok(IntimacyOutcome {
            applied: false,
            char_inst_id,
            char_id: None,
            favor: 0.0,
            gain,
            assist_reached_cap: false,
        }),
    }
}

/// 在岗干员实例 id（roomSlots.charInstIds，去重、只留正数）。
fn staffed_inst_ids(state: &mut PlayerState) -> Vec<i64> {
    let mut out = Vec::new();
    let mut seen: HashSet<i64> = HashSet::new();
    let Some(slots) = state.get(&["building", "roomSlots"]) else {
        return out;
    };
    let Some(slots) = slots.as_object() else {
        return out;
    };
    for slot in slots.values() {
        let Some(ids) = slot.get("charInstIds").and_then(Value::as_array) else {
            continue;
        };
        for id in ids {
            let Some(id) = id.as_i64() else { continue };
            if id > 0 && seen.insert(id) {
                out.push(id);
            }
        }
    }
    out
}

/// 助战干员实例 id（building.assist，去重、只留正数）。
fn assist_inst_ids(state: &mut PlayerState) -> Vec<i64> {
    let mut out = Vec::new();
    let mut seen: HashSet<i64> = HashSet::new();
    let Some(assist) = state.get(&["building", "assist"]) else {
        return out;
    };
    let Some(assist) = assist.as_array() else {
        return out;
    };
    for id in assist {
        let Some(id) = id.as_i64() else { continue };
        if id > 0 && seen.insert(id) {
            out.push(id);
        }
    }
    out
}

/// 带槽位序号的副手名单：0 为中枢副手，1.. 为 B1→B4，空槽 -1 不改变后续槽位。
fn assist_slots(state: &mut PlayerState) -> Vec<(usize, i64)> {
    let Some(assist) = state
        .get(&["building", "assist"])
        .and_then(|value| value.as_array().cloned())
    else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    assist
        .iter()
        .enumerate()
        .filter_map(|(slot, id)| {
            let inst = id.as_i64()?;
            (inst > 0 && seen.insert(inst)).then_some((slot, inst))
        })
        .collect()
}

/// 旧 WAL 专用 `/building/gainAllIntimacy`：在岗 + 助战干员各加固定信赖。
pub fn gain_all_intimacy(
    state: &mut PlayerState,
    basic_favor_per_day: i64,
) -> Result<AllIntimacyOutcome> {
    let gain = intimacy_gain(basic_favor_per_day);
    let mut out = AllIntimacyOutcome::default();
    for inst in staffed_inst_ids(state) {
        if add_favor(state, inst, gain)?.is_some() {
            out.normal += 1;
        }
    }
    for inst in assist_inst_ids(state) {
        if add_favor(state, inst, gain)?.is_some() {
            out.assist += 1;
        }
    }
    Ok(out)
}

/// 旧 WAL 专用 `/building/gainAssistIntimacy`：只给助战列表干员加固定信赖。
pub fn gain_assist_intimacy(
    state: &mut PlayerState,
    basic_favor_per_day: i64,
) -> Result<AssistIntimacyOutcome> {
    let gain = intimacy_gain(basic_favor_per_day);
    let mut out = AssistIntimacyOutcome::default();
    for inst in assist_inst_ids(state) {
        if add_favor(state, inst, gain)?.is_some() {
            out.assist += 1;
        }
    }
    Ok(out)
}

/// 旧 WAL 专用 `/building/confirmPrivateDormIntimacy`：把指定干员信赖直接设为上限。
pub fn confirm_private_dorm_intimacy(
    state: &mut PlayerState,
    char_inst_id: i64,
    max_favor: i64,
) -> Result<PrivateDormIntimacyOutcome> {
    let mut out = PrivateDormIntimacyOutcome {
        char_inst_id,
        ..PrivateDormIntimacyOutcome::default()
    };
    if char_inst_id <= 0 || max_favor <= 0 {
        return Ok(out);
    }
    let key = char_inst_id.to_string();
    let Some(char_id) = state.get_str(&["troop", "chars", key.as_str(), "charId"]) else {
        return Ok(out);
    };
    let char_id = char_id.to_string();
    state.set_i64(&["troop", "chars", key.as_str(), "favorPoint"], max_favor)?;
    if !char_id.is_empty()
        && state
            .get(&["troop", "charGroup", char_id.as_str()])
            .is_some()
    {
        state.set_i64(
            &["troop", "charGroup", char_id.as_str(), "favorPoint"],
            max_favor,
        )?;
    }
    out.applied = true;
    out.char_id = Some(char_id);
    out.favor = max_favor;
    Ok(out)
}

/// 消费一名干员的 normal 气泡；不影响同一干员的 assist/private。
pub fn consume_intimacy(
    state: &mut PlayerState,
    package: Option<&Package>,
    char_inst_id: i64,
    max_favor: i64,
) -> Result<IntimacyOutcome> {
    consume_bubble(state, package, char_inst_id, "normal", max_favor)
}

/// 消费指定干员的 assist 气泡；保留其他干员与同一干员的其他气泡。
pub fn consume_assist_intimacy_for(
    state: &mut PlayerState,
    package: Option<&Package>,
    char_inst_id: i64,
    max_favor: i64,
) -> Result<AssistIntimacyOutcome> {
    let mut out = AssistIntimacyOutcome::default();
    let result = consume_bubble(state, package, char_inst_id, "assist", max_favor)?;
    if result.applied {
        out.assist = 1;
        out.reached_cap = result.assist_reached_cap;
    }
    Ok(out)
}

/// 仅供旧 version=2 WAL：消费全部 assist 气泡，包括已换下的助理。
/// 所有该版本日志检查点化且旧段不再保留后移除；正常单人请求使用带目标的入口。
pub fn consume_assist_intimacy(
    state: &mut PlayerState,
    max_favor: i64,
) -> Result<AssistIntimacyOutcome> {
    let mut out = AssistIntimacyOutcome::default();
    for inst_id in building_inst_ids(state) {
        if consume_bubble(state, None, inst_id, "assist", max_favor)?.applied {
            out.assist += 1;
        }
    }
    Ok(out)
}

/// 消费全部三类气泡；按各类实际消费数量构造客户端响应。
pub fn consume_all_intimacy(
    state: &mut PlayerState,
    package: Option<&Package>,
    max_favor: i64,
) -> Result<AllIntimacyOutcome> {
    let mut out = AllIntimacyOutcome::default();
    for inst_id in building_inst_ids(state) {
        if consume_bubble(state, package, inst_id, "normal", max_favor)?.applied {
            out.normal += 1;
        }
        let assist = consume_bubble(state, package, inst_id, "assist", max_favor)?;
        if assist.applied {
            out.assist += 1;
            if assist.assist_reached_cap {
                out.full_favor_assists.push(inst_id);
            }
        }
        if consume_private_dorm_intimacy(state, package, inst_id, max_favor)?.applied {
            out.private_related += 1;
        }
    }
    Ok(out)
}

/// 消费私人宿舍气泡；有干员但没有私人宿舍 owner 关联时不发放也不清气泡。
pub fn consume_private_dorm_intimacy(
    state: &mut PlayerState,
    package: Option<&Package>,
    char_inst_id: i64,
    max_favor: i64,
) -> Result<IntimacyOutcome> {
    if !private_dorm_owner(state, char_inst_id) {
        return Ok(empty_intimacy(char_inst_id));
    }
    consume_bubble(state, package, char_inst_id, "private", max_favor)
}

/// 仅枚举真实基建干员，按实例数字排序，保证批量消费和 WAL 重放顺序确定。
fn building_inst_ids(state: &mut PlayerState) -> Vec<i64> {
    let mut ids = state
        .object_keys(&["building", "chars"])
        .unwrap_or_default()
        .into_iter()
        .filter_map(|key| key.parse::<i64>().ok())
        .filter(|id| *id > 0)
        .collect::<Vec<_>>();
    ids.sort_unstable();
    ids.dedup();
    ids
}

fn private_dorm_owner(state: &mut PlayerState, char_inst_id: i64) -> bool {
    if char_inst_id <= 0 {
        return false;
    }
    let key = char_inst_id.to_string();
    let Some(rooms) = state
        .get(&["building", "chars", key.as_str(), "privateRooms"])
        .and_then(|value| value.as_array().cloned())
    else {
        return false;
    };
    rooms.iter().filter_map(Value::as_str).any(|slot_id| {
        state
            .get(&["building", "rooms", "PRIVATE", slot_id, "owners"])
            .and_then(|value| value.as_array().cloned())
            .is_some_and(|owners| owners.iter().any(|id| id.as_i64() == Some(char_inst_id)))
    })
}

// Resolve the current favor window before a client-visible claim. An empty claim
// must not publish other operators' new bubbles or advance the window cursor.
pub fn with_favor_claim_window<T>(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    consume: impl FnOnce(&mut PlayerState) -> Result<T>,
    applied: impl FnOnce(&T) -> bool,
) -> Result<T> {
    if package.is_none()
        || ext_get_i64(state, BUBBLES)
            .is_none_or(|cursor| crate::reset::latest_daily_boundary(now) <= cursor)
    {
        return consume(state);
    }
    let mut staged = state.fork();
    accrue_favor_bubbles(&mut staged, package, now)?;
    let outcome = consume(&mut staged)?;
    if applied(&outcome) {
        *state = staged;
    }
    Ok(outcome)
}

/// 按已过去的重置点生成三类信赖气泡；返回写入（或刷新 ts）的气泡数。
///
/// 只保留最后一个 04:00 的 normal 与最后一个 04:00/16:00 的 assist/private：
/// 期间未领取的同种气泡本来就会被依次覆盖，压缩生成不改变最终 add/ts。
pub fn accrue_favor_bubbles(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
) -> Result<usize> {
    let Some(cursor) = ext_get_i64(state, BUBBLES) else {
        return Ok(0);
    };
    let Some(package) = package else {
        return Ok(0);
    };
    if now <= cursor {
        return Ok(0);
    }
    let latest = crate::reset::latest_daily_boundary(now);
    let latest_dawn = crate::reset::latest_game_day_start(now);
    let mut written = 0usize;
    if latest_dawn > cursor {
        let points = bubble_points(total_dorm_comfort(state), NORMAL_BUBBLE_CAP);
        for inst in stationed_inst_ids(state) {
            if write_bubble(state, inst, "normal", points, latest_dawn)? {
                written += 1;
            }
        }
    }
    if latest > cursor {
        let total = total_dorm_comfort(state);
        let floors = dorm_comfort_by_floor(state, package);
        for (slot, inst) in assist_slots(state) {
            let (comfort, cap) = if slot == 0 {
                (total, ASSIST_MAIN_BUBBLE_CAP)
            } else {
                (
                    floors.get(&(slot as i64 - 1)).copied().unwrap_or(0),
                    ASSIST_FLOOR_BUBBLE_CAP,
                )
            };
            if write_bubble(
                state,
                inst,
                "assist",
                bubble_points(comfort, cap),
                latest,
            )? {
                written += 1;
            }
        }
        for (inst, comfort) in private_room_owners(state) {
            if write_bubble(
                state,
                inst,
                "private",
                bubble_points(comfort, PRIVATE_BUBBLE_CAP),
                latest,
            )? {
                written += 1;
            }
        }
    }
    ext_set_i64(state, BUBBLES, now)?;
    Ok(written)
}

fn bubble_points(comfort: i64, cap: i64) -> i64 {
    (comfort.max(0) / FAVOR_BUBBLE_DIVISOR).min(cap.max(0))
}

fn write_bubble(
    state: &mut PlayerState,
    char_inst_id: i64,
    kind: &str,
    points: i64,
    ts: i64,
) -> Result<bool> {
    let key = char_inst_id.to_string();
    if !state.contains(&["building", "chars", key.as_str()]) {
        return Ok(false);
    }
    let add = ["building", "chars", key.as_str(), "bubble", kind, "add"];
    let at = ["building", "chars", key.as_str(), "bubble", kind, "ts"];
    if state.get_i64(&add) == Some(points) && state.get_i64(&at) == Some(ts) {
        return Ok(false);
    }
    state.set_i64(&add, points)?;
    state.set_i64(&at, ts)?;
    Ok(true)
}

fn total_dorm_comfort(state: &mut PlayerState) -> i64 {
    let mut slots = state
        .object_keys(&["building", "rooms", "DORMITORY"])
        .unwrap_or_default();
    slots.sort_unstable();
    slots
        .iter()
        .map(|slot| {
            state
                .get_i64(&["building", "rooms", "DORMITORY", slot.as_str(), "comfort"])
                .unwrap_or(0)
                .max(0)
        })
        .sum()
}

/// 进驻任意设施（活动室除外）的干员；按槽位键排序保证实时与重放同序。
fn stationed_inst_ids(state: &mut PlayerState) -> Vec<i64> {
    let mut slots = state
        .object_keys(&["building", "roomSlots"])
        .unwrap_or_default();
    slots.sort_unstable();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for slot in slots {
        if state
            .get_str(&["building", "roomSlots", slot.as_str(), "roomId"])
            .as_deref()
            == Some("PRIVATE")
        {
            continue;
        }
        let Some(members) = state
            .get(&["building", "roomSlots", slot.as_str(), "charInstIds"])
            .and_then(|value| value.as_array().cloned())
        else {
            continue;
        };
        for inst in members
            .iter()
            .filter_map(Value::as_i64)
            .filter(|inst| *inst > 0)
        {
            if seen.insert(inst) {
                out.push(inst);
            }
        }
    }
    out
}

fn private_room_owners(state: &mut PlayerState) -> Vec<(i64, i64)> {
    let mut slots = state
        .object_keys(&["building", "rooms", "PRIVATE"])
        .unwrap_or_default();
    slots.sort_unstable();
    let mut owners = Vec::new();
    for slot in slots {
        let comfort = state
            .get_i64(&["building", "rooms", "PRIVATE", slot.as_str(), "comfort"])
            .unwrap_or(0);
        let Some(list) = state
            .get(&["building", "rooms", "PRIVATE", slot.as_str(), "owners"])
            .and_then(|value| value.as_array().cloned())
        else {
            continue;
        };
        let mut ids: Vec<i64> = list
            .iter()
            .filter_map(Value::as_i64)
            .filter(|inst| *inst > 0)
            .collect();
        ids.sort_unstable();
        ids.dedup();
        owners.extend(ids.into_iter().map(|inst| (inst, comfort)));
    }
    owners
}

/// 楼层副手顺序对应的宿舍氛围：楼层从布局 `Storeys[]` 的地下楼层（B1→B4）按解锁等级排序，
/// 与 PRTS《控制中枢》的副手位解锁顺序及客户端按楼层偏移取宿舍一致。
fn dorm_comfort_by_floor(state: &mut PlayerState, package: &Package) -> HashMap<i64, i64> {
    let ranks = layout_dorm_storey_rank(package);
    let mut slots = state
        .object_keys(&["building", "rooms", "DORMITORY"])
        .unwrap_or_default();
    slots.sort_unstable();
    let mut comforts = HashMap::new();
    for slot in slots {
        let Some(rank) = ranks.get(&slot).copied() else {
            continue;
        };
        let comfort = state
            .get_i64(&["building", "rooms", "DORMITORY", slot.as_str(), "comfort"])
            .unwrap_or(0)
            .max(0);
        comforts.insert(rank, comfort);
    }
    comforts
}

/// 宿舍槽位 → 地下楼层序号（B1=0 … B4=3），取自内容包 `building_data.Layouts` 的唯一布局。
pub(crate) fn layout_dorm_storey_rank(package: &Package) -> HashMap<String, i64> {
    let mut ranks = HashMap::new();
    let Some(layout_id) = package.keys("building_data", "Layouts").and_then(|mut keys| {
        keys.sort_unstable();
        keys.into_iter().next()
    }) else {
        return ranks;
    };
    let Some(layout) = package.record("building_data", "Layouts", &layout_id) else {
        return ranks;
    };
    let mut storeys: Vec<(String, i64, i64)> = Vec::new();
    if let Some(list) = layout.list("Storeys") {
        for index in 0..list.len() {
            let Some(storey) = list.table(index).and_then(|entry| entry.table("Value")) else {
                continue;
            };
            let Some(id) = storey.str("Id") else {
                continue;
            };
            let basement = storey.i64("Type") == Some(1) || id.starts_with('B');
            if !basement {
                continue;
            }
            storeys.push((
                id.to_owned(),
                storey.i64("UnlockControlLevel").unwrap_or(i64::MAX),
                storey.i64("YOffset").unwrap_or(0),
            ));
        }
    }
    storeys.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| b.2.cmp(&a.2)));
    let storey_rank: HashMap<String, i64> = storeys
        .into_iter()
        .enumerate()
        .map(|(rank, (id, _, _))| (id, rank as i64))
        .collect();
    if let Some(list) = layout.list("Slots") {
        for index in 0..list.len() {
            let Some(slot) = list.table(index).and_then(|entry| entry.table("Value")) else {
                continue;
            };
            let (Some(id), Some(storey)) = (slot.str("Id"), slot.str("StoreyId")) else {
                continue;
            };
            if let Some(rank) = storey_rank.get(storey) {
                ranks.insert(id.to_owned(), *rank);
            }
        }
    }
    ranks
}

fn empty_intimacy(char_inst_id: i64) -> IntimacyOutcome {
    IntimacyOutcome {
        char_inst_id,
        ..IntimacyOutcome::default()
    }
}

/// 官服差分确认 add 直接为 favorPoint 增量，不按领取次数推导奖励。
fn consume_bubble(
    state: &mut PlayerState,
    package: Option<&Package>,
    char_inst_id: i64,
    kind: &str,
    max_favor: i64,
) -> Result<IntimacyOutcome> {
    let empty = empty_intimacy(char_inst_id);
    if char_inst_id <= 0 || max_favor <= 0 {
        return Ok(empty);
    }
    let key = char_inst_id.to_string();
    let Some(add) = state
        .get(&["building", "chars", key.as_str(), "bubble", kind, "add"])
        .and_then(|value| value.as_i64())
        .filter(|add| *add >= 0)
    else {
        return Ok(empty);
    };
    let Some(char_id) = state
        .get_str(&["troop", "chars", key.as_str(), "charId"])
        .filter(|char_id| !char_id.is_empty())
    else {
        return Ok(empty);
    };
    // 先检查所有会写到的容器，损坏分组不能在已发奖后才使路径写入失败。
    for path in [
        vec!["troop", "charGroup"],
        vec!["troop", "charGroup", char_id.as_str()],
    ] {
        if state.get(&path).is_some_and(|value| !value.is_object()) {
            return Ok(empty);
        }
    }
    let Some(change) = crate::progression::favor::add_points(
        state, package, &key, add as f64, Some(max_favor),
    )? else {
        return Ok(empty);
    };
    let base = change.before;
    let next = change.after;
    // 官服 gainAllIntimacy_res_1068：消费后 add=-1、ts=0，零点/满信赖也须清除。
    state.set_i64(
        &["building", "chars", key.as_str(), "bubble", kind, "add"],
        -1,
    )?;
    state.set_i64(
        &["building", "chars", key.as_str(), "bubble", kind, "ts"],
        0,
    )?;
    Ok(IntimacyOutcome {
        applied: true,
        char_inst_id,
        char_id: Some(char_id),
        favor: next,
        gain: (next - base) as i64,
        assist_reached_cap: kind == "assist" && base < max_favor as f64
            && next >= max_favor as f64
            && state.get(&["building", "assist"]).and_then(|v| v.as_array()
                .map(|ids| ids.iter().any(|id| id.as_i64() == Some(char_inst_id)))).unwrap_or(false),
    })
}

fn number_f64(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        _ => None,
    }
}

/// 整数值写成 JSON 整数（避免 delta 里出现 `25570.0`），非整数保留浮点。
fn number_value(value: f64) -> Value {
    if value.fract() == 0.0 && value.abs() <= i64::MAX as f64 {
        Value::from(value as i64)
    } else {
        Value::from(value)
    }
}
