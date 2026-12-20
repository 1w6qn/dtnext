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
    let scoped_manufacture = package.filter(|_| crate::building_skills::SKILL_DATA_FIXES.enabled(state));
    let scoped_trade_mood = crate::trading::LONG_ORDER_MOOD.enabled(state);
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
