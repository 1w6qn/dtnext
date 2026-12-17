//! 按设施和干员实例记录房间心情消耗修正。

use super::*;

/// 输出房 apCost.self 按实例记录每小时消耗减少量 ×100，回收站从载荷 v27 起启用。
/// 换班或涣散后旧条目写零，客户端视同缺失，delta 只需改写路径。训练室 apCost 为标量。
const COST_ROOM_TYPES: [&str; 6] = [
    "MANUFACTURE",
    "TRADING",
    "HIRE",
    "POWER",
    "MEETING",
    "RECYCLE",
];

pub(super) fn is_cost_room(room_type: &str) -> bool {
    COST_ROOM_TYPES.contains(&room_type)
}

/// 扫 roomSlots 得到「需要投影心情消耗修正」的房间槽位（槽位名, 房间类型, 成员）。
fn cost_room_slots(state: &mut PlayerState) -> Vec<(String, String, Vec<i64>)> {
    let Some(slot_keys) = state.object_keys(&["building", "roomSlots"]) else {
        return Vec::new();
    };
    let recycle_cost_projection = crate::recycle::mood_cost_projection_enabled(state);
    let mut out = Vec::new();
    for slot_id in slot_keys {
        let room_type = state
            .get_str(&["building", "roomSlots", slot_id.as_str(), "roomId"])
            .unwrap_or_default();
        if !is_cost_room(&room_type)
            || (room_type == "RECYCLE" && !recycle_cost_projection)
        {
            continue;
        }
        let members: Vec<i64> = state
            .get(&["building", "roomSlots", slot_id.as_str(), "charInstIds"])
            .and_then(|value| value.as_array().cloned())
            .map(|ids| {
                ids.iter()
                    .filter_map(|id| id.as_i64())
                    .filter(|id| *id > 0)
                    .collect()
            })
            .unwrap_or_default();
        out.push((slot_id, room_type, members));
    }
    out
}

/// 按已解析好的激活技能写入 `apCost.self`（热路径入口：复用 recompute 的 `active`）。
pub(super) fn allows_long_order_cost(
    state: &mut PlayerState,
    slot: &str,
    room: &str,
    scoped: bool,
) -> bool {
    !scoped || room != "TRADING" || crate::trading::long_order_mood_applies(state, slot)
}

pub(super) fn write_room_ap_cost(
    state: &mut PlayerState,
    slots: &[(String, String, Vec<i64>)],
    active: &HashMap<i64, Vec<ActiveBuff>>,
    package: Option<&Package>,
) -> Result<usize, RuleError> {
    let mut changed = 0;
    let scoped_manufacture = package.filter(|_| crate::building_skills::skill_data_fixes_enabled(state));
    let scoped_trade_mood = crate::trading::long_order_mood_enabled(state);
    let self_cost_elimination_fix = manufacture_self_cost_elimination_fix_enabled(state);
    for (slot_id, room_type, members) in slots {
        let long_cost = allows_long_order_cost(state, slot_id, room_type, scoped_trade_mood);
        let suppress_self_cost = self_cost_elimination_fix
            && room_type == "MANUFACTURE"
            && members
                .iter()
                .filter_map(|inst| active.get(inst))
                .flatten()
                .any(|buff| buff.buff_id.starts_with("manu_cost_all"));
        let formula = scoped_manufacture.filter(|_| room_type == "MANUFACTURE").map(|package| {
            state.get_str(&["building", "rooms", room_type, slot_id, "formulaId"])
                .and_then(|id| crate::room_speed::formula_buff_type(package, &id))
        });
        let mut target: HashMap<i64, i64> = HashMap::new();
        for inst in members.iter().copied() {
            let Some(buffs) = active.get(&inst) else {
                continue;
            };
            let points = if suppress_self_cost {
                0.0
            } else {
                skill_mood_cost(buffs.iter().filter(|buff| {
                    (long_cost || buff_group_key(&buff.buff_id) != "trade_ord_long")
                        && formula.as_ref().is_none_or(|kind| {
                            crate::room_speed::buff_targets_match(&buff.targets, kind.as_deref())
                        })
                }))
            };
            if points != 0.0 {
                target.insert(inst, -points_to_scale(points));
            }
        }
        let existing = state
            .object_keys(&[
                "building",
                "rooms",
                room_type.as_str(),
                slot_id.as_str(),
                "buff",
                "apCost",
                "self",
            ])
            .unwrap_or_default();
        for key in existing {
            let Ok(inst) = key.parse::<i64>() else {
                continue;
            };
            if target.contains_key(&inst) {
                continue;
            }
            changed += write_i64_count(
                state,
                &[
                    "building",
                    "rooms",
                    room_type.as_str(),
                    slot_id.as_str(),
                    "buff",
                    "apCost",
                    "self",
                    key.as_str(),
                ],
                0,
            )?;
        }
        for (inst, value) in target {
            let key = inst.to_string();
            changed += write_i64_count(
                state,
                &[
                    "building",
                    "rooms",
                    room_type.as_str(),
                    slot_id.as_str(),
                    "buff",
                    "apCost",
                    "self",
                    key.as_str(),
                ],
                value,
            )?;
        }
    }
    Ok(changed)
}

/// 独立入口（测试/工具）：自己解析在岗干员的激活技能后重算房间心情消耗修正。
pub fn apply_room_ap_cost_projection(
    state: &mut PlayerState,
    package: &Package,
) -> Result<usize, RuleError> {
    let slots = cost_room_slots(state);
    let mut active: HashMap<i64, Vec<ActiveBuff>> = HashMap::new();
    let highest_per_slot = crate::accrue::building_clock(state).is_some();
    for (_, room_type, members) in slots.iter() {
        for inst in members.iter().copied() {
            if active.contains_key(&inst) {
                continue;
            }
            let key = inst.to_string();
            let Some(char_id) = state.get_str(&["troop", "chars", key.as_str(), "charId"]) else {
                continue;
            };
            let level = state
                .get_i64(&["troop", "chars", key.as_str(), "level"])
                .unwrap_or(1);
            let phase = state
                .get_i64(&["troop", "chars", key.as_str(), "evolvePhase"])
                .unwrap_or(0);
            let ap = read_building_ap(state, &key).unwrap_or(MAX_AP as f64);
            let buffs = active_buffs_with_slot_selection(
                package,
                &char_id,
                level,
                phase,
                room_type,
                ap <= 0.0,
                highest_per_slot,
            );
            active.insert(inst, buffs);
        }
    }
    write_room_ap_cost(state, &slots, &active, Some(package))
}
