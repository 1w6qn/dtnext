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
fn accrue_char_ap(player: &mut PlayerState, ts: i64) -> Result<(usize, usize)> {
    let Some(chars) = player.get(&["building", "chars"]) else {
        return Ok((0, 0));
    };
    let Some(chars) = chars.as_object() else {
        return Ok((0, 0));
    };
    let ts_f = ts as f64;
    let mut advanced = 0usize;
    let mut recovered = 0usize;
    for (inst_id, entry) in chars {
        let Some(entry) = entry.as_object() else {
            continue;
        };
        let last = entry
            .get("lastApAddTime")
            .and_then(number_f64)
            .unwrap_or(ts_f);
        let elapsed = ts_f - last;
        if elapsed <= 0.0 {
            continue;
        }
        if player.set_value(
            &["building", "chars", inst_id.as_str(), "lastApAddTime"],
            Value::from(ts_f),
        )? {
            advanced += 1;
        }
        let scale = entry
            .get("changeScale")
            .and_then(number_f64)
            .unwrap_or(0.0);
        if scale == 0.0 {
            continue;
        }
        let before = entry.get("ap").and_then(number_f64).unwrap_or(0.0);
        let after = (before + elapsed * scale).clamp(0.0, MAX_CHAR_AP);
        if after > before {
            recovered += 1;
        }
        if after != before {
            player.set_value(
                &["building", "chars", inst_id.as_str(), "ap"],
                Value::from(after),
            )?;
        }
    }
    Ok((advanced, recovered))
}

/// 干员信赖：在岗（roomSlots）+ 助战（assist）干员按 basicFavorPerDay/24h 累积，
/// 写入 troop.chars[instId].favorPoint 与 troop.charGroup[charId].favorPoint（不封顶）。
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
    if let Some(slots) = player.get(&["building", "roomSlots"]) {
        if let Some(slots) = slots.as_object() {
            for slot in slots.values() {
                let Some(ids) = slot.get("charInstIds").and_then(Value::as_array) else {
                    continue;
                };
                for id in ids {
                    let Some(id) = id.as_i64() else { continue };
                    if id > 0 && seen.insert(id) {
                        targets.push(id);
                    }
                }
            }
        }
    }
    if let Some(assist) = player.get(&["building", "assist"]) {
        if let Some(assist) = assist.as_array() {
            for id in assist {
                let Some(id) = id.as_i64() else { continue };
                if id > 0 && seen.insert(id) {
                    targets.push(id);
                }
            }
        }
    }
    let ts_f = ts as f64;
    let mut updated = 0usize;
    for inst in targets {
        let inst_key = inst.to_string();
        let Some(entry) = player.get(&["building", "chars", inst_key.as_str()]) else {
            continue;
        };
        let last = entry
            .get("lastFavorAddTime")
            .and_then(number_f64)
            .unwrap_or(ts_f);
        let elapsed = ts_f - last;
        // 无论是否有增量都推进基准（参考实现同样处理）。
        player.set_value(
            &["building", "chars", inst_key.as_str(), "lastFavorAddTime"],
            Value::from(ts_f),
        )?;
        if elapsed <= 0.0 {
            continue;
        }
        let gain = elapsed * per_sec;
        if gain <= 0.0 {
            continue;
        }
        let Some(troop_char) = player.get(&["troop", "chars", inst_key.as_str()]) else {
            continue;
        };
        let Some(troop_char) = troop_char.as_object() else {
            continue;
        };
        let char_id = troop_char
            .get("charId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let favor = troop_char
            .get("favorPoint")
            .and_then(number_f64)
            .unwrap_or(0.0);
        player.set_value(
            &["troop", "chars", inst_key.as_str(), "favorPoint"],
            Value::from(favor + gain),
        )?;
        if char_id.is_empty() {
            updated += 1;
            continue;
        }
        if let Some(group) = player.get(&["troop", "charGroup", char_id.as_str()]) {
            let group_favor = group.get("favorPoint").and_then(number_f64).unwrap_or(0.0);
            player.set_value(
                &["troop", "charGroup", char_id.as_str(), "favorPoint"],
                Value::from(group_favor + gain),
            )?;
        }
        updated += 1;
    }
    Ok(updated)
}

