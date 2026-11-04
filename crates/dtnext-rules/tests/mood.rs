//! 心情档位引擎（changeScale）：真实存档对拍 + 合成用例 + 描述解析单测。
use std::collections::HashMap;

use dtnext_data::Package;
use dtnext_rules::{
    apply_room_ap_cost_projection, assign_char, headcount_relief, normalize_room_type,
    parse_control_dorm_points,
    parse_mood_cost_points, parse_mood_eliminate, parse_room_wide_relief_points, points_to_scale,
    recompute_char_scales, MAX_AP,
};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

const REAL_SAVE: &str = "D:/develop/DoctorateTs/data/user/databases/1.json";
const PKG_HASH: &str =
    "7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793";

fn open_pkg() -> Option<Package> {
    Package::open(&format!("../../data/pkg/{PKG_HASH}")).ok()
}

fn scales(state: &mut PlayerState) -> HashMap<i64, i64> {
    let mut out = HashMap::new();
    let Some(chars) = state.get(&["building", "chars"]) else {
        return out;
    };
    let keys: Vec<String> = chars
        .as_object()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    for key in keys {
        if let Ok(inst) = key.parse::<i64>() {
            if let Some(value) = state.get_i64(&["building", "chars", &key, "changeScale"]) {
                out.insert(inst, value);
            }
        }
    }
    out
}

#[test]
fn real_save_scales_are_reproduced_exactly() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Ok(raw) = std::fs::read_to_string(REAL_SAVE) else {
        eprintln!("skip: real save not found");
        return;
    };
    let mut state = PlayerState::from_save_str(&raw).expect("import real save");
    let before = scales(&mut state);
    let outcome = recompute_char_scales(&mut state, Some(&package)).expect("recompute");
    assert_eq!(outcome.considered, 312, "真实存档 building.chars 条目数");
    assert_eq!(
        outcome.changed, 0,
        "43 名在岗干员的官方档位应被逐值复现（宿舍 405 / 制造 -55,-80 / 贸易 -55,-30 / 发电 -65,-13）"
    );
    assert_eq!(before, scales(&mut state));
}

#[test]
fn no_package_skips_recompute() {
    let raw = r#"{
        "status": {"nickName": "Doctor", "level": 1},
        "building": {
            "chars": {"1": {"charId": "char_002_amiya", "ap": 8640000, "changeScale": 123}},
            "roomSlots": {"slot_1": {"level": 1, "roomId": "MANUFACTURE", "charInstIds": [1]}},
            "rooms": {}
        }
    }"#;
    let mut state = PlayerState::from_save_str(raw).expect("import");
    let outcome = recompute_char_scales(&mut state, None).expect("recompute");
    assert_eq!(outcome.considered, 0);
    assert_eq!(
        state.get_i64(&["building", "chars", "1", "changeScale"]),
        Some(123),
        "没有内容包时不得用基础值覆盖技能修正"
    );
}

#[test]
fn stationed_and_unstationed_scales_follow_room_type() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    // 制造站 3 人（均无心情消耗标签）：-65 + 10 = -55；未进驻干员保持 0。
    let raw = r#"{
        "status": {"nickName": "Doctor", "level": 1},
        "troop": {"chars": {
            "1": {"charId": "char_4106_bryota", "level": 1, "evolvePhase": 0},
            "2": {"charId": "char_402_tuye", "level": 1, "evolvePhase": 0},
            "3": {"charId": "char_002_amiya", "level": 1, "evolvePhase": 0},
            "4": {"charId": "char_003_kalts", "level": 1, "evolvePhase": 0}
        }},
        "building": {
            "chars": {
                "1": {"charId": "char_4106_bryota", "ap": 4320000, "changeScale": 0},
                "2": {"charId": "char_402_tuye", "ap": 4320000, "changeScale": 0},
                "3": {"charId": "char_002_amiya", "ap": 4320000, "changeScale": 0},
                "4": {"charId": "char_003_kalts", "ap": 4320000, "changeScale": 777}
            },
            "roomSlots": {
                "slot_1": {"level": 3, "roomId": "MANUFACTURE", "charInstIds": [1, 2, 3]}
            },
            "rooms": {}
        }
    }"#;
    let mut state = PlayerState::from_save_str(raw).expect("import");
    let outcome = recompute_char_scales(&mut state, Some(&package)).expect("recompute");
    assert_eq!(outcome.considered, 4);
    assert_eq!(outcome.changed, 4);
    assert_eq!(
        state.get_i64(&["building", "chars", "1", "changeScale"]),
        Some(-55)
    );
    assert_eq!(
        state.get_i64(&["building", "chars", "2", "changeScale"]),
        Some(-55)
    );
    assert_eq!(
        state.get_i64(&["building", "chars", "3", "changeScale"]),
        Some(-55)
    );
    // 未进驻干员：0（旧存档里的脏值被清成 0）。
    assert_eq!(
        state.get_i64(&["building", "chars", "4", "changeScale"]),
        Some(0)
    );
}

