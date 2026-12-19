//! 从当前玩家状态回算任务进度。

use dtnext_rules_core::character::assist_rarity_limit;
use dtnext_rules_core::mission::{counter_or_stage_progress, diy_comfort_value};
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
        if profession != "ALL" && dtnext_rules_core::character::char_profession(pkg, &char_id).as_deref() != Some(profession.as_str()) {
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

/// 历史存档可能保留空栏、已锁栏或失效实例，任务回算只计实际在岗的不同干员。
fn configured_assist_count(state: &mut PlayerState, package: &Package) -> i64 {
    let Some(Value::Array(entries)) = state.get(&["social", "assistCharList"]) else {
        return 0;
    };
    let unlocked = dtnext_rules_base::meeting_board::unlocked_assist_slots(state)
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
    let points = chars.map(|(_, row)| dtnext_rules_core::favor::whole_points(row.get_f64("favorPoint").unwrap_or(0.0)));
    dtnext_rules_core::favor::percent_counts(pkg, points).into_iter()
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

#[cfg(test)]
mod profession_state_tests {
    use super::*;

    #[test]
    #[ignore = "requires the installed e79 resource package"]
    fn e79_five_level_ten_missions_use_actual_profession_and_phase() {
        let pkg = Package::open_tables(
            std::env::var_os("DTNEXT_MISSION_TEST_PACKAGE").unwrap(),
            &["mission_table", CHARACTER_TABLE],
        ).unwrap();
        let chars = pkg.keys(CHARACTER_TABLE, CHARACTER_CONTAINER).unwrap();
        for (task, profession) in [
            ("sub_21", "PIONEER"), ("sub_24", "TANK"), ("sub_10002", "CASTER"),
            ("sub_10003", "SUPPORT"), ("sub_10004", "SPECIAL"),
        ] {
            let meta = dtnext_rules_core::mission::meta_of(&pkg, task).unwrap();
            assert_eq!(meta.template, "HasChar");
            assert_eq!(meta.param, ["1", "1", "0", "10", "-1", profession]);
            let matched = chars.iter().find(|id| {
                dtnext_rules_core::character::char_profession(&pkg, id).as_deref() == Some(profession)
            }).unwrap();
            let other = chars.iter().find(|id| {
                dtnext_rules_core::character::char_profession(&pkg, id)
                    .is_some_and(|job| job != profession)
            }).unwrap();
            let mut state = PlayerState::default_minimal();
            let path = &["troop", "chars", "1"];
            for (id, phase, level, expected) in [
                (matched, 0, 9, 0), (other, 0, 10, 0), (matched, 0, 10, 1), (matched, 1, 1, 1),
            ] {
                state.set_value(path, serde_json::json!({"charId":id,"evolvePhase":phase,"level":level})).unwrap();
                assert_eq!(evaluate_value(&mut state, &pkg, &meta), expected, "{task}");
            }
            set_node(&mut state, &meta, MISSION_STATE_ACTIVE, 1, 0).unwrap();
            assert!(super::super::refresh_mission(&mut state, &pkg, &meta).unwrap());
            assert_eq!(state_of(&mut state, &meta.ty, &meta.id), MISSION_STATE_ACTIVE);
            assert!(!super::super::refresh_mission(&mut state, &pkg, &meta).unwrap());
        }
    }

    #[test]
    #[ignore = "requires the installed e79 resource package"]
    fn e79_full_sync_reconciles_legacy_mission_progress_without_claiming() {
        let pkg = std::sync::Arc::new(Package::open(
            std::env::var_os("DTNEXT_MISSION_TEST_PACKAGE").unwrap(),

        ).unwrap());
        // Only the observed standard clear is taken from the seq453 shape.
        // Task rows, prerequisites and representative operators below are synthetic.
        let mut state = PlayerState::from_save_str(r#"{
            "dungeon":{"stages":{"main_05-03":{"state":3,"completeTimes":1}}},
            "status":{"gold":17,"diamondShard":19,"diamond":2},
            "inventory":{"2002":23}
        }"#).unwrap();
        let cases = [
            ("main_43", None), ("sub_21", Some("PIONEER")), ("sub_24", Some("TANK")),
            ("sub_10002", Some("CASTER")), ("sub_10003", Some("SUPPORT")),
            ("sub_10004", Some("SPECIAL")),
        ];
        let chars = pkg.keys(CHARACTER_TABLE, CHARACTER_CONTAINER).unwrap();
        let mut metas = Vec::new();
        for (idx, (task, job)) in cases.iter().enumerate() {
            let meta = meta_of(&pkg, task).unwrap();
            if let Some(dep) = dtnext_rules_core::mission::group_dependency(&pkg, &meta.mission_group) {
                state.set_i64(&["mission","missionGroups",dep], 1).unwrap();
            }
            for id in &meta.pre_mission_ids {
                let pre = meta_of(&pkg, id).unwrap();
                set_node(&mut state, &pre, MISSION_STATE_CLAIMED, target_of(&pre), target_of(&pre)).unwrap();
            }
            if let Some(job) = job {
                let id = chars.iter().find(|id| {
                    dtnext_rules_core::character::char_profession(&pkg, id).as_deref() == Some(*job)
                }).unwrap();
                state.set_value(&["troop","chars",&(idx+1).to_string()],
                    serde_json::json!({"charId":id,"level":10,"evolvePhase":0})).unwrap();
            }
            set_node(&mut state, &meta, MISSION_STATE_ACTIVE, 1, 0).unwrap();
            assert!(conditions_met(&mut state, &pkg, &meta), "{task}");
            metas.push(meta);
        }
        for meta in &metas { assert_eq!(first_progress(&mut state, meta), Some((1, 0))); }
        let wallet_and_battle = [
            &["status","gold"][..], &["status","diamondShard"][..], &["status","diamond"][..],
            &["inventory"][..], &["dungeon","stages"][..],
        ];
        let before = wallet_and_battle.map(|p| state.get(p));
        let mut cache = crate::sync_refresh::SyncCache::default();
        for now in [1_797_625_300, 1_797_625_301] {
            crate::sync_refresh::refresh_sync(&mut state, &pkg, now, &mut cache).unwrap();
            for meta in &metas {
                assert_eq!(first_progress(&mut state, meta), Some((1, 1)), "{}", meta.id);
                assert_eq!(state_of(&mut state, &meta.ty, &meta.id), MISSION_STATE_ACTIVE);
            }
            assert_eq!(wallet_and_battle.map(|p| state.get(p)), before);
        }
    }
}