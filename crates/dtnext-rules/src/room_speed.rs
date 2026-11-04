//! 房间生产系数投影（`rooms.<room>.<slot>.buff.speed` / POWER 的 `buff.laborSpeed`）。
//!
//! 官方服务端把「房间内干员技能提供的生产效率」算好后下发，客户端据此显示效率；此前本端从不写这两个
//! 字段，换班后客户端显示的生产效率会停留在种子存档的时刻。本模块按官方存档反推出的口径重算：
//!
//! `speed = Σ(每个在岗干员的同组最高百分比) + 房间基础系数`
//! - 同组取最高：同一干员的多个同族技能（如 `manu_prod_spd[001]` 与 `[011]`）只取最高一档；
//! - 基础系数（官方存档 7 个房间实例一致反推）：MANUFACTURE/TRADING `+0.03`，POWER/HIRE/TRAINING `+0.05`；
//! - POWER 的字段名是 `laborSpeed`（无人机充能速度），其余房间是 `speed`。
//!
//! **fail-safe**：只要房间里出现「计数型/条件型」技能（描述含「每…间/条/名/个/级/点」的百分比，例如
//! 「每 16 个工程机器人 +5%」）或房间 buff 带 `sSpeed`/`flag.ignoreGlobalSpeed` 特殊分流，本模块就整间跳过，
//! 保留官方下发的值——宁可显示旧值，也不写一个可能算错的值。MEETING 的线索搜集速度口径未确认，也跳过。

use std::collections::HashMap;

use serde_json::Value;

use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::mood::{active_buffs, buff_group_key, parse_percent_values, ActiveBuff, MAX_AP};
use crate::RuleError;

/// 房间类型 -> (buff 字段名, 速度技能族前缀, 基础系数)。
const ROOM_SPEEDS: [(&str, &str, &str, f64); 5] = [
    ("MANUFACTURE", "speed", "manu_prod_spd", 0.03),
    ("TRADING", "speed", "trade_ord_spd", 0.03),
    ("POWER", "laborSpeed", "power_rec_spd", 0.05),
    ("HIRE", "speed", "hire_spd", 0.05),
    ("TRAINING", "speed", "train_spd", 0.05),
];

/// 判定「计数型/条件型」描述：百分比依赖房间数/生产线/干员数/等级/资源点。
fn count_based(description: &str) -> bool {
    if !description.contains("每") {
        return false;
    }
    ["间", "条", "名", "个", "级", "点"]
        .iter()
        .any(|needle| description.contains(needle))
}

/// 从 `building.roomSlots` 读 (槽位, 房间类型, 在岗实例) 列表。
fn room_slots_of(state: &mut PlayerState) -> Vec<(String, String, Vec<i64>)> {
    let Some(slot_ids) = state.object_keys(&["building", "roomSlots"]) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(slot_ids.len());
    for slot in slot_ids {
        let Some(room_type) = state.get_str(&["building", "roomSlots", &slot, "roomId"]) else {
            continue;
        };
        let members = state
            .get(&["building", "roomSlots", &slot, "charInstIds"])
            .and_then(|value| {
                value.as_array().map(|list| {
                    list.iter()
                        .filter_map(|item| item.as_i64())
                        .filter(|inst| *inst > 0)
                        .collect::<Vec<i64>>()
                })
            })
            .unwrap_or_default();
        out.push((slot, room_type, members));
    }
    out
}

/// 房间当前 buff 里是否带「特殊分流」标记（有则整间跳过）。
fn special_speed_split(state: &mut PlayerState, room: &str, slot: &str) -> bool {
    let s_speed = state
        .get(&["building", "rooms", room, slot, "buff", "sSpeed"])
        .and_then(|value| value.as_f64())
        .unwrap_or(0.0);
    let ignore_global = state
        .get(&[
            "building",
            "rooms",
            room,
            slot,
            "buff",
            "flag",
            "ignoreGlobalSpeed",
        ])
        .and_then(|value| value.as_i64())
        .unwrap_or(0);
    s_speed.abs() > 1e-9 || ignore_global != 0
}

