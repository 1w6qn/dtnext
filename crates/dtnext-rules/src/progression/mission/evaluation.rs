//! 从当前玩家状态回算任务进度。

use dtnext_rules_core::tables::UNIEQUIP_TABLE;
use super::*;

fn char_rarity(pkg: &Package, char_id: &str) -> i64 {
    let Some(rec) = pkg.record(CHARACTER_TABLE, CHARACTER_CONTAINER, char_id) else {
        return 0;
    };
    // 内容包的 Rarity 是整数枚举（TIER_1=0 … TIER_6=5），任务参数用 1 基星级（4/5/6）。
    if let Some(rarity) = rec.i64("Rarity") {
        return rarity + 1;
    }
    let Some(rarity) = rec.str("Rarity") else {
        return 0;
    };
    match rarity.rsplit_once('_') {
        Some((_, digits)) => digits.parse::<i64>().unwrap_or(0),
        None => 0,
    }
}

fn char_profession(pkg: &Package, char_id: &str) -> String {
    let Some(rec) = pkg.record(CHARACTER_TABLE, CHARACTER_CONTAINER, char_id) else {
        return String::new();
    };
    if let Some(value) = rec.i64("Profession") {
        return pkg
            .enum_name(PROFESSION_ENUM, value)
            .unwrap_or("")
            .to_string();
    }
    rec.str("Profession").unwrap_or("").to_string()
}

