//! 基建被动结算（M2 第四切片）：发电站充能恢复、干员心情 AP、干员信赖 favor。
//!
//! 对齐参考实现 DoctorateTs app/game/modules/building/logic/accrue.ts 的
//! _recoverLabor / _accrueCharAp / _accrueFavor（_advanceBuilding 管线里的被动项）。
//! 时间由调用方传入（秒），不做 IO；只依赖 (内容包常数, 玩家状态)。
//!
//! 与参考实现的已知差异（见 README）：
//! - 充能速率只读存档里的 labor.buffSpeed，不重算发电站干员加成（需要 buff 技能解析）；
//! - lastApAddTime / lastFavorAddTime 写整数秒（参考实现写浮点毫秒秒），便于确定性回放。
//! - `accrue_building_outputs_to` 在换班等改写速度之前，用旧速度推进制造/贸易/训练；
//!   导入档缺少 `dnExt.trainingMaxPoint` 时用 troop skill 的 `completeUpgradeTime` 兜底完成。

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

mod elapsed;
mod hire;
pub use elapsed::{advance_building, building_clock, next_skill_boundary};
pub(crate) use elapsed::project_labor_speed;
pub(crate) use hire::{hire_stock_full, refresh_hire_timeline};
pub use hire::{enable_hire_idle_mood, hire_idle_mood_enabled};

/// 默认充能恢复间隔（秒/点）；内容包缺表时使用（官方建筑表 360）。
pub const DEFAULT_LABOR_RECOVER_TIME: i64 = 360;
/// 默认每日信赖量；内容包缺表时使用（官方 720，即每小时 30）。
pub const DEFAULT_BASIC_FAVOR_PER_DAY: i64 = 720;
/// 干员 AP 上限（官方 8,640,000）。
pub const MAX_CHAR_AP: f64 = 8_640_000.0;

/// building_data 根记录里的基建标量常数。
#[derive(Debug, Clone, Copy)]
pub struct BuildingConstants {
    pub labor_recover_time: i64,
    pub basic_favor_per_day: i64,
}

impl Default for BuildingConstants {
    fn default() -> Self {
        Self {
            labor_recover_time: DEFAULT_LABOR_RECOVER_TIME,
            basic_favor_per_day: DEFAULT_BASIC_FAVOR_PER_DAY,
        }
    }
}

/// 从内容包 building_data 根记录读基建常数；缺表/缺字段分别退回默认值。
pub fn load_building_constants(package: &Package) -> BuildingConstants {
    let defaults = BuildingConstants::default();
    let Some(root) = package.root_record("building_data", "clz_Torappu_BuildingData") else {
        return defaults;
    };
    BuildingConstants {
        labor_recover_time: root
            .i64("LaborRecoverTime")
            .filter(|value| *value > 0)
            .unwrap_or(defaults.labor_recover_time),
        basic_favor_per_day: root
            .i64("BasicFavorPerDay")
            .filter(|value| *value > 0)
            .unwrap_or(defaults.basic_favor_per_day),
    }
}

/// 一次被动结算的统计（changed 决定是否有可下发的状态变化）。
#[derive(Debug, Clone, Copy, Default)]
pub struct PassiveAccrual {
    /// 本次恢复的充能点数（封顶后可能小于按时间算出的理论值）。
    pub labor_gain: i64,
    /// lastUpdateTime 是否被推进（即使封顶也已经消费掉这段时间）。
    pub labor_advanced: bool,
    /// 推进了 lastApAddTime 的干员数。
    pub ap_advanced: usize,
    /// AP 实际上升的干员数。
    pub ap_recovered: usize,
    /// 实际发放了信赖的在岗/助战干员数。
    pub favor_targets: usize,
}

impl PassiveAccrual {
    pub fn changed(&self) -> bool {
        self.labor_gain > 0 || self.labor_advanced || self.ap_advanced > 0 || self.favor_targets > 0
    }
}

/// 一次推进全部被动项（调用顺序与 _advanceBuilding 一致：labor → AP → favor）。
pub fn accrue_passive(
    player: &mut PlayerState,
    constants: &BuildingConstants,
    ts: i64,
) -> Result<PassiveAccrual> {
    let mut out = PassiveAccrual::default();
    let (gain, advanced) = recover_labor(player, constants, ts)?;
    out.labor_gain = gain;
    out.labor_advanced = advanced;
    let (ap_advanced, ap_recovered) = accrue_char_ap(player, ts)?;
    out.ap_advanced = ap_advanced;
    out.ap_recovered = ap_recovered;
    out.favor_targets = accrue_favor(player, constants, ts)?;
    Ok(out)
}