#[test]
fn dorm_scale_uses_level_comfort_and_control_bonus() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let raw = r#"{
        "status": {"nickName": "Doctor", "level": 1},
        "troop": {"chars": {
            "1": {"charId": "char_174_slbell", "level": 1, "evolvePhase": 0},
            "2": {"charId": "char_1020_reed2", "level": 1, "evolvePhase": 2}
        }},
        "building": {
            "chars": {
                "1": {"charId": "char_174_slbell", "ap": 100, "changeScale": 0},
                "2": {"charId": "char_1020_reed2", "ap": 8640000, "changeScale": 0}
            },
            "roomSlots": {
                "slot_28": {"level": 5, "roomId": "DORMITORY", "charInstIds": [1, -1, -1, -1, -1]},
                "slot_34": {"level": 5, "roomId": "CONTROL", "charInstIds": [2, -1, -1, -1, -1]}
            },
            "rooms": {"DORMITORY": {"slot_28": {"comfort": 5000}}}
        }
    }"#;
    let mut state = PlayerState::from_save_str(raw).expect("import");
    recompute_char_scales(&mut state, Some(&package)).expect("recompute");
    // 宿舍基础 1.5 + 0.1×5 + 5000×0.0004 = 4.0 点/时 = 400；控制中枢 control_dorm_rec +0.05；
    // char_174_slbell 的 dorm_rec_single&oneself 自身恢复 +0.25 点/时（self 作用域）→ 430。
    assert_eq!(
        state.get_i64(&["building", "chars", "1", "changeScale"]),
        Some(430)
    );
    // 线格式投影：all = 房间级技能(0) + 中枢全局(0.05) = 5；单体恢复值来自 single 作用域（0.5 点/时 = 50），
    // 但目标排除施放者后没有其它成员 ⇒ target 为 null。
    assert_eq!(
        state.get_i64(&["building", "rooms", "DORMITORY", "slot_28", "buff", "apCost", "all"]),
        Some(5)
    );
    assert_eq!(
        state.get_i64(&["building", "rooms", "DORMITORY", "slot_28", "buff", "apCost", "single", "value"]),
        Some(50)
    );
    assert_eq!(
        state.get(&["building", "rooms", "DORMITORY", "slot_28", "buff", "apCost", "single", "target"]),
        Some(serde_json::Value::Null)
    );
    // 控制中枢：基础 0（中枢恢复类技能尚未实现）。
    assert_eq!(
        state.get_i64(&["building", "chars", "2", "changeScale"]),
        Some(0)
    );
}

#[test]
fn dispersed_char_loses_skill_mood_cost() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    // char_446_aroma 在制造站有「心情每小时消耗 +0.25」→ -55 - 25 = -80；ap=0 失效 → -55。
    let raw = r#"{
        "status": {"nickName": "Doctor", "level": 1},
        "troop": {"chars": {
            "1": {"charId": "char_446_aroma", "level": 1, "evolvePhase": 0},
            "2": {"charId": "char_4106_bryota", "level": 1, "evolvePhase": 0},
            "3": {"charId": "char_4054_malist", "level": 1, "evolvePhase": 0}
        }},
        "building": {
            "chars": {
                "1": {"charId": "char_446_aroma", "ap": 4320000, "changeScale": 0},
                "2": {"charId": "char_4106_bryota", "ap": 4320000, "changeScale": 0},
                "3": {"charId": "char_4054_malist", "ap": 4320000, "changeScale": 0}
            },
            "roomSlots": {
                "slot_1": {"level": 3, "roomId": "MANUFACTURE", "charInstIds": [1, 2, 3]}
            },
            "rooms": {}
        }
    }"#;
    let mut state = PlayerState::from_save_str(raw).expect("import");
    recompute_char_scales(&mut state, Some(&package)).expect("recompute");
    assert_eq!(
        state.get_i64(&["building", "chars", "1", "changeScale"]),
        Some(-80),
        "消耗 +0.25 点/时 → -25"
    );
    // 同房间其余干员只吃头数减免。
    assert_eq!(
        state.get_i64(&["building", "chars", "2", "changeScale"]),
        Some(-55)
    );
    // 涣散（ap=0）时技能失效。
    state.set_i64(&["building", "chars", "1", "ap"], 0).unwrap();
    recompute_char_scales(&mut state, Some(&package)).expect("recompute again");
    assert_eq!(
        state.get_i64(&["building", "chars", "1", "changeScale"]),
        Some(-55)
    );
}

#[test]
fn description_parsers_match_real_buff_text() {
    assert_eq!(
        parse_mood_cost_points("进驻制造站时，<@cc.kw>贵金属</>类配方的生产力<@cc.vup>+25%</>，心情每小时消耗<@cc.vdown>+0.25</>"),
        Some(0.25)
    );
    assert_eq!(
        parse_mood_cost_points("进驻贸易站时，订单获取效率<@cc.vup>+30%</>，心情每小时消耗<@cc.vup>-0.25</>"),
        Some(-0.25)
    );
    assert_eq!(
        parse_mood_cost_points("进驻发电站时，心情每小时消耗<@cc.vup>-0.52</>"),
        Some(-0.52)
    );
    assert_eq!(parse_mood_cost_points("进驻制造站时，生产力<@cc.vup>+25%</>"), None);
    assert_eq!(
        parse_room_wide_relief_points("进驻制造站时，所有干员心情每小时消耗<@cc.vup>-0.1</>"),
        Some(0.1)
    );
    assert_eq!(
        parse_control_dorm_points(
            "进驻控制中枢时，所有宿舍内所有干员的心情每小时恢复<@cc.vup>+0.05</>（同种效果取最高）"
        ),
        Some(0.05)
    );
    assert!(parse_mood_eliminate("进驻控制中枢时，消除自身心情消耗"));
    assert_eq!(headcount_relief(1), 0);
    assert_eq!(headcount_relief(2), 5);
    assert_eq!(headcount_relief(3), 10);
    assert_eq!(points_to_scale(4.05), 405);
    assert_eq!(normalize_room_type("4"), "MANUFACTURE");
    assert_eq!(normalize_room_type(" manufacture "), "MANUFACTURE");
}

