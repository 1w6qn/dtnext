//! 基建被动结算（M2 第四切片）：发电站充能恢复、干员心情 AP、干员信赖 favor。
//!
//! 对齐参考实现 DoctorateTs app/game/modules/building/logic/accrue.ts 的
//! _recoverLabor / _accrueCharAp / _accrueFavor（_advanceBuilding 管线里的被动项）。
//! 时间由调用方传入（秒），不做 IO；只依赖 (内容包常数, 玩家状态)。
//!
//! 与参考实现的已知差异（见 README）：
//! - 充能速率只读存档里的 labor.buffSpeed，不重算发电站干员加成（需要 buff 技能解析）；
//! - lastApAddTime / lastFavorAddTime 写整数秒（参考实现写浮点毫秒秒），便于确定性回放。

use std::collections::HashSet;

use anyhow::Result;
use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::Value;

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
        self.labor_gain > 0
            || self.labor_advanced
            || self.ap_advanced > 0
            || self.favor_targets > 0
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
/// 读路径全部走标量叶子（不克隆整个 building.chars：真实存档 312 人 / 76 KB，
/// 每次 tick 克隆一次要 1.3-1.8 ms，是本阶段最大的固定成本）。
/// 返回 (推进了 lastApAddTime 的人数, AP 实际上升的人数)。
pub fn accrue_char_ap(player: &mut PlayerState, ts: i64) -> Result<(usize, usize)> {
    let Some(keys) = player.object_keys(&["building", "chars"]) else {
        return Ok((0, 0));
    };
    let ts_f = ts as f64;
    let mut advanced = 0usize;
    let mut recovered = 0usize;
    for inst_id in keys {
        let inst = inst_id.as_str();
        let last = player
            .get_f64(&["building", "chars", inst, "lastApAddTime"])
            .unwrap_or(ts_f);
        let elapsed = ts_f - last;
        if elapsed <= 0.0 {
            continue;
        }
        if player.set_value(
            &["building", "chars", inst, "lastApAddTime"],
            Value::from(ts_f),
        )? {
            advanced += 1;
        }
        let scale = player
            .get_f64(&["building", "chars", inst, "changeScale"])
            .unwrap_or(0.0);
        if scale == 0.0 {
            continue;
        }
        let before = player
            .get_f64(&["building", "chars", inst, "ap"])
            .unwrap_or(0.0);
        let after = (before + elapsed * scale).clamp(0.0, MAX_CHAR_AP);
        if after > before {
            recovered += 1;
        }
        if after != before {
            player.set_value(&["building", "chars", inst, "ap"], Value::from(after))?;
        }
    }
    Ok((advanced, recovered))
}

/// 干员信赖：在岗（roomSlots）+ 助战（assist）干员按 basicFavorPerDay/24h 累积，
/// 写入 troop.chars[instId].favorPoint 与 troop.charGroup[charId].favorPoint（不封顶）。
///
/// 与 AP 一样只走标量叶子：不再逐人克隆 building.chars / troop.chars 对象
/// （真实存档 48 个在岗目标，每人 2-3 次对象克隆在 tick 里累计约 0.5-1.5 ms）。
fn accrue_favor(
    player: &mut PlayerState,
    constants: &BuildingConstants,
    ts: i64,
) -> Result<usize> {
    let per_day = constants.basic_favor_per_day.max(0) as f64;
    let per_sec = (per_day / 24.0).max(1.0) / 3600.0;
    if per_sec <= 0.0 {
        return Ok(0);
    }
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
    if targets.is_empty() {
        return Ok(0);
    }
    let building_chars: HashSet<String> = player
        .object_keys(&["building", "chars"])
        .unwrap_or_default()
        .into_iter()
        .collect();
    let troop_chars: HashSet<String> = player
        .object_keys(&["troop", "chars"])
        .unwrap_or_default()
        .into_iter()
        .collect();
    let char_groups: HashSet<String> = player
        .object_keys(&["troop", "charGroup"])
        .unwrap_or_default()
        .into_iter()
        .collect();
    let ts_f = ts as f64;
    let mut updated = 0usize;
    for inst in targets {
        let inst_key = inst.to_string();
        let inst_str = inst_key.as_str();
        if !building_chars.contains(&inst_key) {
            continue;
        }
        let last = player
            .get_f64(&["building", "chars", inst_str, "lastFavorAddTime"])
            .unwrap_or(ts_f);
        let elapsed = ts_f - last;
        // 无论是否有增量都推进基准（参考实现同样处理）。
        player.set_value(
            &["building", "chars", inst_str, "lastFavorAddTime"],
            Value::from(ts_f),
        )?;
        if elapsed <= 0.0 {
            continue;
        }
        let gain = elapsed * per_sec;
        if gain <= 0.0 {
            continue;
        }
        if !troop_chars.contains(&inst_key) {
            continue;
        }
        let char_id = player
            .get_str(&["troop", "chars", inst_str, "charId"])
            .unwrap_or_default();
        let favor = player
            .get_f64(&["troop", "chars", inst_str, "favorPoint"])
            .unwrap_or(0.0);
        player.set_value(
            &["troop", "chars", inst_str, "favorPoint"],
            Value::from(favor + gain),
        )?;
        if char_id.is_empty() {
            updated += 1;
            continue;
        }
        if char_groups.contains(&char_id) {
            let group_favor = player
                .get_f64(&["troop", "charGroup", char_id.as_str(), "favorPoint"])
                .unwrap_or(0.0);
            player.set_value(
                &["troop", "charGroup", char_id.as_str(), "favorPoint"],
                Value::from(group_favor + gain),
            )?;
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
        let max_point = trainee
            .get("maxPoint")
            .and_then(number_f64)
            .unwrap_or(0.0);
        let completed = max_point > 0.0 && after >= max_point;
        // 到顶后把进度钉在 maxPoint（与客户端展示一致，避免 28801/28800 这类溢出值）。
        let progress = if completed { max_point } else { after };
        player.set_value(
            &["building", "rooms", "TRAINING", slot_id.as_str(), "trainee", "processPoint"],
            Value::from(progress),
        )?;
        if completed {
            player.set_value(
                &["building", "rooms", "TRAINING", slot_id.as_str(), "trainee", "state"],
                Value::from(2),
            )?;
            out.rooms_completed += 1;
        }
        player.set_value(
            &["building", "rooms", "TRAINING", slot_id.as_str(), "lastUpdateTime"],
            Value::from(ts),
        )?;
        out.rooms_advanced += 1;
    }
    Ok(out)
}

fn number_f64(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        _ => None,
    }
}