/// 发电站充能（无人机）恢复：每 laborRecoverTime/(1+buffSpeed) 秒回 1 点，封顶 maxValue。
fn recover_labor(
    player: &mut PlayerState,
    constants: &BuildingConstants,
    ts: i64,
) -> Result<(i64, bool)> {
    let Some(labor) = player.get(&["building", "status", "labor"]) else {
        return Ok((0, false));
    };
    let Some(labor) = labor.as_object() else {
        return Ok((0, false));
    };
    let value = labor.get("value").and_then(Value::as_i64).unwrap_or(0);
    let max_value = labor
        .get("maxValue")
        .and_then(Value::as_i64)
        .unwrap_or(value);
    let buff_speed = labor
        .get("buffSpeed")
        .and_then(number_f64)
        .unwrap_or(0.0)
        .max(0.0);
    let last = labor
        .get("lastUpdateTime")
        .and_then(number_f64)
        .unwrap_or(ts as f64);
    let base_rate = constants.labor_recover_time.max(1) as f64;
    let rate = base_rate / (1.0 + buff_speed);
    let elapsed = ts as f64 - last;
    if elapsed <= 0.0 || rate <= 0.0 {
        return Ok((0, false));
    }
    let theory = (elapsed / rate).floor();
    if theory < 1.0 {
        return Ok((0, false));
    }
    let theory = theory as i64;
    let next = value.saturating_add(theory).min(max_value);
    if next != value {
        player.set_i64(&["building", "status", "labor", "value"], next)?;
    }
    player.set_i64(&["building", "status", "labor", "lastUpdateTime"], ts)?;
    Ok((next - value, true))
}

/// 干员心情（AP）：ap += elapsed × changeScale，clamp 到 [0, 8640000]。
///
/// 走状态层的批量快通道（一次遍历 building.chars 条目，避免逐人 5 层路径解析）。
/// 返回 (推进了 lastApAddTime 的人数, AP 实际上升的人数)。
pub fn accrue_char_ap(player: &mut PlayerState, ts: i64) -> Result<(usize, usize)> {
    Ok(player.advance_char_ap(ts as f64, MAX_CHAR_AP))
}

const ASSIST_FAVOR_CHANGED_AT: &[&str] = &["building", "assistFavorChangedAt"];

fn favor_targets(player: &mut PlayerState) -> Vec<i64> {
    let mut targets: Vec<i64> = Vec::new();
    let mut seen: HashSet<i64> = HashSet::new();
    if let Some(slot_keys) = player.object_keys(&["building", "roomSlots"]) {
        for slot_id in slot_keys {
            let ids = player
                .get(&["building", "roomSlots", slot_id.as_str(), "charInstIds"])
                .and_then(|value| value.as_array().cloned());
            let Some(ids) = ids else { continue };
            for id in ids {
                let Some(id) = id.as_i64() else { continue };
                if id > 0 && seen.insert(id) {
                    targets.push(id);
                }
            }
        }
    }
    if let Some(assist) = player
        .get(&["building", "assist"])
        .and_then(|value| value.as_array().cloned())
    {
        for id in assist {
            let Some(id) = id.as_i64() else { continue };
            if id > 0 && seen.insert(id) {
                targets.push(id);
            }
        }
    }
    targets
}

/// 先按旧名单结算；新成员此前既不在岗也不是副手时才重设起算点。
pub(crate) fn settle_assist_change(
    player: &mut PlayerState,
    constants: &BuildingConstants,
    package: Option<&Package>,
    incoming: i64,
    ts: i64,
) -> Result<i64> {
    let ts = ts.max(building_clock(player).unwrap_or(ts))
        .max(crate::ext::ext_get_i64(player, ASSIST_FAVOR_CHANGED_AT).unwrap_or(ts));
    if crate::intimacy::favor_bubbles_enabled(player) {
        // 气泡模式按刷新点生成，不写逐秒累积基准。
        crate::intimacy::accrue_favor_bubbles(player, package, ts)?;
        return Ok(ts);
    }
    let targets = favor_targets(player);
    let new_target = incoming > 0 && !targets.contains(&incoming);
    accrue_favor_for(player, constants, ts, targets, true)?;
    if new_target {
        let inst = incoming.to_string();
        let path = ["building", "favor", inst.as_str()];
        let last = crate::ext::ext_get(player, &path).and_then(|v| v.as_f64());
        if !last.is_some_and(|last| last >= ts as f64) {
            crate::ext::ext_set(player, &path, Value::from(ts as f64))?;
        }
    }
    crate::ext::ext_set_i64(player, ASSIST_FAVOR_CHANGED_AT, ts)?;
    Ok(ts)
}