/// HasChar：Param = [分支, 需要数量, 精英阶段(evolvePhase), 需要等级, 需要星级(-1/0=不限), 职业(ALL=不限)]。
/// 官服档 `sub_15` 为 3/1、`sub_11` 为 2/1，按实际人数计数。
/// `sub_10025` 的 `1,1,1,10,-1,PIONEER` 要求先锋同时满足精一和 10 级。
fn has_char_value(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> i64 {
    if meta.param.len() < 5 {
        return -1;
    }
    let need_phase = int_or(&meta.param[2], 0);
    let need_level = int_or(&meta.param[3], 1);
    let need_rarity = int_or(&meta.param[4], -1);
    let profession = meta
        .param
        .get(5)
        .cloned()
        .unwrap_or_else(|| "ALL".to_string());
    let Some(insts) = state.object_keys(&["troop", "chars"]) else {
        return 0;
    };
    let mut matched = 0;
    for inst in insts {
        let level = state
            .get_i64(&["troop", "chars", inst.as_str(), "level"])
            .unwrap_or(0);
        let phase = state
            .get_i64(&["troop", "chars", inst.as_str(), "evolvePhase"])
            .unwrap_or(0);
        // 精英化后等级归 1；更高阶段已跨过低阶段的等级门槛。
        if phase < need_phase || (phase == need_phase && level < need_level) {
            continue;
        }
        let Some(char_id) = state.get_str(&["troop", "chars", inst.as_str(), "charId"]) else {
            continue;
        };
        // 三星养成返还指定的是三星干员，四/五星不能代替。
        if need_rarity > 0 && char_rarity(pkg, &char_id) != need_rarity {
            continue;
        }
        if profession != "ALL" && char_profession(pkg, &char_id) != profession {
            continue;
        }
        matched += 1;
    }
    matched
}

/// HasEquipment：Param = [变体, 稀有度(^), 装备等级(^), 目标数量]。
///
/// 精二干员（evolvePhase >= 2）身上每个「已解锁 ADVANCED、稀有度命中且等级命中」的模组各计 1；
/// 返回真实命中数（目标位是 Param[3]，官方进度可超额）。
fn has_equipment_value(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> i64 {
    if meta.param.len() < 4 {
        return -1;
    }
    let rarities: Vec<i64> = meta.param[1]
        .split('^')
        .filter_map(|value| value.parse::<i64>().ok())
        .collect();
    let levels: Vec<i64> = meta.param[2]
        .split('^')
        .filter_map(|value| value.parse::<i64>().ok())
        .collect();
    let Some(insts) = state.object_keys(&["troop", "chars"]) else {
        return 0;
    };
    let mut matched = 0;
    for inst in insts {
        let phase = state
            .get_i64(&["troop", "chars", inst.as_str(), "evolvePhase"])
            .unwrap_or(0);
        if phase < 2 {
            continue;
        }
        let Some(char_id) = state.get_str(&["troop", "chars", inst.as_str(), "charId"]) else {
            continue;
        };
        let rarity = char_rarity(pkg, &char_id);
        if !rarities.is_empty() && !rarities.contains(&rarity) {
            continue;
        }
        let Some(equip) = state.get(&["troop", "chars", inst.as_str(), "equip"]) else {
            continue;
        };
        let Some(map) = equip.as_object() else {
            continue;
        };
        for (equip_id, entry) in map {
            if entry.get("locked").and_then(Value::as_i64) != Some(0) {
                continue;
            }
            let Some(def) = pkg.record(UNIEQUIP_TABLE, "EquipDict", equip_id) else {
                continue;
            };
            // INITIAL 是精二默认的干员证章；只有真正解锁的 ADVANCED 模组才计数。
            if def.i64("Type") != Some(1) || def.str("CharId") != Some(char_id.as_str()) {
                continue;
            }
            let level = entry
                .get("level")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            if levels.is_empty() || levels.contains(&level) {
                matched += 1;
            }
        }
    }
    matched
}

/// HasRoom：Param = [变体, 目标房间数, 需要等级, 房间类型]。
/// 官服档 `guide_54` 要求两间 2 级发电站，目标取房间数。
fn has_room_value(state: &mut PlayerState, meta: &MissionDef) -> i64 {
    if meta.param.len() < 4 {
        return -1;
    }
    let need_level = int_or(&meta.param[2], 1);
    let room_type = &meta.param[3];
    let Some(slots) = state.object_keys(&["building", "roomSlots"]) else {
        return 0;
    };
    let mut matched = 0;
    for slot in slots {
        let room_id = state
            .get_str(&["building", "roomSlots", slot.as_str(), "roomId"])
            .unwrap_or_default();
        if room_id != *room_type {
            continue;
        }
        let level = state
            .get_i64(&["building", "roomSlots", slot.as_str(), "level"])
            .unwrap_or(0);
        let slot_state = state
            .get_i64(&["building", "roomSlots", slot.as_str(), "state"])
            .unwrap_or(0);
        if level >= need_level && slot_state == 2 {
            matched += 1;
        }
    }
    matched
}

/// DiyComfort：分支 0 统计达标宿舍数，分支 1 统计全部已建成宿舍的总氛围值。
pub(super) fn diy_comfort_value(state: &mut PlayerState, meta: &MissionDef) -> i64 {
    let branch = param_at(meta, 0);
    if !matches!(branch, "0" | "1") || meta.param.len() < 2 {
        return -1;
    }
    let need = int_or(param_at(meta, 2), 0);
    if branch == "0" && need <= 0 {
        return -1;
    }
    let mut value: i64 = 0;
    for slot in state
        .object_keys(&["building", "roomSlots"])
        .unwrap_or_default()
    {
        if state
            .get_str(&["building", "roomSlots", &slot, "roomId"])
            .as_deref()
            != Some("DORMITORY")
            || state.get_i64(&["building", "roomSlots", &slot, "state"]) != Some(2)
            || state
                .get_i64(&["building", "roomSlots", &slot, "level"])
                .unwrap_or(0)
                < 1
        {
            continue;
        }
        let Some(comfort) = state.get_i64(&["building", "rooms", "DORMITORY", &slot, "comfort"])
        else {
            continue;
        };
        let comfort = comfort.max(0);
        value = value.saturating_add(if branch == "0" {
            i64::from(comfort >= need)
        } else {
            comfort
        });
    }
    value
}

/// 从存档回算模板进度；返回 -1 表示该模板无法状态回算（保持原值）。
pub(super) fn evaluate_value(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> i64 {
    if let Some(value) = act3d0_daily::cumulative(state, meta) {
        return value;
    }
    match meta.template.as_str() {
        "CompleteMainStage" if meta.param.len() >= 3 => {
            let stage_id = &meta.param[1];
            let target = int_or(&meta.param[2], 1).max(1);
            stage_complete_times(state, stage_id).min(target)
        }
        "CompleteStage" if meta.param.len() >= 2 => {
            let branch = param_at(meta, 0);
            let joined = param_at(meta, 1);
            match branch {
                // 分支 0：指定关卡（^ 分隔）三星通关各计 1 —— 用存档 completeTimes 回算。
                "0" => {
                    let target = int_or(param_at(meta, 2), 1).max(1);
                    let mut times = 0;
                    for one in joined.split('^') {
                        if stage_state(state, one) >= 2 {
                            times += stage_complete_times(state, one);
                        }
                    }
                    times.min(target)
                }
                // 分支 2：任意关卡通关状态达到 param[1] 的次数（存档无法区分离散场次，保持原值）。
                // 分支 3/4：演习 / 突袭关节，无法从存档回算。
                _ => -1,
            }
        }
        "CompleteAnyStage" if meta.param.len() >= 3 => {
            let joined = &meta.param[1];
            let mut need_state = int_or(&meta.param[2], 2);
            if need_state > 3 {
                need_state = 3;
            }
            for stage_id in joined.split('^') {
                if stage_state(state, stage_id) >= need_state {
                    return 1;
                }
            }
            0
        }
        "UpgradeChar" | "EvolveChar" if param_at(meta, 0) == "1" => growth_count(state, meta),
        "UpgradeSpecialization" if param_at(meta, 0) == "1" => mastery_attained(state, meta),
        "HasChar" => has_char_value(state, pkg, meta),
        "HasRoom" => has_room_value(state, meta),
        "SetAssistCharList" if param_at(meta, 0) == "1" => {
            crate::social_ops::configured_assist_count(state, pkg).min(target_of(meta))
        }
        "DiyComfort" => diy_comfort_value(state, meta),
        "CharIntimacy" => char_intimacy_value(state, pkg, meta),
        "HasEquipment" => has_equipment_value(state, pkg, meta),
        // 玩家等级（Param[1] 目标等级）：直接读存档等级回算。
        "UpgradePlayer" if meta.param.len() >= 2 => state
            .get_i64(&["status", "level"])
            .unwrap_or(0)
            .max(0)
            .min(int_or(&meta.param[1], 1).max(1)),
        // 势力全员收集：按当前存档已全员收集的势力数回算（真实门槛在 Param[1]）。
        "GainTeamChar" => completed_power_count(state, pkg),
        _ => -1,
    }
}

/// 状态回算：信赖达到 Param[2]% 的干员数（`CharIntimacy`）。
fn char_intimacy_value(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> i64 {
    // Param = [占位, 目标干员数, 信赖百分比阈值]
    if meta.param.len() < 3 {
        return -1;
    }
    let need = int_or(&meta.param[2], 0);
    if need <= 0 {
        return -1;
    }
    let Some(chars) = state.object_rows(&["troop", "chars"]) else {
        return 0;
    };
    let points = chars.map(|(_, row)| crate::progression::favor::whole_points(row.get_f64("favorPoint").unwrap_or(0.0)));
    crate::progression::favor::percent_counts(pkg, points).into_iter()
        .filter(|(percent, _)| *percent >= need)
        .map(|(_, count)| count)
        .sum()
}

/// 人数门槛按名册回算。精英化重置等级，但高阶段已跨过低阶段的等级要求。
fn growth_count(state: &mut PlayerState, meta: &MissionDef) -> i64 {
    let Ok(phase) = param_at(meta, 2).parse::<i64>() else { return -1 };
    let level = if meta.template == "UpgradeChar" {
        let Ok(level) = param_at(meta, 3).parse::<i64>() else { return -1 };
        level
    } else {
        0
    };
    let Some(chars) = state.object_rows(&["troop", "chars"]) else { return 0 };
    chars.filter(|(_, row)| {
        row.get_str("charId").is_some_and(|id| !id.is_empty())
            && (row.get_i64("evolvePhase").unwrap_or(0), row.get_i64("level").unwrap_or(1))
                >= (phase, level)
    }).count() as i64
}

/// 专精等级链可能在训练结束后才解锁，切换职业也不应丢失其他模板上的专精。
fn mastery_attained(state: &mut PlayerState, meta: &MissionDef) -> i64 {
    let Ok(need) = param_at(meta, 1).parse::<i64>() else { return -1 };
    if need <= 0 || saved_value(state, meta) > 0 {
        return -1;
    }
    let reached = |skills: &Value| {
        skills.as_array().is_some_and(|entries| entries.iter().any(|skill| {
            skill.get("specializeLevel").and_then(Value::as_i64).is_some_and(|rank| rank >= need)
        }))
    };
    let Some(mut chars) = state.object_rows(&["troop", "chars"]) else { return 0 };
    i64::from(chars.any(|(_, row)| {
        if row.get_i64("evolvePhase").unwrap_or(0) < 2 {
            return false;
        }
        if let Some(Value::Object(profiles)) = row.get_value("tmpl") {
            if !profiles.is_empty() {
                return profiles.values().any(|profile| profile.get("skills").is_some_and(reached));
            }
        }
        row.get_value("skills").as_ref().is_some_and(reached)
    }))
}
