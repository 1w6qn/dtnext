//! 心情档位引擎（changeScale）：真实存档对拍 + 合成用例 + 描述解析单测。
use std::collections::HashMap;

use dtnext_data::Package;
use dtnext_rules::{
    headcount_relief, normalize_room_type, parse_control_dorm_points, parse_mood_cost_points,
    parse_mood_eliminate, parse_room_wide_relief_points, points_to_scale, recompute_char_scales,
};
use dtnext_state::PlayerState;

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
    // 宿舍基础 1.5 + 0.1×5 + 5000×0.0004 = 4.0 点/时 = 400；控制中枢 control_dorm_rec +0.05 → 405。
    assert_eq!(
        state.get_i64(&["building", "chars", "1", "changeScale"]),
        Some(405)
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