/// 单个房间的生产系数；`None` 表示出现计数型技能或缺少技能数据（整间跳过）。
fn speed_from_active(
    members: &[i64],
    family: &str,
    base: f64,
    active: &HashMap<i64, Vec<ActiveBuff>>,
) -> Option<f64> {
    let mut total = base;
    for inst in members {
        let Some(buffs) = active.get(inst) else {
            return None;
        };
        let mut best_by_group: HashMap<String, f64> = HashMap::new();
        for buff in buffs.iter().filter(|buff| buff.buff_id.starts_with(family)) {
            if count_based(&buff.description) {
                return None;
            }
            let percent: f64 = parse_percent_values(&buff.description).iter().sum();
            let group = buff_group_key(&buff.buff_id).to_string();
            let best = best_by_group.entry(group).or_insert(0.0);
            if percent > *best {
                *best = percent;
            }
        }
        total += best_by_group.values().sum::<f64>();
    }
    // 官方值保留 4 位小数（0.78/0.93 等），写入前同样取整避免浮点尾巴。
    Some((total * 10_000.0).round() / 10_000.0)
}

/// 换班热路径入口：复用 `recompute_char_scales` 已经解析好的在岗干员与激活技能，
/// 避免为投影再解析一遍 `troop.chars` / 技能表。
pub(crate) fn write_from_active(
    state: &mut PlayerState,
    slots: &[(String, String, Vec<i64>)],
    active: &HashMap<i64, Vec<ActiveBuff>>,
) -> Result<usize, RuleError> {
    let mut written = 0;
    for (room, field, family, base) in ROOM_SPEEDS {
        let Some(room_slots) = state.object_keys(&["building", "rooms", room]) else {
            continue;
        };
        for slot in room_slots {
            let members: &[i64] = slots
                .iter()
                .find(|(slot_id, room_type, _)| slot_id == &slot && room_type == room)
                .map(|(_, _, members)| members.as_slice())
                .unwrap_or(&[]);
            if members.is_empty() {
                continue;
            }
            if special_speed_split(state, room, &slot) {
                continue;
            }
            let Some(total) = speed_from_active(members, family, base, active) else {
                continue;
            };
            let current = state
                .get(&["building", "rooms", room, &slot, "buff", field])
                .and_then(|value| value.as_f64());
            if let Some(current) = current {
                if (current - total).abs() <= 1e-9 {
                    continue;
                }
            }
            state.set_value(
                &["building", "rooms", room, &slot, "buff", field],
                Value::from(total),
            )?;
            written += 1;
        }
    }
    Ok(written)
}

/// 独立入口（测试/工具用）：自行解析在岗干员技能后重算所有产出房间的生产系数。
pub fn apply_room_speed_projection(
    state: &mut PlayerState,
    package: Option<&Package>,
) -> Result<usize, RuleError> {
    let Some(package) = package else {
        return Ok(0);
    };
    let slots = room_slots_of(state);
    let mut active: HashMap<i64, Vec<ActiveBuff>> = HashMap::new();
    for (_, room, members) in &slots {
        for inst in members {
            if active.contains_key(inst) {
                continue;
            }
            let key = inst.to_string();
            let Some(char_id) = state.get_str(&["troop", "chars", &key, "charId"]) else {
                continue;
            };
            let level = state
                .get_i64(&["troop", "chars", &key, "level"])
                .unwrap_or(1);
            let phase = state
                .get_i64(&["troop", "chars", &key, "evolvePhase"])
                .unwrap_or(0);
            let ap = state
                .get_i64(&["building", "chars", &key, "ap"])
                .unwrap_or(MAX_AP);
            active.insert(
                *inst,
                active_buffs(package, &char_id, level, phase, room, ap <= 0),
            );
        }
    }
    write_from_active(state, &slots, &active)
}