/// 在岗与副手按时长累积；未发生新版换人的历史档保留原时间戳行为。
fn accrue_favor(player: &mut PlayerState, constants: &BuildingConstants, ts: i64) -> Result<usize> {
    let targets = favor_targets(player);
    let forward_only = crate::ext::ext_get_i64(player, ASSIST_FAVOR_CHANGED_AT).is_some();
    accrue_favor_for(player, constants, ts, targets, forward_only)
}

fn accrue_favor_for(
    player: &mut PlayerState,
    constants: &BuildingConstants,
    ts: i64,
    targets: Vec<i64>,
    forward_only: bool,
) -> Result<usize> {
    let per_day = constants.basic_favor_per_day.max(0) as f64;
    let per_sec = (per_day / 24.0).max(1.0) / 3600.0;
    let ts_f = ts as f64;
    let mut updated = 0usize;
    for inst in targets {
        let inst_key = inst.to_string();
        let inst_str = inst_key.as_str();
        // 读旧基准并刷新 lastFavorAddTime（存在 dnExt.building.favor.<inst>）；不在 building.chars 则跳过。
        if !player.contains(&["building", "chars", inst_str]) {
            continue;
        }
        let last = crate::ext::ext_get(player, &["building", "favor", inst_str])
            .and_then(|value| value.as_f64())
            .unwrap_or(ts_f);
        if forward_only && last > ts_f {
            continue;
        }
        crate::ext::ext_set(player, &["building", "favor", inst_str], Value::from(ts_f))?;
        let elapsed = ts_f - last;
        if elapsed <= 0.0 {
            continue;
        }
        let gain = elapsed * per_sec;
        if gain <= 0.0 {
            continue;
        }
        // 累加 troop.chars / troop.charGroup 的 favorPoint；不在 troop.chars 则跳过。
        if !player.add_favor_point(inst_str, gain) {
            continue;
        }
        updated += 1;
    }
    Ok(updated)
}

/// 一次训练室推进的统计。
#[derive(Debug, Clone, Copy, Default)]
pub struct TrainingAccrual {
    /// 推进了 lastUpdateTime 的训练室数。
    pub rooms_advanced: usize,
    /// 训练进度到达 maxPoint、转为待领取（state=2）的训练室数。
    pub rooms_completed: usize,
}

impl TrainingAccrual {
    pub fn changed(&self) -> bool {
        self.rooms_advanced > 0 || self.rooms_completed > 0
    }
}

/// 训练室进度结算（对齐参考实现 mastery.ts 的 _accrueTraining）。
///
/// processPoint += elapsed × trainee.speed；maxPoint>0 且到达上限 → trainee.state=2（待领取）。
/// 只推进 state===1（TRAINING）的房间，并刷新房间 lastUpdateTime（写标量叶子，
/// 不整体覆盖 trainee 对象，避免 PlayerState 的 Raw 叶子塌陷）。
pub fn accrue_training(player: &mut PlayerState, ts: i64) -> Result<TrainingAccrual> {
    accrue_training_with_package(player, None, ts)
}