fn number_f64(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REAL_PKG: &str =
        r"D:\develop\DoctorateNext\data\pkg\7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793";

    fn state(json: &str) -> PlayerState {
        PlayerState::from_save_str(json).expect("fixture json")
    }

    #[test]
    fn defaults_when_table_missing() {
        let constants = BuildingConstants::default();
        assert_eq!(constants.labor_recover_time, DEFAULT_LABOR_RECOVER_TIME);
        assert_eq!(constants.basic_favor_per_day, DEFAULT_BASIC_FAVOR_PER_DAY);
    }

    #[test]
    fn loads_real_building_constants() {
        let path = std::path::Path::new(REAL_PKG);
        if !path.join("manifest.json").is_file() {
            eprintln!("skip: content package not found at {REAL_PKG}");
            return;
        }
        let package = Package::open(path).expect("open package");
        let constants = load_building_constants(&package);
        assert_eq!(constants.labor_recover_time, 360);
        assert_eq!(constants.basic_favor_per_day, 720);
    }

    #[test]
    fn labor_recovers_by_elapsed_over_rate() {
        let mut st = state(
            r#"{"building":{"status":{"labor":{"value":10,"maxValue":225,"buffSpeed":0,"lastUpdateTime":1000}}},"troop":{"chars":{},"charGroup":{}}}"#,
        );
        let out = accrue_passive(&mut st, &BuildingConstants::default(), 1720).unwrap();
        assert_eq!(out.labor_gain, 2);
        assert!(out.labor_advanced);
        assert_eq!(st.get_i64(&["building", "status", "labor", "value"]), Some(12));
        assert_eq!(
            st.get_i64(&["building", "status", "labor", "lastUpdateTime"]),
            Some(1720)
        );
    }

    #[test]
    fn labor_buff_speed_shortens_interval() {
        let mut st = state(
            r#"{"building":{"status":{"labor":{"value":0,"maxValue":225,"buffSpeed":1.0,"lastUpdateTime":1000}}},"troop":{"chars":{},"charGroup":{}}}"#,
        );
        let out = accrue_passive(&mut st, &BuildingConstants::default(), 1720).unwrap();
        // rate = 360 / (1 + 1.0) = 180 → 720 秒回 4 点
        assert_eq!(out.labor_gain, 4);
        assert_eq!(st.get_i64(&["building", "status", "labor", "value"]), Some(4));
    }

    #[test]
    fn labor_caps_at_max_value() {
        let mut st = state(
            r#"{"building":{"status":{"labor":{"value":224,"maxValue":225,"lastUpdateTime":1000}}},"troop":{"chars":{},"charGroup":{}}}"#,
        );
        let out = accrue_passive(&mut st, &BuildingConstants::default(), 1720).unwrap();
        assert_eq!(out.labor_gain, 1);
        assert!(out.labor_advanced);
        assert_eq!(st.get_i64(&["building", "status", "labor", "value"]), Some(225));
        assert_eq!(
            st.get_i64(&["building", "status", "labor", "lastUpdateTime"]),
            Some(1720)
        );
    }

    #[test]
    fn labor_no_gain_keeps_state_untouched() {
        let mut st = state(
            r#"{"building":{"status":{"labor":{"value":10,"maxValue":225,"lastUpdateTime":1000}}},"troop":{"chars":{},"charGroup":{}}}"#,
        );
        let version = st.version();
        let out = accrue_passive(&mut st, &BuildingConstants::default(), 1100).unwrap();
        assert_eq!(out.labor_gain, 0);
        assert!(!out.labor_advanced);
        assert!(!out.changed());
        assert_eq!(st.version(), version);
    }

    #[test]
    fn char_ap_accrues_clamps_and_advances_baseline() {
        let mut st = state(
            r#"{"building":{"chars":{
                "1":{"charId":"char_a","changeScale":-55,"ap":1000,"lastApAddTime":1000},
                "2":{"charId":"char_b","changeScale":405,"ap":10,"lastApAddTime":1000},
                "3":{"charId":"char_c","changeScale":0,"ap":500,"lastApAddTime":1000}
            }},"troop":{"chars":{},"charGroup":{}}}"#,
        );
        let out = accrue_passive(&mut st, &BuildingConstants::default(), 1100).unwrap();
        assert_eq!(out.ap_advanced, 3);
        assert_eq!(out.ap_recovered, 1);
        // 工作干员：1000 - 55*100 < 0 → clamp 0
        assert_eq!(st.get_f64(&["building", "chars", "1", "ap"]), Some(0.0));
        // 宿舍干员：10 + 405*100
        assert_eq!(
            st.get_f64(&["building", "chars", "2", "ap"]),
            Some(10.0 + 405.0 * 100.0)
        );
        // changeScale=0 的干员 AP 不变，但基准时间推进
        assert_eq!(st.get_f64(&["building", "chars", "3", "ap"]), Some(500.0));
        for inst in ["1", "2", "3"] {
            assert_eq!(
                st.get_f64(&["building", "chars", inst, "lastApAddTime"]),
                Some(1100.0)
            );
        }
    }

    #[test]
    fn char_ap_skips_future_baseline() {
        let mut st = state(
            r#"{"building":{"chars":{"1":{"charId":"char_a","changeScale":405,"ap":10,"lastApAddTime":2000}}},"troop":{"chars":{},"charGroup":{}}}"#,
        );
        let out = accrue_passive(&mut st, &BuildingConstants::default(), 1100).unwrap();
        assert_eq!(out.ap_advanced, 0);
        assert_eq!(st.get_f64(&["building", "chars", "1", "ap"]), Some(10.0));
        assert_eq!(
            st.get_f64(&["building", "chars", "1", "lastApAddTime"]),
            Some(2000.0)
        );
    }

    #[test]
    fn char_ap_clamps_at_upper_bound() {
        let mut st = state(
            r#"{"building":{"chars":{"1":{"charId":"char_a","changeScale":405,"ap":8600000,"lastApAddTime":1000}}},"troop":{"chars":{},"charGroup":{}}}"#,
        );
        accrue_passive(&mut st, &BuildingConstants::default(), 1100).unwrap();
        assert_eq!(
            st.get_f64(&["building", "chars", "1", "ap"]),
            Some(MAX_CHAR_AP)
        );
    }

    #[test]
    fn favor_accrues_for_room_and_assist_chars() {
        let json = r#"{
            "building":{
                "chars":{
                    "1":{"charId":"char_a","lastFavorAddTime":1000},
                    "2":{"charId":"char_b"},
                    "3":{"charId":"char_c","lastFavorAddTime":1000},
                    "9":{"charId":"char_x","lastFavorAddTime":1000}
                },
                "roomSlots":{"slot_1":{"charInstIds":[1,2]},"slot_2":{"charInstIds":[-1,0]}},
                "assist":[3]
            },
            "troop":{
                "chars":{
                    "1":{"charId":"char_a","favorPoint":100},
                    "2":{"charId":"char_b","favorPoint":0},
                    "3":{"charId":"char_c","favorPoint":5}
                },
                "charGroup":{"char_a":{"favorPoint":50}}
            }
        }"#;
        let mut st = state(json);
        let out = accrue_passive(&mut st, &BuildingConstants::default(), 1120).unwrap();
        // perSec = 720/24/3600 = 1/120；elapsed=120 → gain=1
        assert_eq!(out.favor_targets, 2);
        assert_eq!(
            st.get_f64(&["troop", "chars", "1", "favorPoint"]),
            Some(101.0)
        );
        assert_eq!(
            st.get_f64(&["troop", "charGroup", "char_a", "favorPoint"]),
            Some(51.0)
        );
        // 首次引入 lastFavorAddTime 的干员只写基准，不发放
        assert_eq!(st.get_f64(&["troop", "chars", "2", "favorPoint"]), Some(0.0));
        assert_eq!(
            st.get_f64(&["building", "chars", "2", "lastFavorAddTime"]),
            Some(1120.0)
        );
        // 助战干员有信赖，但没有 charGroup 条目时只写 troop.chars
        assert_eq!(st.get_f64(&["troop", "chars", "3", "favorPoint"]), Some(6.0));
        // 不在岗/未助战的干员完全不结算
        assert_eq!(
            st.get_f64(&["building", "chars", "9", "lastFavorAddTime"]),
            Some(1000.0)
        );
        assert_eq!(
            st.get_f64(&["building", "chars", "1", "lastFavorAddTime"]),
            Some(1120.0)
        );
    }

    #[test]
    fn favor_uses_configured_daily_amount() {
        let json = r#"{
            "building":{
                "chars":{"1":{"charId":"char_a","lastFavorAddTime":1000}},
                "roomSlots":{"slot_1":{"charInstIds":[1]}}
            },
            "troop":{"chars":{"1":{"charId":"char_a","favorPoint":0}},"charGroup":{}}
        }"#;
        let mut st = state(json);
        let constants = BuildingConstants {
            labor_recover_time: 360,
            basic_favor_per_day: 1440,
        };
        accrue_passive(&mut st, &constants, 1120).unwrap();
        // perSec = 1440/24/3600 = 1/60；elapsed=120 → gain=2
        assert_eq!(
            st.get_f64(&["troop", "chars", "1", "favorPoint"]),
            Some(2.0)
        );
    }
}