#[test]
fn dorm_skill_scopes_distribute_recovery() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    // 宿舍 5 人：amiya(all +0.15)、hibisc(single +0.55)、kroos(self +0.7)、
    // beagle(single&oneself +0.2/+0.4)、coldst(shared +0.8)；中枢 reed2 提供 control_dorm_rec +0.05。
    let raw = r#"{
        "status": {"nickName": "Doctor", "level": 1},
        "troop": {"chars": {
            "1": {"charId": "char_002_amiya", "level": 1, "evolvePhase": 2},
            "2": {"charId": "char_120_hibisc", "level": 1, "evolvePhase": 0},
            "3": {"charId": "char_124_kroos", "level": 1, "evolvePhase": 1},
            "4": {"charId": "char_122_beagle", "level": 1, "evolvePhase": 1},
            "5": {"charId": "char_4104_coldst", "level": 1, "evolvePhase": 2},
            "9": {"charId": "char_1020_reed2", "level": 1, "evolvePhase": 2}
        }},
        "building": {
            "chars": {
                "1": {"charId": "char_002_amiya", "ap": 8640000, "changeScale": 0},
                "2": {"charId": "char_120_hibisc", "ap": 5000000, "changeScale": 0},
                "3": {"charId": "char_124_kroos", "ap": 6000000, "changeScale": 0},
                "4": {"charId": "char_122_beagle", "ap": 7000000, "changeScale": 0},
                "5": {"charId": "char_4104_coldst", "ap": 5000000, "changeScale": 0},
                "9": {"charId": "char_1020_reed2", "ap": 8640000, "changeScale": 0}
            },
            "roomSlots": {
                "slot_28": {"level": 5, "roomId": "DORMITORY", "charInstIds": [1, 2, 3, 4, 5]},
                "slot_34": {"level": 5, "roomId": "CONTROL", "charInstIds": [9, -1, -1, -1, -1]}
            },
            "rooms": {"DORMITORY": {"slot_28": {"comfort": 5000}}}
        }
    }"#;
    let mut state = PlayerState::from_save_str(raw).expect("import");
    recompute_char_scales(&mut state, Some(&package)).expect("recompute");
    let scale = |state: &mut PlayerState, inst: &str| {
        state
            .get_i64(&["building", "chars", inst, "changeScale"])
            .unwrap_or_default()
    };
    // 基础 405；all +15 全员；self 只给持有者；single 给最低心情的非持有者（inst 5，5.0M）；
    // shared 0.8 均分给 4 名心情未满成员（各 +0.2）。
    assert_eq!(scale(&mut state, "1"), 405 + 15, "满心情：不含均分");
    assert_eq!(scale(&mut state, "2"), 405 + 15 + 20, "single 持有者不吃单体");
    assert_eq!(scale(&mut state, "3"), 405 + 15 + 70 + 20, "self +0.7");
    assert_eq!(scale(&mut state, "4"), 405 + 15 + 40 + 20, "single&oneself 的自身部分");
    assert_eq!(scale(&mut state, "5"), 405 + 15 + 75 + 20, "单体目标：+0.55 与 +0.2 不同组求和");
    // 投影：all = 0.15 + 0.05；single target = inst 5、value = 75。
    let base = ["building", "rooms", "DORMITORY", "slot_28", "buff", "apCost"];
    assert_eq!(state.get_i64(&[base[0], base[1], base[2], base[3], base[4], base[5], "all"]), Some(20));
    assert_eq!(
        state.get(&[base[0], base[1], base[2], base[3], base[4], base[5], "single", "target"]),
        Some(serde_json::Value::String("5".to_string()))
    );
    assert_eq!(
        state.get_i64(&[base[0], base[1], base[2], base[3], base[4], base[5], "single", "value"]),
        Some(75)
    );
}

#[test]
fn dorm_scope_classification_matches_official_buff_ids() {
    use dtnext_rules::{classify_dorm_scope, parse_vup_values, split_dorm_buffs, DormScope};
    assert_eq!(classify_dorm_scope("dorm_rec_all[010]"), DormScope::All);
    assert_eq!(classify_dorm_scope("dorm_rec_all&single[000]"), DormScope::Shared);
    assert_eq!(classify_dorm_scope("dorm_rec_single[010]"), DormScope::Single);
    assert_eq!(classify_dorm_scope("dorm_rec_single_power[100]"), DormScope::Single);
    assert_eq!(classify_dorm_scope("dorm_rec_oneself[000]"), DormScope::SelfOnly);
    // 前缀命中 single 但名字里带 oneself：双数值按「首个=单体、次个=自身」拆分。
    let buff = dtnext_rules::ActiveBuff {
        buff_id: "dorm_rec_single&oneself[000]".to_string(),
        description: "进驻宿舍时，使该宿舍内除自身以外心情未满的某个干员每小时恢复<@cc.vup>+0.2</>（同种效果取最高）；同时自身心情每小时恢复<@cc.vup>+0.4</>".to_string(),
        room_type: Some(16),
        cond_level: 1,
        cond_phase: 0,
        targets: Vec::new(),
    };
    let split = split_dorm_buffs(std::slice::from_ref(&buff));
    assert_eq!(split.single.len(), 1);
    assert_eq!(split.single[0].value, 0.2);
    assert_eq!(split.self_only.len(), 1);
    assert_eq!(split.self_only[0].value, 0.4);
    assert_eq!(parse_vup_values(&buff.description), vec![0.2, 0.4]);
    // 资源点行（含 <$cc.bd_> 且无「恢复」）不算恢复技能。
    let point = dtnext_rules::ActiveBuff {
        buff_id: "dorm_bd_num[000]".to_string(),
        description: "进驻宿舍时，该宿舍内每有<@cc.vup>1</>名干员，<$cc.bd_B><@cc.rem>无声共鸣</></><@cc.vup>+1</>".to_string(),
        room_type: Some(16),
        cond_level: 0,
        cond_phase: 0,
        targets: Vec::new(),
    };
    let split = split_dorm_buffs(std::slice::from_ref(&point));
    assert!(split.all.is_empty() && split.single.is_empty());
}

