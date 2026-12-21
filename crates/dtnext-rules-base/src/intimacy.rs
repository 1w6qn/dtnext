//! 气泡 add < 0 才为空，零值也可领取。导入档中已超过上限的信赖须保留。
//! 刷新时间、上限和副手顺序依据 PRTS《信赖值》r430483 与《控制中枢》r448307。

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use dtnext_data::Package;
pub use dtnext_rules_core::character::{load_max_favor, DEFAULT_MAX_FAVOR};
use dtnext_rules_core::tables::BUILDING_TABLE;
use dtnext_state::PlayerState;
use serde_json::Value;

use crate::ext::{ext_get_i64, ext_set_i64};
use crate::RuleError;

const FAVOR_PER_GAIN_DIVISOR: f64 = 60.0;

const BUBBLES: &[&str] = &["building", "favorBubblesSince"];
/// 活动室唯一未封顶样本为氛围 3000 对应 93 点，普通和副手共用除数 32 仍属推断。
const FAVOR_BUBBLE_DIVISOR: i64 = 32;
const NORMAL_BUBBLE_CAP: i64 = 100;
const ASSIST_MAIN_BUBBLE_CAP: i64 = 500;
const ASSIST_FLOOR_BUBBLE_CAP: i64 = 125;
const PRIVATE_BUBBLE_CAP: i64 = 125;

pub fn favor_bubbles_enabled(state: &mut PlayerState) -> bool {
    ext_get_i64(state, BUBBLES).is_some()
}

/// 游标从 now - 1 起算，使恰逢 04:00 或 16:00 的首次同步能生成当次气泡。
pub fn enable_favor_bubbles(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    ext_set_i64(state, BUBBLES, now.saturating_sub(1)).map(|_| ())
}

