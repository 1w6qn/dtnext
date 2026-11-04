//! 房间生产系数投影（`buff.speed` / POWER 的 `buff.laborSpeed`）：真实存档对拍 + 换人/涣散行为。
use dtnext_data::Package;
use dtnext_rules::{apply_room_speed_projection, recompute_char_scales};
use dtnext_state::PlayerState;
use serde_json::Value;

const REAL_SAVE: &str = "D:/develop/DoctorateTs/data/user/databases/1.json";
const PKG_HASH: &str =
    "7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793";

fn open_pkg() -> Option<Package> {
    Package::open(&format!("../../data/pkg/{PKG_HASH}")).ok()
}

fn read_save() -> Option<Value> {
    let raw = std::fs::read_to_string(REAL_SAVE).ok()?;
    serde_json::from_str(&raw).ok()
}

fn load(save: &Value) -> PlayerState {
    PlayerState::from_save_str(&serde_json::to_string(save).unwrap()).expect("import save")
}

fn speed(state: &mut PlayerState, room: &str, slot: &str) -> Option<f64> {
    state
        .get(&["building", "rooms", room, slot, "buff", "speed"])
        .and_then(|value| value.as_f64())
}

fn labor_speed(state: &mut PlayerState, slot: &str) -> Option<f64> {
    state
        .get(&["building", "rooms", "POWER", slot, "buff", "laborSpeed"])
        .and_then(|value| value.as_f64())
}

#[test]
fn real_save_speeds_are_already_canonical() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(save) = read_save() else {
        eprintln!("skip: real save not found");
        return;
    };
    let mut state = load(&save);
    let written = apply_room_speed_projection(&mut state, Some(&package)).expect("projection");
    assert_eq!(
        written, 0,
        "简单房间（制造 slot_15、贸易 slot_14、发电三间、人力 slot_23、训练 slot_13）的技能和 + 基础系数应逐值复现官方下发值"
    );
    assert!(
        state.take_delta_json().is_none(),
        "没有变化就不应产生 delta（客户端会因此少收无用路径）"
    );
}

#[test]
fn count_based_rooms_keep_official_values() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(save) = read_save() else {
        eprintln!("skip: real save not found");
        return;
    };
    let mut state = load(&save);
    apply_room_speed_projection(&mut state, Some(&package)).expect("projection");

    // slot_25：malist「每 16 个工程机器人 +5%」计数型；官方 0.78，若按普通求和只剩 0.05。
    assert_eq!(speed(&mut state, "MANUFACTURE", "slot_25"), Some(0.78));
    // slot_5：带 sSpeed 0.75 / flag.ignoreGlobalSpeed=1 的特殊分流房间。
    assert_eq!(speed(&mut state, "MANUFACTURE", "slot_5"), Some(0.78));
    // slot_24：archet「每间宿舍每级 +2%」计数型；官方 0.78。
    assert_eq!(speed(&mut state, "TRADING", "slot_24"), Some(0.78));
    // slot_6：生产线计数型；官方 0.48。
    assert_eq!(speed(&mut state, "TRADING", "slot_6"), Some(0.48));
    // 会客室线索速度口径不同：官方 0，若按技能求和会得 0.5。
    assert_eq!(speed(&mut state, "MEETING", "slot_36"), Some(0.0));
}

#[test]
fn dispersed_skill_holder_falls_back_to_base() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut save) = read_save() else {
        eprintln!("skip: real save not found");
        return;
    };
    // 193 = char_377_gdglow（power_rec_spd +20%）；涣散后技能失效，落回基础 +5%。
    save["building"]["chars"]["193"]["ap"] = Value::from(0);
    let mut state = load(&save);
    let written = apply_room_speed_projection(&mut state, Some(&package)).expect("projection");
    assert!(written >= 1, "涣散应至少改写发电 slot_26 的 laborSpeed");
    assert_eq!(labor_speed(&mut state, "slot_26"), Some(0.05));
}

#[test]
fn swapping_power_member_rewrites_speed() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut save) = read_save() else {
        eprintln!("skip: real save not found");
        return;
    };
    // slot_16 原是 179（官方 0.20 = 技能 15% + 基础 5%）；换成 41 后应为 0.15
    // （官方存档 slot_7 正是 [41] + 基础 5% = 0.15，即 41 的技能提供 +10%）。
    save["building"]["roomSlots"]["slot_16"]["charInstIds"] = serde_json::json!([41, -1]);
    let mut state = load(&save);
    let written = apply_room_speed_projection(&mut state, Some(&package)).expect("projection");
    assert!(written >= 1);
    assert_eq!(labor_speed(&mut state, "slot_16"), Some(0.15));
}