#[test]
fn dorm_projection_rewrites_to_official_values() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Ok(raw) = std::fs::read_to_string(REAL_SAVE) else {
        eprintln!("skip: real save not found");
        return;
    };
    let mut state = PlayerState::from_save_str(&raw).expect("import real save");
    let path_all = ["building", "rooms", "DORMITORY", "slot_9", "buff", "apCost", "all"];
    let path_value = ["building", "rooms", "DORMITORY", "slot_9", "buff", "apCost", "single", "value"];
    let path_target = ["building", "rooms", "DORMITORY", "slot_9", "buff", "apCost", "single", "target"];
    // 先把投影改成脏值，重算后应回到官方值（真实存档：all=5、single.value=0、target=null）。
    state.set_i64(&path_all, 999).expect("dirty all");
    state.set_i64(&path_value, 123).expect("dirty value");
    recompute_char_scales(&mut state, Some(&package)).expect("recompute");
    assert_eq!(state.get_i64(&path_all), Some(5));
    assert_eq!(state.get_i64(&path_value), Some(0));
    assert_eq!(state.get(&path_target), Some(serde_json::Value::Null));
    // 四个宿舍都应与官方存档一致。
    for slot in ["slot_28", "slot_20", "slot_9", "slot_3"] {
        assert_eq!(
            state.get_i64(&["building", "rooms", "DORMITORY", slot, "buff", "apCost", "all"]),
            Some(5),
            "宿舍 {slot} 的 all 应等于中枢 control_dorm_rec +0.05"
        );
    }
}

fn control_buff_i64(state: &mut PlayerState, path: &[&str]) -> Option<i64> {
    state.get_i64(path)
}

#[test]
fn control_projection_matches_official_save() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Ok(raw) = std::fs::read_to_string(REAL_SAVE) else {
        eprintln!("skip: real save not found");
        return;
    };
    let mut state = PlayerState::from_save_str(&raw).expect("import real save");
    let base = ["building", "rooms", "CONTROL", "slot_34", "buff"];
    // 先把投影改成脏值，重算后应回到官方值。
    state.set_i64(&[base[0], base[1], base[2], base[3], base[4], "global", "apCost"], 1).unwrap();
    recompute_char_scales(&mut state, Some(&package)).expect("recompute");
    // 3 名 control_mp_cost&faction[900] 持有者 × 中枢内 5 名异格 × 0.05 = 0.25 点/时 → global 25；
    // 逐干员 apCost 为各持有者叠加：3 × 0.25 = 0.75 → 75。
    assert_eq!(
        control_buff_i64(&mut state, &[base[0], base[1], base[2], base[3], base[4], "global", "apCost"]),
        Some(25)
    );
    for inst in ["128", "170", "190", "278", "307"] {
        assert_eq!(
            control_buff_i64(&mut state, &[base[0], base[1], base[2], base[3], base[4], "apCost", inst]),
            Some(75),
            "逐干员 apCost[{inst}] 应为 75"
        );
    }
    // 其他设施（control_mp_expand_double 的 +0.1，中枢无魔王 → 不额外 +0.1）→ 10。
    for room in ["manufacture", "trading", "meeting", "hire", "power"] {
        assert_eq!(
            control_buff_i64(&mut state, &[base[0], base[1], base[2], base[3], base[4], room, "apCost"]),
            Some(10),
            "{room} 的 apCost 应为 10"
        );
    }
    // 宿舍全局 control_dorm_rec +0.05 → 5。
    assert_eq!(
        control_buff_i64(&mut state, &[base[0], base[1], base[2], base[3], base[4], "dormitory", "recover"]),
        Some(5)
    );
    // 生产系数：真实存档中枢成员没有 control_prod/tra/meeting/train 技能 → 全 0；
    // 先把投影改成脏值，重算后应回到 0。
    let speeds = [
        ("manufacture", "speed"),
        ("trading", "speed"),
        ("meeting", "speedUp"),
        ("training", "speed"),
    ];
    for (room, field) in speeds {
        state
            .set_value(
                &[base[0], base[1], base[2], base[3], base[4], room, field],
                serde_json::Value::from(0.5),
            )
            .unwrap();
    }
    recompute_char_scales(&mut state, Some(&package)).expect("recompute after dirty speeds");
    for (room, field) in speeds {
        let value = state
            .get(&[base[0], base[1], base[2], base[3], base[4], room, field])
            .and_then(|stored| stored.as_f64())
            .unwrap_or(-1.0);
        assert!(value.abs() < 1e-9, "{room}.{field} 应重算回 0，实际 {value}");
    }
}