fn accrue_training_with_package(
    player: &mut PlayerState,
    package: Option<&Package>,
    ts: i64,
) -> Result<TrainingAccrual> {
    let mut out = TrainingAccrual::default();
    let Some(rooms) = player
        .get(&["building", "rooms", "TRAINING"])
        .and_then(|value| value.as_object().cloned())
    else {
        return Ok(out);
    };
    let ts_f = ts as f64;
    let mut keys: Vec<String> = rooms.keys().cloned().collect();
    keys.sort();
    for slot_id in keys {
        let Some(room) = rooms.get(&slot_id) else {
            continue;
        };
        let Some(trainee) = room.get("trainee").and_then(Value::as_object) else {
            continue;
        };
        if trainee.get("state").and_then(Value::as_i64) != Some(1) {
            continue;
        }
        let last = room
            .get("lastUpdateTime")
            .and_then(number_f64)
            .unwrap_or(ts_f);
        let elapsed = ts_f - last;
        if elapsed <= 0.0 {
            continue;
        }
        let speed = trainee
            .get("speed")
            .and_then(number_f64)
            .unwrap_or(1.0)
            .max(0.0);
        let before = trainee
            .get("processPoint")
            .and_then(number_f64)
            .unwrap_or(0.0);
        let after = before + elapsed * speed;
        // 训练时长上限存在 dnExt（旧版写在 trainee.maxPoint，客户端契约里没有）。
        let max_point =
            crate::ext::ext_get(player, &["building", "trainingMaxPoint", slot_id.as_str()])
                .and_then(|value| value.as_f64())
                .unwrap_or(0.0);
        // 官服/导入档的进行中训练没有 dnExt.maxPoint；此时以 troop skill 的绝对
        // completeUpgradeTime 作为完成兜底，避免 state=1 永久卡住。
        let trainee_inst = trainee
            .get("charInstId")
            .and_then(Value::as_i64)
            .unwrap_or(-1);
        let target_skill = trainee
            .get("targetSkill")
            .and_then(Value::as_i64)
            .unwrap_or(-1);
        let complete_at = if trainee_inst > 0 && target_skill >= 0 {
            crate::specialization::read_skill(player, trainee_inst, target_skill)
                .and_then(|skill| skill.get("completeUpgradeTime").and_then(Value::as_i64))
                .unwrap_or(-1)
        } else {
            -1
        };
        let completed = if max_point > 0.0 {
            after >= max_point
        } else {
            complete_at > 0 && ts >= complete_at
        };
        if let Some(package) = package {
            let through = if completed && max_point > 0.0 && speed > 0.0 {
                ts_f.min(last + ((max_point - before) / speed).max(0.0))
            } else if completed && complete_at > 0 {
                ts_f.min(complete_at as f64)
            } else {
                ts_f
            };
            crate::specialization::accrue_assistance(
                player, package, &slot_id, room, (last, through),
            )?;
            if completed {
                crate::specialization::settle_assistance(player, package, &slot_id, room)?;
            }
        }
        // 到顶后把进度钉在 maxPoint（与客户端展示一致，避免 28801/28800 这类溢出值）。
        let progress = if completed && max_point > 0.0 {
            max_point
        } else {
            after
        };
        player.set_f64(
            &[
                "building",
                "rooms",
                "TRAINING",
                slot_id.as_str(),
                "trainee",
                "processPoint",
            ],
            progress,
        )?;
        if completed {
            player.set_i64(
                &[
                    "building",
                    "rooms",
                    "TRAINING",
                    slot_id.as_str(),
                    "trainee",
                    "state",
                ],
                2,
            )?;
            out.rooms_completed += 1;
        }
        player.set_i64(
            &[
                "building",
                "rooms",
                "TRAINING",
                slot_id.as_str(),
                "lastUpdateTime",
            ],
            ts,
        )?;
        out.rooms_advanced += 1;
    }
    Ok(out)
}