#[test]
fn empty_and_non_production_rooms_are_skipped() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut save) = read_save() else {
        eprintln!("skip: real save not found");
        return;
    };
    // 空发电站：官方 0.15 保留（不写基础值，避免凭空改变客户端显示）。
    save["building"]["roomSlots"]["slot_7"]["charInstIds"] = serde_json::json!([]);
    let mut state = load(&save);
    apply_room_speed_projection(&mut state, Some(&package)).expect("projection");
    assert_eq!(labor_speed(&mut state, "slot_7"), Some(0.15));
}

#[test]
fn recompute_char_scales_refreshes_speeds_too() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut save) = read_save() else {
        eprintln!("skip: real save not found");
        return;
    };
    // 把 slot_16 的官方值改脏，换班热路径（recompute_char_scales）必须把它算回去。
    save["building"]["rooms"]["POWER"]["slot_16"]["buff"]["laborSpeed"] = Value::from(0.99);
    let mut state = load(&save);
    recompute_char_scales(&mut state, Some(&package)).expect("recompute");
    assert_eq!(labor_speed(&mut state, "slot_16"), Some(0.20));
}

/// 资源点消费端：malist 的「每 16 个工程机器人 +5%」按全基建池折算；移出制造站后池空、加成消失。
#[test]
fn resource_point_bonus_follows_the_robot_pool() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut save) = read_save() else {
        eprintln!("skip: real save not found");
        return;
    };
    // slot_25 = [249, 198, 295]；198 是 manu_constrLv 持有者（池里 64 个工程机器人）。
    save["building"]["roomSlots"]["slot_25"]["charInstIds"] = serde_json::json!([249, 295, -1]);
    let mut state = load(&save);
    let written = apply_room_speed_projection(&mut state, Some(&package)).expect("projection");
    assert!(written >= 1, "机器人池空了，speed 必须从 0.78 降到 0.58");
    // 0.30（贵金属配方）+ 0.25（贵金属配方&心情）+ 基础 0.03，机器人 +20% 消失。
    assert_eq!(speed(&mut state, "MANUFACTURE", "slot_25"), Some(0.58));
}

/// 宿舍等级计数：`每间宿舍每级 +2%` 用全宿舍等级和（含空宿舍）。
#[test]
fn trade_dorm_level_bonus_follows_dorm_levels() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut save) = read_save() else {
        eprintln!("skip: real save not found");
        return;
    };
    // 4 间 L5 = 20 级 → 0.35 + 0.40 + 0.03 = 0.78；把空宿舍 slot_3 降到 L1 → 16 级。
    save["building"]["roomSlots"]["slot_3"]["level"] = Value::from(1);
    let mut state = load(&save);
    apply_room_speed_projection(&mut state, Some(&package)).expect("projection");
    assert_eq!(speed(&mut state, "TRADING", "slot_24"), Some(0.70));
}

/// 赤金生产线：制造站改成非赤金配方后产线数下降，贸易站订单效率随之变化。
#[test]
fn gold_lines_follow_manufacture_formulas() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut save) = read_save() else {
        eprintln!("skip: real save not found");
        return;
    };
    // slot_25 原 formula 4（赤金，M_GOLD）；换成 formula 1（作战记录，M_EXP）→ 赤金线 3 → 2。
    save["building"]["rooms"]["MANUFACTURE"]["slot_25"]["formulaId"] = Value::from("1");
    let mut state = load(&save);
    apply_room_speed_projection(&mut state, Some(&package)).expect("projection");
    // 冰酿 2×5% + 图耶 5%（4 条档未达）+ 绮良 5% + 基础 3% = 0.28。
    assert_eq!(speed(&mut state, "TRADING", "slot_6"), Some(0.28));
}

/// 杜林族产线提供者：撤下唯一在岗杜林族后，贸易站少一条赤金生产线。
#[test]
fn durin_line_provider_counts_stationed_durin() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut save) = read_save() else {
        eprintln!("skip: real save not found");
        return;
    };
    // 至简（inst 198，杜林族）在制造站 slot_25；撤下后 `trade_ord_line_durin` 只剩 3 条赤金线。
    save["building"]["roomSlots"]["slot_25"]["charInstIds"] = serde_json::json!([249, 295, -1]);
    let mut state = load(&save);
    apply_room_speed_projection(&mut state, Some(&package)).expect("projection");
    assert_eq!(speed(&mut state, "TRADING", "slot_6"), Some(0.28));
}