#[test]
fn control_projection_counts_factions_and_mowang_bonus() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    // 中枢 3 人：陈与星熊（龙门近卫局 lgd，各 +0.05 → 合计 0.1）+ wisdel（其他设施 +0.1）。
    let raw = r#"{
        "status": {"nickName": "Doctor", "level": 1},
        "troop": {"chars": {
            "1": {"charId": "char_010_chen", "level": 1, "evolvePhase": 0},
            "2": {"charId": "char_136_hsguma", "level": 1, "evolvePhase": 0},
            "3": {"charId": "char_1035_wisdel", "level": 1, "evolvePhase": 2}
        }},
        "building": {
            "chars": {
                "1": {"charId": "char_010_chen", "ap": 8640000, "changeScale": 0},
                "2": {"charId": "char_136_hsguma", "ap": 8640000, "changeScale": 0},
                "3": {"charId": "char_1035_wisdel", "ap": 8640000, "changeScale": 0}
            },
            "roomSlots": {
                "slot_34": {"level": 5, "roomId": "CONTROL", "charInstIds": [1, 2, 3, -1, -1]}
            },
            "rooms": {}
        }
    }"#;
    let mut state = PlayerState::from_save_str(raw).expect("import");
    recompute_char_scales(&mut state, Some(&package)).expect("recompute");
    let base = ["building", "rooms", "CONTROL", "slot_34", "buff"];
    // 陈的 control_mp_cost&faction[000]（龙门近卫局）：中枢内 2 名 lgd → 0.05 × 2 = 0.1 → global 10；
    // 星熊没有该技能（只有陈持有 faction[000]），不叠加 → 逐干员 apCost 也是 10。
    assert_eq!(
        control_buff_i64(&mut state, &[base[0], base[1], base[2], base[3], base[4], "global", "apCost"]),
        Some(10)
    );
    assert_eq!(
        control_buff_i64(&mut state, &[base[0], base[1], base[2], base[3], base[4], "apCost", "1"]),
        Some(10)
    );
    // wisdel 的 control_mp_expand_double：+0.1；中枢无魔王 → 不额外加成。
    assert_eq!(
        control_buff_i64(&mut state, &[base[0], base[1], base[2], base[3], base[4], "manufacture", "apCost"]),
        Some(10)
    );
}

/// 构造合成存档：room_slots = (slotId, roomId, level, members)，meta = (inst, charId, level, evolvePhase)。
fn synthetic_save(
    room_slots: &[(&str, &str, i64, Vec<i64>)],
    meta: &[(i64, &str, i64, i64)],
) -> String {
    let mut troop = serde_json::Map::new();
    let mut bchars = serde_json::Map::new();
    for (inst, char_id, level, phase) in meta {
        troop.insert(
            inst.to_string(),
            serde_json::json!({"charId": char_id, "level": level, "evolvePhase": phase}),
        );
        bchars.insert(
            inst.to_string(),
            serde_json::json!({"charId": char_id, "ap": 8640000, "changeScale": 0}),
        );
    }
    let mut slots = serde_json::Map::new();
    for (slot_id, room_id, level, members) in room_slots {
        slots.insert(
            slot_id.to_string(),
            serde_json::json!({"roomId": room_id, "level": level, "charInstIds": members}),
        );
    }
    serde_json::json!({
        "status": {"nickName": "Doctor", "level": 1},
        "troop": {"chars": troop},
        "building": {"chars": bchars, "roomSlots": slots, "rooms": {}}
    })
    .to_string()
}

/// 与 `synthetic_save` 相同，但允许指定每名干员的心情（测试「心情低于 N」类技能）。
fn synthetic_save_aps(
    room_slots: &[(&str, &str, i64, Vec<i64>)],
    meta: &[(i64, &str, i64, i64, i64)],
) -> String {
    let mut troop = serde_json::Map::new();
    let mut bchars = serde_json::Map::new();
    for (inst, char_id, level, phase, ap) in meta {
        troop.insert(
            inst.to_string(),
            serde_json::json!({"charId": char_id, "level": level, "evolvePhase": phase}),
        );
        bchars.insert(
            inst.to_string(),
            serde_json::json!({"charId": char_id, "ap": ap, "changeScale": 0}),
        );
    }
    let mut slots = serde_json::Map::new();
    for (slot_id, room_id, level, members) in room_slots {
        slots.insert(
            slot_id.to_string(),
            serde_json::json!({"roomId": room_id, "level": level, "charInstIds": members}),
        );
    }
    serde_json::json!({
        "status": {"nickName": "Doctor", "level": 1},
        "troop": {"chars": troop},
        "building": {"chars": bchars, "roomSlots": slots, "rooms": {}}
    })
    .to_string()
}

fn control_speed(state: &mut PlayerState, room: &str, field: &str) -> Option<f64> {
    state
        .get(&["building", "rooms", "CONTROL", "slot_34", "buff", room, field])
        .and_then(|value| value.as_f64())
}

#[test]
fn control_projection_production_coefficients_from_unconditional_skills() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    // kalts 所有制造站 +2%（cond 1/2）、amiya 所有贸易站 +7%、lmlee 会客 +25%（1/2）、
    // ascln 训练 +5%（1/0）与贸易 +7%（1/2，同组取最高不叠加）。
    let raw = synthetic_save(
        &[("slot_34", "CONTROL", 5, vec![1, 2, 3, 4])],
        &[
            (1, "char_003_kalts", 90, 2),
            (2, "char_002_amiya", 90, 2),
            (3, "char_322_lmlee", 90, 2),
            (4, "char_4132_ascln", 90, 2),
        ],
    );
    let mut state = PlayerState::from_save_str(&raw).expect("import");
    recompute_char_scales(&mut state, Some(&package)).expect("recompute");
    let manufacture = control_speed(&mut state, "manufacture", "speed").unwrap_or(0.0);
    assert!((manufacture - 0.02).abs() < 1e-9, "manufacture speed = {manufacture}");
    let trading = control_speed(&mut state, "trading", "speed").unwrap_or(0.0);
    assert!((trading - 0.07).abs() < 1e-9, "trading speed = {trading}");
    let meeting = control_speed(&mut state, "meeting", "speedUp").unwrap_or(0.0);
    assert!((meeting - 0.25).abs() < 1e-9, "meeting speedUp = {meeting}");
    let training = control_speed(&mut state, "training", "speed").unwrap_or(0.0);
    assert!((training - 0.05).abs() < 1e-9, "training speed = {training}");
}

