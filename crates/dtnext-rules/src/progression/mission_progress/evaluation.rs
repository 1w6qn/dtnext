use dtnext_rules_core::some_or;
use dtnext_rules_core::character::assist_rarity_limit;
use dtnext_rules_core::mission::{counter_or_stage_progress, diy_comfort_value};
use dtnext_rules_core::tables::UNIEQUIP_TABLE;
use super::*;

fn char_rarity(pkg: &Package, char_id: &str) -> i64 {
    let rec = some_or!(pkg.record(CHARACTER_TABLE, CHARACTER_CONTAINER, char_id), return 0);
    // 内容包的 Rarity 是整数枚举（TIER_1=0 … TIER_6=5），任务参数用 1 基星级（4/5/6）。
    if let Some(rarity) = rec.i64("Rarity") {
        return rarity + 1;
    }
    let rarity = some_or!(rec.str("Rarity"), return 0);
    match rarity.rsplit_once('_') {
        Some((_, digits)) => digits.parse::<i64>().unwrap_or(0),
        None => 0,
    }
}

fn has_char_value(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> i64 {
    if meta.param.len() < 5 {
        return -1;
    }
    let need_phase = int_or(&meta.param[2], 0);
    let need_level = int_or(&meta.param[3], 1);
    let need_rarity = int_or(&meta.param[4], -1);
    let profession = meta.param.get(5).map_or("ALL", String::as_str);
    let Some(chars) = state.object_rows(&["troop", "chars"]) else { return 0 };
    chars.filter(|(_, row)| {
        let level = row.get_i64("level").unwrap_or_default();
        let phase = row.get_i64("evolvePhase").unwrap_or_default();
        // 精英化后等级归 1；更高阶段已跨过低阶段的等级门槛。
        if (phase, level) < (need_phase, need_level) {
            return false;
        }
        let Some(id) = row.get_str("charId") else { return false };
        // 三星养成返还指定的是三星干员，四/五星不能代替。
        (need_rarity <= 0 || char_rarity(pkg, &id) == need_rarity)
            && (profession == "ALL" || dtnext_rules_core::character::char_profession(pkg, &id).as_deref() == Some(profession))
    }).count() as i64
}

// HasEquipment 按符合条件的模组数计，同一干员可贡献多次。
fn has_equipment_value(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> i64 {
    if meta.param.len() < 4 {
        return -1;
    }
    let numbers = |param: &str| param.split('^').filter_map(|value| value.parse().ok()).collect::<Vec<i64>>();
    let rarities = numbers(&meta.param[1]);
    let levels = numbers(&meta.param[2]);
    let chars = some_or!(state.object_rows(&["troop", "chars"]), return 0);
    let mut matched = 0;
    for (_, row) in chars {
        if row.get_i64("evolvePhase").unwrap_or_default() < 2 {
            continue;
        }
        let char_id = some_or!(row.get_str("charId"), continue);
        let rarity = char_rarity(pkg, &char_id);
        if !rarities.is_empty() && !rarities.contains(&rarity) {
            continue;
        }
        let equip = some_or!(row.get_value("equip"), continue);
        for (equip_id, entry) in equip.object_entries() {
            if entry.field_i64("locked") != Some(0) {
                continue;
            }
            let def = some_or!(pkg.record(UNIEQUIP_TABLE, "EquipDict", equip_id), continue);
            // INITIAL 是精二默认的干员证章；只有真正解锁的 ADVANCED 模组才计数。
            if def.i64("Type") != Some(1) || def.str("CharId") != Some(char_id.as_ref()) {
                continue;
            }
            let level = entry["level"].i64_or_zero();
            if levels.is_empty() || levels.contains(&level) {
                matched += 1;
            }
        }
    }
    matched
}

fn has_room_value(state: &mut PlayerState, meta: &MissionDef) -> i64 {
    if meta.param.len() < 4 {
        return -1;
    }
    let need_level = int_or(&meta.param[2], 1);
    let room_type = &meta.param[3];
    let Some(slots) = state.object_rows(&["building", "roomSlots"]) else { return 0 };
    slots.filter(|(_, room)| {
        room.get_str("roomId").as_deref().unwrap_or_default() == room_type.as_str()
            && room.get_i64("level").unwrap_or_default() >= need_level
            && room.get_i64("state") == Some(2)
    }).count() as i64
}

/// 历史存档可能保留空栏、已锁栏或失效实例，任务回算只计实际在岗的不同干员。
fn configured_assist_count(state: &mut PlayerState, package: &Package) -> i64 {
    let Some(Value::Array(entries)) = state.get(&["social", "assistCharList"]) else {
        return 0;
    };
    let unlocked = dtnext_rules_base::meeting_board::completed_friend_assist_slots(state)
        .min(assist_rarity_limit(Some(package)).len());
    entries.iter().take(unlocked)
        .filter_map(|entry| entry["charInstId"].as_i64())
        .filter(|id| state.contains(&["troop", "chars", &id.to_string(), "charId"]))
        .collect::<HashSet<_>>().len() as i64
}

/// 从存档回算模板进度；返回 -1 表示该模板无法状态回算（保持原值）。
pub(crate) fn evaluate_value(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> i64 {
    if let Some(value) = counter_or_stage_progress(state, meta) {
        return value;
    }
    match meta.template.as_str() {
        "UpgradeChar" | "EvolveChar" if param_at(meta, 0) == "1" => growth_count(state, meta),
        "UpgradeSpecialization" if param_at(meta, 0) == "1" => mastery_attained(state, meta),
        "HasChar" => has_char_value(state, pkg, meta),
        "HasRoom" => has_room_value(state, meta),
        "SetAssistCharList" if param_at(meta, 0) == "1" => {
            configured_assist_count(state, pkg).min(target_of(meta))
        }
        "DiyComfort" => diy_comfort_value(state, meta),
        "CharIntimacy" => char_intimacy_value(state, pkg, meta),
        "HasEquipment" => has_equipment_value(state, pkg, meta),
        "UpgradePlayer" if meta.param.len() >= 2 => state.get_i64_or_zero(&["status", "level"])
            .max(0)
            .min(int_or(&meta.param[1], 1).max(1)),
        "GainTeamChar" => completed_power_count(state, pkg),
        _ => -1,
    }
}

fn char_intimacy_value(state: &mut PlayerState, pkg: &Package, meta: &MissionDef) -> i64 {
    if meta.param.len() < 3 {
        return -1;
    }
    let need = int_or(&meta.param[2], 0);
    if need <= 0 {
        return -1;
    }
    let Ok(curve) = dtnext_rules_core::favor::FavorCurve::from_package(pkg) else { return -1 };
    let chars = some_or!(state.object_rows(&["troop", "chars"]), return 0);
    let points = chars.map(|(_, row)| dtnext_rules_core::favor::whole_points(row.get_f64("favorPoint").unwrap_or(0.0)));
    curve.percent_counts(points).into_iter()
        .filter(|(percent, _)| *percent >= need)
        .map(|(_, count)| count)
        .sum()
}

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
            skill.field_i64("specializeLevel").is_some_and(|rank| rank >= need)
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
