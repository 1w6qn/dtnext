//! 干员信赖（/building/gainIntimacy、/building/gainAllIntimacy、/building/gainAssistIntimacy、
//! /building/confirmPrivateDormIntimacy）。
//!
//! 对齐参考实现 DoctorateTs app/game/modules/building/logic/chars.ts：
//! - `_addFavor`：同时写 `troop.chars[instId].favorPoint` 与 `troop.charGroup[charId].favorPoint`（不封顶）；
//! - `_intimacyGain` = `round(basicFavorPerDay / 60)`（官方 720 → 每次 12 点），下限 1；
//! - `gainAllIntimacy` 遍历 roomSlots 里的在岗干员（去重）+ building.assist 助战列表（去重），
//!   响应返回 normal / assist 计数（客户端 `BuildingGainAllIntimacyResponse`）；
//! - `confirmPrivateDormIntimacy` 把指定干员的信赖直接抬到上限 `FavorTable.maxFavor`（官方 25570）。
//!
//! 与参考实现的差异：计数按**实际写入**的干员统计（参考实现按遍历次数统计，干员缺失时会计多）。

use std::collections::HashSet;

use anyhow::Result;
use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::Value;

/// `favor_table` 根记录类名（字段 `MaxFavor`，官方 25570）。
const FAVOR_TABLE: &str = "favor_table";
const FAVOR_ROOT_CLASS: &str = "clz_Torappu_FavorTable";
/// 信赖上限缺省值（官方 `FavorTable.maxFavor`）。
pub const DEFAULT_MAX_FAVOR: i64 = 25570;
/// 每次领取信赖的基准分母（官方 `basicFavorPerDay / 60`）。
const FAVOR_PER_GAIN_DIVISOR: f64 = 60.0;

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
    /// 是否真的写入了（干员不存在 / 点数非正时 false）。
    pub applied: bool,
    pub char_inst_id: i64,
    pub char_id: Option<String>,
    /// 写入后的信赖点数。
    pub favor: f64,
    /// 本次增加的点数。
    pub gain: i64,
}

/// 一次「全部信赖」写入的结果（响应 normal / assist 计数）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AllIntimacyOutcome {
    pub normal: i64,
    pub assist: i64,
}

/// 一次「助战信赖」写入的结果。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AssistIntimacyOutcome {
    pub assist: i64,
}

/// 一次「确认私人宿舍信赖」的结果。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PrivateDormIntimacyOutcome {
    pub applied: bool,
    pub char_inst_id: i64,
    pub char_id: Option<String>,
    pub favor: i64,
}

/// 干员信赖写入（`_addFavor`）：chars 与 charGroup 同步加，不封顶。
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
    }))
}

/// `/building/gainIntimacy`：给单名干员加一次信赖。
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

/// `/building/gainAllIntimacy`：在岗 + 助战干员各加一次信赖。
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

/// `/building/gainAssistIntimacy`：只给助战列表的干员加一次信赖。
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

/// `/building/confirmPrivateDormIntimacy`：把指定干员信赖直接抬到上限（官方 25570）。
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