#[test]
fn control_projection_token_skill_requires_matching_control_member() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    // hsgma2 的 control_token_prod_spd3：与龙门近卫局干员同驻中枢时所有制造站 +3%。
    let solo = synthetic_save(
        &[("slot_34", "CONTROL", 5, vec![1])],
        &[(1, "char_1044_hsgma2", 90, 2)],
    );
    let mut state = PlayerState::from_save_str(&solo).expect("import");
    recompute_char_scales(&mut state, Some(&package)).expect("recompute");
    let alone = control_speed(&mut state, "manufacture", "speed").unwrap_or(0.0);
    assert!(alone.abs() < 1e-9, "没有 lgd 同驻时应为 0，实际 {alone}");

    let together = synthetic_save(
        &[("slot_34", "CONTROL", 5, vec![1, 2])],
        &[(1, "char_1044_hsgma2", 90, 2), (2, "char_010_chen", 90, 2)],
    );
    let mut state = PlayerState::from_save_str(&together).expect("import");
    recompute_char_scales(&mut state, Some(&package)).expect("recompute");
    let paired = control_speed(&mut state, "manufacture", "speed").unwrap_or(0.0);
    assert!((paired - 0.03).abs() < 1e-9, "与陈同驻应为 +3%，实际 {paired}");
}

#[test]
fn control_projection_counts_faction_members_in_target_room() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    // svash2 的 control_tra_limit&spd3：每个「存在 3 名谢拉格干员」的贸易站，订单效率 +10%。
    let two = synthetic_save(
        &[
            ("slot_34", "CONTROL", 5, vec![1]),
            ("slot_24", "TRADING", 3, vec![2, 3]),
        ],
        &[
            (1, "char_1045_svash2", 90, 2),
            (2, "char_172_svrash", 90, 2),
            (3, "char_198_blackd", 90, 2),
        ],
    );
    let mut state = PlayerState::from_save_str(&two).expect("import");
    recompute_char_scales(&mut state, Some(&package)).expect("recompute");
    let below = control_speed(&mut state, "trading", "speed").unwrap_or(0.0);
    assert!(below.abs() < 1e-9, "只有 2 名谢拉格干员时不应加成，实际 {below}");

    let three = synthetic_save(
        &[
            ("slot_34", "CONTROL", 5, vec![1]),
            ("slot_24", "TRADING", 3, vec![2, 3, 4]),
        ],
        &[
            (1, "char_1045_svash2", 90, 2),
            (2, "char_172_svrash", 90, 2),
            (3, "char_198_blackd", 90, 2),
            (4, "char_199_yak", 90, 2),
        ],
    );
    let mut state = PlayerState::from_save_str(&three).expect("import");
    recompute_char_scales(&mut state, Some(&package)).expect("recompute");
    let qualified = control_speed(&mut state, "trading", "speed").unwrap_or(0.0);
    assert!((qualified - 0.10).abs() < 1e-9, "达标贸易站应为 +10%，实际 {qualified}");
}

fn ap_of(state: &mut PlayerState, inst: i64) -> Option<i64> {
    let key = inst.to_string();
    state.get_i64(&["building", "chars", key.as_str(), "ap"])
}

#[test]
fn dorm_exchange_swaps_mood_with_previous_position() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    // 1 = 陈（无患难之交），2 = 菲亚梅塔 char_300_phenxi（dorm_exchangeAp）；菲亚梅塔在位置 1。
    let raw = synthetic_save(
        &[("slot_3", "DORMITORY", 5, vec![1, 2, -1, -1, -1])],
        &[(1, "char_010_chen", 90, 2), (2, "char_300_phenxi", 90, 0)],
    );
    let mut state = PlayerState::from_save_str(&raw).expect("import");
    // 前一位心情 1000，菲亚梅塔满心情 → 互换。
    state
        .set_i64(&["building", "chars", "1", "ap"], 1000)
        .expect("set ap");
    // 宿舍氛围 5000 → 常规成员档位 = 1.5 + 0.5 + 2.0 = 4.0 → 400。
    state
        .set_i64(
            &["building", "rooms", "DORMITORY", "slot_3", "comfort"],
            5000,
        )
        .expect("set comfort");
    let outcome = assign_char(&mut state, Some(&package), "slot_3", &[1, 2, -1, -1, -1])
        .expect("assign");
    assert!(outcome.changed, "assignment itself counts as change");
    assert_eq!(ap_of(&mut state, 2), Some(1000), "满心情者拿到前一位的心情");
    assert_eq!(ap_of(&mut state, 1), Some(MAX_AP), "前一位拿到满心情");
    // 菲亚梅塔另有 dorm_recExcludeOther（自身 +2/时、不叠加其他来源）→ 档位 200；
    // 陈按常规宿舍公式（L5 comfort 0）+ 中枢加成 → 400。
    assert_eq!(scale_of(&mut state, 2), Some(200));
    assert_eq!(scale_of(&mut state, 1), Some(400));
}

fn scale_of(state: &mut PlayerState, inst: i64) -> Option<i64> {
    let key = inst.to_string();
    state.get_i64(&["building", "chars", key.as_str(), "changeScale"])
}

#[test]
fn dorm_exchange_is_skipped_when_skill_holder_is_not_full() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let raw = synthetic_save(
        &[("slot_3", "DORMITORY", 5, vec![1, 2, -1, -1, -1])],
        &[(1, "char_010_chen", 90, 2), (2, "char_300_phenxi", 90, 0)],
    );
    let mut state = PlayerState::from_save_str(&raw).expect("import");
    state
        .set_i64(&["building", "chars", "1", "ap"], 1000)
        .expect("set ap");
    state
        .set_i64(&["building", "chars", "2", "ap"], 500)
        .expect("set ap");
    assign_char(&mut state, Some(&package), "slot_3", &[1, 2, -1, -1, -1]).expect("assign");
    assert_eq!(ap_of(&mut state, 2), Some(500));
    assert_eq!(ap_of(&mut state, 1), Some(1000));
}