fn s_speed(state: &mut PlayerState, slot: &str) -> Option<f64> {
    state
        .get(&["building", "rooms", "MANUFACTURE", slot, "buff", "sSpeed"])
        .and_then(|value| value.as_f64())
}

fn ignore_global_speed(state: &mut PlayerState, slot: &str) -> Option<i64> {
    state
        .get(&[
            "building",
            "rooms",
            "MANUFACTURE",
            slot,
            "buff",
            "flag",
            "ignoreGlobalSpeed",
        ])
        .and_then(|value| value.as_i64())
}

/// 设施数量类技能（`manu_prod_spd&power`）：官方把「每个发电站 +X%」单独放 `buff.sSpeed`；
/// 换成熟练工（普通 +25% 技能）后 sSpeed 归零、归零标记清除，speed 仍为 0.78。
#[test]
fn power_station_skills_are_reported_in_s_speed() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut save) = read_save() else {
        eprintln!("skip: real save not found");
        return;
    };
    // 真实存档：slot_5 = [weedy, zumama, pasngr]，三人都是「每个发电站 +X%」→ 3×15% + 3×5% + 3×5% = 0.75。
    {
        let mut state = load(&save);
        assert_eq!(speed(&mut state, "MANUFACTURE", "slot_5"), Some(0.78));
        assert_eq!(s_speed(&mut state, "slot_5"), Some(0.75));
        assert_eq!(ignore_global_speed(&mut state, "slot_5"), Some(1));
    }
    // 换成 slot_15 的三名普通 +25% 干员：speed 仍 0.78，但 sSpeed/归零标记应清零。
    save["building"]["roomSlots"]["slot_5"]["charInstIds"] = serde_json::json!([141, 11, 22]);
    let mut state = load(&save);
    let written = apply_room_speed_projection(&mut state, Some(&package)).expect("projection");
    assert!(written >= 2, "至少要改写 speed 之外的 sSpeed/flag：{written}");
    assert_eq!(speed(&mut state, "MANUFACTURE", "slot_5"), Some(0.78));
    assert_eq!(s_speed(&mut state, "slot_5"), Some(0.0));
    assert_eq!(ignore_global_speed(&mut state, "slot_5"), Some(0));
}

/// 「其他干员提供的生产力全部归零」：只抹掉普通生产力，设施数量类（发电站计数）仍然生效。
#[test]
fn zeroing_skill_suppresses_other_flat_speeds_only() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut save) = read_save() else {
        eprintln!("skip: real save not found");
        return;
    };
    // weedy（归零 + 3×15%）与两名普通 +25% 同房：普通生产力被归零 → 0.03 + 0.45 = 0.48。
    save["building"]["roomSlots"]["slot_5"]["charInstIds"] = serde_json::json!([94, 141, 11]);
    let mut state = load(&save);
    apply_room_speed_projection(&mut state, Some(&package)).expect("projection");
    assert_eq!(speed(&mut state, "MANUFACTURE", "slot_5"), Some(0.48));
    assert_eq!(s_speed(&mut state, "slot_5"), Some(0.45));
    assert_eq!(ignore_global_speed(&mut state, "slot_5"), Some(1));
}

/// 发电站数量是设施计数口径的一部分：拆掉一间发电站后 slot_5 的 sSpeed 同步下降。
#[test]
fn power_station_count_follows_the_layout() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut save) = read_save() else {
        eprintln!("skip: real save not found");
        return;
    };
    // 真实存档有 3 间发电站；把 slot_7 改成走廊后只剩 2 间 → weedy 0.30 + zumama 0.10 + pasngr 0.10 = 0.50。
    save["building"]["roomSlots"]["slot_7"]["roomId"] = Value::from("CORRIDOR");
    let mut state = load(&save);
    apply_room_speed_projection(&mut state, Some(&package)).expect("projection");
    assert_eq!(speed(&mut state, "MANUFACTURE", "slot_5"), Some(0.53));
    assert_eq!(s_speed(&mut state, "slot_5"), Some(0.50));
}