/// 维护暖机工时。新时间线额外按座位判定是否重新进驻；旧 WAL 只按房间判断。
pub fn accrue_warmup(state: &mut PlayerState, ts: i64) -> Result<bool, crate::RuleError> {
    let elapsed_clock = building_clock(state).is_some();
    let Some(slot_ids) = state.object_keys(&["building", "roomSlots"]) else {
        return Ok(false);
    };
    let mut work_slot_of: HashMap<i64, (String, i64)> = HashMap::new();
    for slot_id in slot_ids {
        let room_type = state.get_str(&["building", "roomSlots", &slot_id, "roomId"]);
        if matches!(room_type.as_deref(), Some("DORMITORY" | "CONTROL")) {
            continue;
        }
        let Some(members) = state
            .get(&["building", "roomSlots", &slot_id, "charInstIds"])
            .and_then(|value| value.as_array().cloned())
        else {
            continue;
        };
        for (seat, member) in members.iter().enumerate() {
            if let Some(inst) = member.as_i64().filter(|inst| *inst > 0) {
                work_slot_of.insert(inst, (slot_id.clone(), seat as i64));
            }
        }
    }
    let Some(char_keys) = state.object_keys(&["building", "chars"]) else {
        return Ok(false);
    };
    let mut changed = false;
    for key in char_keys {
        let inst = key.parse::<i64>().ok();
        let slot = inst.and_then(|inst| work_slot_of.get(&inst).cloned());
        let base = ["building", "chars", key.as_str()];
        let sec_path: Vec<&str> = base.iter().copied().chain(["warmupSec"]).collect();
        let slot_path: Vec<&str> = base.iter().copied().chain(["warmupSlot"]).collect();
        let seat_path = ["building", "warmupSeat", key.as_str()];
        let Some((slot, seat)) = slot else {
            if elapsed_clock {
                changed |= crate::ext::ext_remove(state, &seat_path)?;
            }
            if state.get_i64(&sec_path).unwrap_or(0) != 0 {
                state.set_i64(&sec_path, 0)?;
                changed = true;
            }
            if state
                .get_str(&slot_path)
                .is_some_and(|value| !value.is_empty())
            {
                state.set_value(&slot_path, json!(""))?;
                changed = true;
            }
            continue;
        };
        let ts_path: Vec<&str> = base.iter().copied().chain(["warmupTs"]).collect();
        let last = state.get_i64(&ts_path).unwrap_or(ts);
        if elapsed_clock && ts < last {
            continue;
        }
        let elapsed = ts.saturating_sub(last).max(0);
        let previous_sec = state.get_i64(&sec_path).unwrap_or(0).max(0);
        let same_slot = state.get_str(&slot_path).as_deref() == Some(slot.as_str());
        let same_seat = !elapsed_clock
            || crate::ext::ext_get_i64(state, &seat_path).is_none_or(|previous| previous == seat);
        let next_sec = if same_slot && same_seat {
            previous_sec.saturating_add(elapsed)
        } else {
            0
        };
        if state.get_i64(&sec_path) != Some(next_sec) {
            state.set_i64(&sec_path, next_sec)?;
            changed = true;
        }
        if state.get_str(&slot_path).as_deref() != Some(slot.as_str()) {
            state.set_value(&slot_path, json!(slot))?;
            changed = true;
        }
        if state.get_i64(&ts_path) != Some(ts) {
            state.set_i64(&ts_path, ts)?;
            changed = true;
        }
        if elapsed_clock {
            changed |= crate::ext::ext_set_i64(state, &seat_path, seat)?;
        }
    }
    Ok(changed)
}

pub(crate) fn refresh_staffing(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
) -> Result<(), crate::RuleError> {
    let now = if let Some(cursor) = building_clock(state) {
        let now = now.max(cursor);
        accrue_warmup(state, now)?;
        now
    } else {
        now
    };
    crate::mood::recompute_char_scales_at(state, package, now)?;
    Ok(())
}

/// 在换班等改写速度之前，用旧速度推进制造/贸易/训练；导入档缺少
/// `dnExt.trainingMaxPoint` 时用 troop skill 的 `completeUpgradeTime` 兜底完成。
pub fn accrue_building_outputs_to(
    state: &mut PlayerState,
    package: Option<&Package>,
    ts: i64,
) -> std::result::Result<(), crate::RuleError> {
    if let (Some(last), Some(package)) = (building_clock(state), package) {
        if last < ts {
            let mut prepared = state.fork();
            advance_building(
                &mut prepared,
                Some(package),
                &load_building_constants(package),
                &crate::manufacture::load_manufact_formulas(package),
                &crate::trading::load_trading_constants(package),
                &crate::clue::load_clue_constants(package),
                ts,
            )
            .map_err(|error| crate::RuleError::internal(error.to_string()))?;
            *state = prepared;
        }
        return Ok(());
    }
    accrue_warmup(state, ts)?;
    if let Some(package) = package {
        let formulas = crate::manufacture::load_manufact_formulas(package);
        let mut slots = state
            .object_keys(&["building", "rooms", "MANUFACTURE"])
            .unwrap_or_default();
        slots.sort();
        for slot_id in slots {
            crate::manufacture::accrue_manufacture(state, &formulas, &slot_id, ts)?;
        }
        let trading = crate::trading::load_trading_constants(package);
        crate::trading::accrue_trading_with_package(state, &trading, Some(package), ts)?;
    }
    accrue_training(state, ts).map_err(|err| crate::RuleError::internal(err.to_string()))?;
    Ok(())
}

fn number_f64(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        _ => None,
    }
}