#[test]
fn dorm_exchange_needs_a_previous_occupant() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    // 菲亚梅塔在位置 0 且满心情：前面没有进驻者，不互换。
    let raw = synthetic_save(
        &[("slot_3", "DORMITORY", 5, vec![-1, 2, -1, -1, -1])],
        &[(2, "char_300_phenxi", 90, 0)],
    );
    let mut state = PlayerState::from_save_str(&raw).expect("import");
    assign_char(&mut state, Some(&package), "slot_3", &[2, -1, -1, -1, -1]).expect("assign");
    assert_eq!(ap_of(&mut state, 2), Some(MAX_AP));
}

// === 条件/计数型宿舍技能（第七切片） ===

#[test]
fn dorm_profession_count_scales_everyone_and_respects_cap() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    // agoat2 = 纯烬艾雅法拉（子职业 wandermedic =「行医」），持有 dorm_rec_all&profession[000]：
    // 基建内每名行医干员让宿舍全员 +0.06/时（最多 4 名）。
    let raw = synthetic_save(
        &[("slot_3", "DORMITORY", 5, vec![1, 2, -1, -1, -1])],
        &[(1, "char_1016_agoat2", 90, 2), (2, "char_284_spot", 90, 0)],
    );
    let mut state = PlayerState::from_save_str(&raw).expect("import");
    recompute_char_scales(&mut state, Some(&package)).expect("recompute");
    // L5、无氛围：基础 1.5 + 0.5 = 2.0；计数 1 名行医 → +0.06 → 2.06 → 206。
    assert_eq!(scale_of(&mut state, 1), Some(206));
    assert_eq!(scale_of(&mut state, 2), Some(206), "全体宿舍成员都吃计数加成");

    // 再放进 4 名行医（制造站）→ 计数 5 名，但上限 4 名 → +0.24 → 2.24 → 224。
    let raw = synthetic_save(
        &[
            ("slot_3", "DORMITORY", 5, vec![1, 2, -1, -1, -1]),
            ("slot_5", "MANUFACTURE", 3, vec![3, 4, 5]),
        ],
        &[
            (1, "char_1016_agoat2", 90, 2),
            (2, "char_284_spot", 90, 0),
            (3, "char_4041_chnut", 90, 2),
            (4, "char_4114_harold", 90, 2),
            (5, "char_449_glider", 90, 2),
        ],
    );
    let mut state = PlayerState::from_save_str(&raw).expect("import");
    recompute_char_scales(&mut state, Some(&package)).expect("recompute");
    assert_eq!(scale_of(&mut state, 1), Some(224), "计数上限 4 名");
}

#[test]
fn dorm_group_term_count_matches_faction_members() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    // 余（char_2026_yu）持有 dorm_rec_all&group[000]：基建内每名「岁」干员（GroupId=sui）+0.06，上限 4。
    let raw = synthetic_save(
        &[
            ("slot_3", "DORMITORY", 5, vec![1, 2, -1, -1, -1]),
            ("slot_26", "POWER", 3, vec![3]),
        ],
        &[
            (1, "char_2026_yu", 90, 0),
            (2, "char_284_spot", 90, 0),
            (3, "char_2014_nian", 90, 0),
        ],
    );
    let mut state = PlayerState::from_save_str(&raw).expect("import");
    recompute_char_scales(&mut state, Some(&package)).expect("recompute");
    // 2 名岁成员（余 + 年）→ +0.12 → 2.12 → 212。
    assert_eq!(scale_of(&mut state, 1), Some(212));
    assert_eq!(scale_of(&mut state, 2), Some(212));
}

#[test]
fn dorm_level_and_power_room_bonuses_are_counted() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    // 响石（lovemad? char_4214_cairn）持有 dorm_rec_all&lv[000]+[100]：
    // 固定 +0.15 与「每级 +0.02」同组取最高 → L5 取 0.15 + 0.10 = 0.25 → 2.25 → 225。
    let raw = synthetic_save(
        &[("slot_3", "DORMITORY", 5, vec![1, 2, -1, -1, -1])],
        &[(1, "char_4214_cairn", 90, 2), (2, "char_284_spot", 90, 0)],
    );
    let mut state = PlayerState::from_save_str(&raw).expect("import");
    recompute_char_scales(&mut state, Some(&package)).expect("recompute");
    assert_eq!(scale_of(&mut state, 1), Some(225), "每级加成与固定值同组取最高");

    // 流明（char_4042_lumen）持有 dorm_powToRecAll[000]：基础 +0.1、每间发电站 +0.05。
    let raw = synthetic_save(
        &[
            ("slot_3", "DORMITORY", 5, vec![1, 2, -1, -1, -1]),
            ("slot_26", "POWER", 3, vec![3]),
            ("slot_16", "POWER", 3, vec![4]),
            ("slot_7", "POWER", 3, vec![5]),
        ],
        &[
            (1, "char_4042_lumen", 90, 2),
            (2, "char_284_spot", 90, 0),
            (3, "char_010_chen", 90, 0),
            (4, "char_173_slchan", 90, 0),
            (5, "char_358_lisa", 90, 0),
        ],
    );
    let mut state = PlayerState::from_save_str(&raw).expect("import");
    recompute_char_scales(&mut state, Some(&package)).expect("recompute");
    // E2 解锁 [010]（基础 0.15），同组取最高 → 0.15 + 0.05×3 = 0.30 → 230。
    assert_eq!(scale_of(&mut state, 1), Some(230));
}

