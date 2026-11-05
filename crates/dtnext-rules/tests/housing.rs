//! 住宿管理切片（M2 第三十六切片）：/building/setPrivateDormOwner + /building/cleanRoomSlot。
//!
//! 真实存档或内容包缺失时跳过（与其它 rules 测试一致）。

use dtnext_data::Package;
use dtnext_rules::{
    clean_room_slot, set_private_dorm_owner, CleanRoomReject, DormReject,
};
use dtnext_state::PlayerState;

const REAL_SAVE: &str = "D:/develop/DoctorateTs/data/user/databases/1.json";
const PKG_HASH: &str = "7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793";

fn open_pkg() -> Option<Package> {
    Package::open(&format!("../../data/pkg/{PKG_HASH}")).ok()
}

fn real_state() -> Option<PlayerState> {
    let raw = std::fs::read_to_string(REAL_SAVE).ok()?;
    Some(PlayerState::from_save_str(&raw).expect("import real save"))
}

fn ints(state: &mut PlayerState, path: &[&str]) -> Vec<i64> {
    state
        .get(path)
        .and_then(|value| {
            value
                .as_array()
                .map(|items| items.iter().filter_map(|item| item.as_i64()).collect())
        })
        .unwrap_or_default()
}

fn strings(state: &mut PlayerState, path: &[&str]) -> Vec<String> {
    state
        .get(path)
        .and_then(|value| {
            value.as_array().map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect()
            })
        })
        .unwrap_or_default()
}

/// 真实存档：slot_47 的 owner 从 1（amiya）换到 81（folivo）⇒ 三处同步。
#[test]
fn real_save_moves_owner_between_private_rooms() {
    let Some(mut state) = real_state() else {
        eprintln!("skip: real save not found");
        return;
    };
    assert_eq!(
        ints(&mut state, &["building", "rooms", "PRIVATE", "slot_47", "owners"]),
        vec![1]
    );
    let out = set_private_dorm_owner(&mut state, "slot_47", Some(81)).expect("set owner");
    assert!(out.changed, "应当发生变更");
    assert_eq!(out.reject, None);
    // ④ 新 owner 占住本宿舍。
    assert_eq!(
        ints(&mut state, &["building", "rooms", "PRIVATE", "slot_47", "owners"]),
        vec![81]
    );
    // ① 旧 owner 的 privateRooms 清掉本宿舍。
    assert_eq!(
        strings(&mut state, &["building", "chars", "1", "privateRooms"]),
        Vec::<String>::new()
    );
    // ② 新 owner 退出旧宿舍 slot_41，③ privateRooms 只剩 slot_47。
    assert_eq!(
        ints(&mut state, &["building", "rooms", "PRIVATE", "slot_41", "owners"]),
        Vec::<i64>::new()
    );
    assert_eq!(
        strings(&mut state, &["building", "chars", "81", "privateRooms"]),
        vec!["slot_47".to_string()]
    );
}

/// 同值写入幂等：同一 owner 再设一次不产生 delta。
#[test]
fn same_owner_is_idempotent() {
    let Some(mut state) = real_state() else {
        eprintln!("skip: real save not found");
        return;
    };
    let out = set_private_dorm_owner(&mut state, "slot_47", Some(1)).expect("set owner");
    assert!(!out.changed, "同值写入不应产生变更: {out:?}");
    assert_eq!(out.reject, None);
    assert_eq!(
        ints(&mut state, &["building", "rooms", "PRIVATE", "slot_47", "owners"]),
        vec![1]
    );
}

/// 未知私人宿舍：拒绝且不写任何字段。
#[test]
fn unknown_private_room_writes_nothing() {
    let Some(mut state) = real_state() else {
        eprintln!("skip: real save not found");
        return;
    };
    let before = state.to_bytes();
    let out = set_private_dorm_owner(&mut state, "slot_999", Some(81)).expect("set owner");
    assert!(!out.changed);
    assert_eq!(out.reject, Some(DormReject::UnknownPrivateRoom));
    assert_eq!(state.to_bytes(), before, "拒绝时不应写存档");
}

/// 缺 charInstId/charInsId：拒绝且不写任何字段。
#[test]
fn missing_char_inst_writes_nothing() {
    let Some(mut state) = real_state() else {
        eprintln!("skip: real save not found");
        return;
    };
    let before = state.to_bytes();
    let out = set_private_dorm_owner(&mut state, "slot_47", None).expect("set owner");
    assert!(!out.changed);
    assert_eq!(out.reject, Some(DormReject::MissingCharInst));
    assert_eq!(state.to_bytes(), before, "拒绝时不应写存档");
}

/// 空宿舍认领：slot_44 owners 是 [-1]，设 owner 后旧哨兵不算人、不产生 char 清理。
#[test]
fn empty_room_owner_is_replaced_without_touching_chars() {
    let Some(mut state) = real_state() else {
        eprintln!("skip: real save not found");
        return;
    };
    let out = set_private_dorm_owner(&mut state, "slot_44", Some(81)).expect("set owner");
    assert!(out.changed);
    assert_eq!(
        ints(&mut state, &["building", "rooms", "PRIVATE", "slot_44", "owners"]),
        vec![81]
    );
    assert_eq!(
        strings(&mut state, &["building", "chars", "81", "privateRooms"]),
        vec!["slot_44".to_string()],
        "81 应先退出 slot_41 再进 slot_44"
    );
    assert_eq!(
        ints(&mut state, &["building", "rooms", "PRIVATE", "slot_41", "owners"]),
        Vec::<i64>::new()
    );
}

/// 清空宿舍：charInstIds 全置 -1，并在有内容包时重算心情档位。
#[test]
fn clean_room_slot_empties_slot_and_recomputes_scales() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut state) = real_state() else {
        eprintln!("skip: real save not found");
        return;
    };
    assert_eq!(
        ints(&mut state, &["building", "roomSlots", "slot_28", "charInstIds"]),
        vec![27, 79, 263, 46, 53]
    );
    assert_eq!(
        state.get_i64(&["building", "chars", "27", "changeScale"]),
        Some(405)
    );
    let out = clean_room_slot(&mut state, Some(&package), "slot_28").expect("clean room");
    assert!(out.changed);
    assert_eq!(out.reject, None);
    assert_eq!(
        ints(&mut state, &["building", "roomSlots", "slot_28", "charInstIds"]),
        vec![-1, -1, -1, -1, -1]
    );
    // 腾出宿舍后不再享受宿舍心情档位。
    assert_eq!(
        state.get_i64(&["building", "chars", "27", "changeScale"]),
        Some(0)
    );
}

/// 已清空的槽位：同值写入不算变更。
#[test]
fn clean_room_slot_is_idempotent() {
    let Some(mut state) = real_state() else {
        eprintln!("skip: real save not found");
        return;
    };
    let out = clean_room_slot(&mut state, None, "slot_3").expect("clean room");
    assert!(!out.changed);
    assert_eq!(out.reject, None);
}

/// 未知房间槽位：拒绝且不写任何字段。
#[test]
fn clean_room_slot_unknown_room_writes_nothing() {
    let Some(mut state) = real_state() else {
        eprintln!("skip: real save not found");
        return;
    };
    let before = state.to_bytes();
    let out = clean_room_slot(&mut state, None, "slot_999").expect("clean room");
    assert!(!out.changed);
    assert_eq!(out.reject, Some(CleanRoomReject::UnknownRoomSlot));
    assert_eq!(state.to_bytes(), before, "拒绝时不应写存档");
}