pub fn intimacy_gain(basic_favor_per_day: i64) -> i64 {
    let value = (basic_favor_per_day.max(0) as f64 / FAVOR_PER_GAIN_DIVISOR).round() as i64;
    value.max(1)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct IntimacyOutcome {
    /// 新入口表示已消费气泡（含 add=0 或满信赖）；旧入口表示已固定发点。
    pub applied: bool,
    pub char_inst_id: i64,
    pub char_id: Option<String>,
    pub favor: f64,
    /// 本次增加的整数点数（新入口封顶后的不足 1 点部分不计，实际写入保留小数）。
    pub gain: i64,
    assist_reached_cap: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AllIntimacyOutcome {
    pub normal: i64,
    pub assist: i64,
    pub private_related: i64,
    pub full_favor_assists: Vec<i64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AssistIntimacyOutcome {
    pub assist: i64,
    pub reached_cap: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PrivateDormIntimacyOutcome {
    pub applied: bool,
    pub char_inst_id: i64,
    pub char_id: Option<String>,
    pub favor: i64,
}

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
    let path = ["troop", "chars", &key, "favorPoint"];
    let next = state.get_f64(&path).unwrap_or(0.0) + gain as f64;
    state.set_value(&path, number_value(next))?;
    if !char_id.is_empty() {
        let path = ["troop", "charGroup", &char_id, "favorPoint"];
        if let Some(group) = state.get_f64(&path) {
            state.set_value(&path, number_value(group + gain as f64))?;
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

pub fn gain_intimacy(
    state: &mut PlayerState,
    basic_favor_per_day: i64,
    char_inst_id: i64,
) -> Result<IntimacyOutcome> {
    let gain = intimacy_gain(basic_favor_per_day);
    Ok(add_favor(state, char_inst_id, gain)?.unwrap_or(IntimacyOutcome {
        char_inst_id,
        gain,
        ..IntimacyOutcome::default()
    }))
}

fn staffed_inst_ids(state: &mut PlayerState) -> Vec<i64> {
    let Some(Value::Object(slots)) = state.get(&["building", "roomSlots"]) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    slots
        .values()
        .filter_map(|slot| slot["charInstIds"].as_array())
        .flatten()
        .filter_map(Value::as_i64)
        .filter(|id| *id > 0 && seen.insert(*id))
        .collect()
}

/// 槽 0 为中枢副手，1 起对应地下各层，空槽 -1 不改变后续槽位。
pub(crate) fn assist_slots(state: &mut PlayerState) -> impl Iterator<Item = (usize, i64)> {
    let slots = match state.get(&["building", "assist"]) {
        Some(Value::Array(slots)) => slots,
        _ => Vec::new(),
    };
    slots.into_iter().enumerate().filter_map(|(slot, id)| {
        let inst = id.as_i64()?;
        (inst > 0).then_some((slot, inst))
    })
}

fn unique_assist_slots(state: &mut PlayerState) -> impl Iterator<Item = (usize, i64)> {
    let mut seen = HashSet::new();
    assist_slots(state).filter(move |&(_, inst)| seen.insert(inst))
}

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
    out.assist = gain_assist_intimacy(state, basic_favor_per_day)?.assist;
    Ok(out)
}

pub fn gain_assist_intimacy(
    state: &mut PlayerState,
    basic_favor_per_day: i64,
) -> Result<AssistIntimacyOutcome> {
    let gain = intimacy_gain(basic_favor_per_day);
    let mut out = AssistIntimacyOutcome::default();
    for (_, inst) in unique_assist_slots(state) {
        if add_favor(state, inst, gain)?.is_some() {
            out.assist += 1;
        }
    }
    Ok(out)
}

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
    state.set_i64(&["troop", "chars", key.as_str(), "favorPoint"], max_favor)?;
    if !char_id.is_empty() && state.contains(&["troop", "charGroup", &char_id]) {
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

pub fn consume_intimacy(
    state: &mut PlayerState,
    package: Option<&Package>,
    char_inst_id: i64,
    max_favor: i64,
) -> Result<IntimacyOutcome> {
    consume_bubble(state, package, char_inst_id, "normal", max_favor)
}

pub fn consume_assist_intimacy_for(
    state: &mut PlayerState,
    package: Option<&Package>,
    char_inst_id: i64,
    max_favor: i64,
) -> Result<AssistIntimacyOutcome> {
    let result = consume_bubble(state, package, char_inst_id, "assist", max_favor)?;
    Ok(AssistIntimacyOutcome {
        assist: i64::from(result.applied),
        reached_cap: result.assist_reached_cap,
    })
}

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
    let key = char_inst_id.to_string();
    let Some(Value::Array(rooms)) = state.get(&["building", "chars", &key, "privateRooms"])
    else {
        return false;
    };
    rooms.iter().filter_map(Value::as_str).any(|slot_id| {
        matches!(state.get(&["building", "rooms", "PRIVATE", slot_id, "owners"]),
            Some(Value::Array(owners)) if owners.iter().any(|id| id.as_i64() == Some(char_inst_id)))
    })
}

// 空领取不得推进游标或向客户端发布其他干员的新气泡。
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

/// 未领取的同种气泡会被覆盖，只需补算最近一次对应的刷新点。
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
    let mut written = 0usize;
    if latest > cursor {
        let (total, floors) = dorm_comfort(state, package);
        let latest_dawn = crate::reset::latest_game_day_start(now);
        if latest_dawn > cursor {
            let points = bubble_points(total, NORMAL_BUBBLE_CAP);
            for inst in stationed_inst_ids(state) {
                if write_bubble(state, inst, "normal", points, latest_dawn)? {
                    written += 1;
                }
            }
        }
        for (slot, inst) in unique_assist_slots(state) {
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
    (comfort.max(0) / FAVOR_BUBBLE_DIVISOR).min(cap)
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
    let points_changed = state.set_i64(&add, points)?;
    let time_changed = state.set_i64(&at, ts)?;
    Ok(points_changed || time_changed)
}

fn stationed_inst_ids(state: &mut PlayerState) -> Vec<i64> {
    let slots = state
        .object_keys(&["building", "roomSlots"])
        .unwrap_or_default();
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
        let Some(Value::Array(members)) = state.get(&["building", "roomSlots", &slot, "charInstIds"])
        else {
            continue;
        };
        out.extend(
            members.iter()
                .filter_map(Value::as_i64)
                .filter(|inst| *inst > 0 && seen.insert(*inst)),
        );
    }
    out
}

fn private_room_owners(state: &mut PlayerState) -> Vec<(i64, i64)> {
    let slots = state
        .object_keys(&["building", "rooms", "PRIVATE"])
        .unwrap_or_default();
    let mut owners = Vec::new();
    for slot in slots {
        let comfort = state
            .get_i64(&["building", "rooms", "PRIVATE", slot.as_str(), "comfort"])
            .unwrap_or(0);
        let Some(Value::Array(list)) = state.get(&["building", "rooms", "PRIVATE", &slot, "owners"])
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

/// 总氛围计入全部宿舍，楼层副手只取对应地下层的宿舍。
fn dorm_comfort(state: &mut PlayerState, package: &Package) -> (i64, HashMap<i64, i64>) {
    let ranks = layout_dorm_storey_rank(package);
    let slots = state
        .object_keys(&["building", "rooms", "DORMITORY"])
        .unwrap_or_default();
    let mut total = 0;
    let mut floors = HashMap::new();
    for slot in slots {
        let comfort = state
            .get_i64(&["building", "rooms", "DORMITORY", slot.as_str(), "comfort"])
            .unwrap_or(0)
            .max(0);
        total += comfort;
        if let Some(&rank) = ranks.get(&slot) {
            floors.insert(rank, comfort);
        }
    }
    (total, floors)
}

pub fn layout_dorm_storey_rank(package: &Package) -> HashMap<String, i64> {
    let Some(layout_id) = package.keys(BUILDING_TABLE, "Layouts")
        .and_then(|keys| keys.into_iter().min())
    else {
        return HashMap::new();
    };
    let Some(layout) = package.record(BUILDING_TABLE, "Layouts", &layout_id) else {
        return HashMap::new();
    };
    let mut storeys = layout.records("Storeys")
        .filter_map(|entry| {
            let storey = entry.table("Value")?;
            let id = storey.str("Id")?;
            (storey.i64("Type") == Some(1) || id.starts_with('B')).then(|| (
                id,
                storey.i64("UnlockControlLevel").unwrap_or(i64::MAX),
                storey.i64("YOffset").unwrap_or(0),
            ))
        })
        .collect::<Vec<_>>();
    storeys.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| b.2.cmp(&a.2)));
    let storey_rank: HashMap<&str, i64> = storeys
        .into_iter()
        .enumerate()
        .map(|(rank, (id, _, _))| (id, rank as i64))
        .collect();
    layout.records("Slots")
        .filter_map(|entry| {
            let slot = entry.table("Value")?;
            let rank = storey_rank.get(slot.str("StoreyId")?)?;
            Some((slot.str("Id")?.to_owned(), *rank))
        })
        .collect()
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
    let add_path = ["building", "chars", &key, "bubble", kind, "add"];
    let Some(add) = state.get_i64(&add_path).filter(|add| *add >= 0) else {
        return Ok(empty);
    };
    let Some(char_id) = state
        .get_str(&["troop", "chars", key.as_str(), "charId"])
        .filter(|char_id| !char_id.is_empty())
    else {
        return Ok(empty);
    };
    // 先检查所有会写到的容器，损坏分组不能在已发奖后才使路径写入失败。
    if state.object_row(&["troop", "charGroup"]).is_some_and(|groups| {
        !groups.is_object() || groups.member(&char_id).is_some_and(|group| !group.is_object())
    }) {
        return Ok(empty);
    }
    let Some(change) = crate::favor::add_points(
        state, package, &key, add as f64, Some(max_favor),
    )? else {
        return Ok(empty);
    };
    let base = change.before;
    let next = change.after;
    // 官服 gainAllIntimacy_res_1068：消费后 add=-1、ts=0，零点/满信赖也须清除。
    state.set_i64(&add_path, -1)?;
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
        assist_reached_cap: kind == "assist"
            && base < max_favor as f64
            && next >= max_favor as f64
            && assist_slots(state).any(|(_, id)| id == char_inst_id),
    })
}

/// 整数值写成 JSON 整数（避免 delta 里出现 `25570.0`），非整数保留浮点。
fn number_value(value: f64) -> Value {
    if value.fract() == 0.0 && value.abs() <= i64::MAX as f64 {
        Value::from(value as i64)
    } else {
        Value::from(value)
    }
}