#[test]
fn dorm_unfull_member_count_scales_everyone() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    // 波卜（char_487_bobb）持有 dorm_rec_all&unfull[000]/[001]：
    // [001] 基础 +0.2、每有 1 名心情未满成员 +0.01（同组取最高覆盖 [000] 的 0.15）。
    let raw = synthetic_save_aps(
        &[("slot_3", "DORMITORY", 5, vec![1, 2, -1, -1, -1])],
        &[
            (1, "char_487_bobb", 90, 2, MAX_AP),
            (2, "char_284_spot", 90, 0, 6_120_000),
        ],
    );
    let mut state = PlayerState::from_save_str(&raw).expect("import");
    recompute_char_scales(&mut state, Some(&package)).expect("recompute");
    // 1 名心情未满 → 0.2 + 0.01 = 0.21 → 221，且两人数值相同（全体加成，不是逐成员）。
    assert_eq!(scale_of(&mut state, 1), Some(221));
    assert_eq!(scale_of(&mut state, 2), Some(221));
}

#[test]
fn dorm_tired_skill_grants_extra_only_to_low_mood_members() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    // 撷英调香师（char_1022_flwr2）持有 dorm_rec_all&tired[100]（无基础值）：
    // 只有心情低于 20 点（7,200,000 AP）的成员额外 +0.1。
    let raw = synthetic_save_aps(
        &[("slot_3", "DORMITORY", 5, vec![1, 2, -1, -1, -1])],
        &[
            (1, "char_1022_flwr2", 90, 2, MAX_AP),
            (2, "char_284_spot", 90, 0, 6_120_000),
        ],
    );
    let mut state = PlayerState::from_save_str(&raw).expect("import");
    recompute_char_scales(&mut state, Some(&package)).expect("recompute");
    // 她另有一条常规 dorm_rec_all +0.15（tired[100] 本身无基础值）。
    assert_eq!(scale_of(&mut state, 1), Some(215), "满心情只吃常规 +0.15");
    assert_eq!(scale_of(&mut state, 2), Some(225), "低于 20 点额外 +0.1");
}

fn ap_cost_self(state: &mut PlayerState, room_type: &str, slot: &str) -> HashMap<i64, i64> {
    let mut out = HashMap::new();
    let Some(value) = state.get(&["building", "rooms", room_type, slot, "buff", "apCost", "self"]) else {
        return out;
    };
    if let Some(map) = value.as_object() {
        for (key, v) in map {
            if let (Ok(inst), Some(v)) = (key.parse::<i64>(), v.as_i64()) {
                out.insert(inst, v);
            }
        }
    }
    out
}

#[test]
fn room_ap_cost_projection_matches_official_save() {
    let Some(pkg) = open_pkg() else { return };
    let Ok(raw) = std::fs::read_to_string(REAL_SAVE) else { return };
    let mut state = PlayerState::from_save_str(&raw).unwrap();
    // 官方存档已经是对的：重算必须一个字段都不改。
    let wrote = apply_room_ap_cost_projection(&mut state, &pkg).unwrap();
    assert_eq!(wrote, 0);
    assert_eq!(
        ap_cost_self(&mut state, "MANUFACTURE", "slot_25"),
        HashMap::from([(295, -25)])
    );
    assert_eq!(
        ap_cost_self(&mut state, "TRADING", "slot_14"),
        HashMap::from([(28, 25), (29, 25), (50, 25)])
    );
    assert_eq!(ap_cost_self(&mut state, "POWER", "slot_7"), HashMap::from([(41, 52)]));
    assert!(ap_cost_self(&mut state, "MANUFACTURE", "slot_5").is_empty());
    assert!(ap_cost_self(&mut state, "MEETING", "slot_36").is_empty());
    assert!(ap_cost_self(&mut state, "TRADING", "slot_24").is_empty());
}

#[test]
fn room_ap_cost_projection_follows_assignment_and_dispersal() {
    let Some(pkg) = open_pkg() else { return };
    let Ok(raw) = std::fs::read_to_string(REAL_SAVE) else { return };
    let mut state = PlayerState::from_save_str(&raw).unwrap();
    // 295（char_446_aroma，配方心情消耗 +0.25/h）从 slot_25 换到 slot_15。
    let members: Vec<i64> = state
        .get(&["building", "roomSlots", "slot_25", "charInstIds"])
        .and_then(|v| v.as_array().cloned())
        .unwrap()
        .iter()
        .filter_map(|v| v.as_i64())
        .collect();
    let moved: Vec<Value> = members
        .iter()
        .map(|id| if *id == 295 { json!(-1) } else { json!(*id) })
        .collect();
    state
        .set_value(&["building", "roomSlots", "slot_25", "charInstIds"], Value::Array(moved))
        .unwrap();
    state
        .set_value(&["building", "roomSlots", "slot_15", "charInstIds"], json!([141, 295, 22]))
        .unwrap();
    recompute_char_scales(&mut state, Some(&pkg)).unwrap();
    // 新房间按技能写 -25；旧房间的旧条目写 0 清理（delta 只能表达路径改写）。
    assert_eq!(ap_cost_self(&mut state, "MANUFACTURE", "slot_15"), HashMap::from([(295, -25)]));
    assert_eq!(ap_cost_self(&mut state, "MANUFACTURE", "slot_25"), HashMap::from([(295, 0)]));
    // 涣散（ap <= 0）时技能失效 → 条目归零。
    state.set_i64(&["building", "chars", "295", "ap"], 0).unwrap();
    recompute_char_scales(&mut state, Some(&pkg)).unwrap();
    assert_eq!(ap_cost_self(&mut state, "MANUFACTURE", "slot_15"), HashMap::from([(295, 0)]));
}
