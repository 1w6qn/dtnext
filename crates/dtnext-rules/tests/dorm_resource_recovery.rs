//! 宿舍资源点消费型恢复（`dorm_rec_all&bd`）：每有 N 点无声共鸣 → 全体恢复额外 +Y。
//!
//! 真实存档 `slot_9` 是 2 人宿舍（`charInstIds: [-1, 32, 121, -1, -1]`），cello（inst 256）
//! 未进驻、E2（`dorm_bd_num` + `dorm_rec_all&bd` 均已解锁）。内容包/存档缺失时跳过。
use dtnext_data::Package;
use dtnext_rules::recompute_char_scales;
use dtnext_state::PlayerState;
use serde_json::json;

const REAL_SAVE: &str = "D:/develop/DoctorateTs/data/user/databases/1.json";
const PKG_HASH: &str = "7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793";
const ORCHID: &str = "32";

fn open() -> Option<(Package, PlayerState)> {
    let package = Package::open(&format!("../../data/pkg/{PKG_HASH}")).ok()?;
    let raw = std::fs::read_to_string(REAL_SAVE).ok()?;
    let state = PlayerState::from_save_str(&raw).expect("import real save");
    Some((package, state))
}

fn scale(state: &mut PlayerState, inst: &str) -> i64 {
    state
        .get_i64(&["building", "chars", inst, "changeScale"])
        .unwrap_or(-1)
}

#[test]
fn dorm_rec_all_bd_scales_with_silent_resonance() {
    let Some((package, mut state)) = open() else {
        eprintln!("skip: content package / save not found");
        return;
    };
    let baseline_outcome =
        recompute_char_scales(&mut state, Some(&package)).expect("baseline recompute");
    assert_eq!(baseline_outcome.changed, 0, "真实存档应 0 写入");
    let baseline = scale(&mut state, ORCHID);
    assert!(baseline > 0, "orchid 应在 `slot_9` 有恢复档位，实际 {baseline}");

    // cello 站进 slot_9：宿舍人数 12 → 13，`dorm_bd_num` 产 13 点无声共鸣。
    state
        .set_value(
            &["building", "roomSlots", "slot_9", "charInstIds"],
            json!([256, 32, 121, -1, -1]),
        )
        .expect("station cello");
    recompute_char_scales(&mut state, Some(&package)).expect("recompute with cello");
    let with_cello = scale(&mut state, ORCHID);
    // +0.2（技能基础）+ floor(13/5)×0.01 = 0.02 → +0.22 点/时 = +22（×100 的档位）。
    assert_eq!(
        with_cello - baseline,
        22,
        "13 点无声共鸣应给 2 档额外恢复（baseline {baseline}）"
    );

    // 撤下 cello：恢复档位回到基线。
    state
        .set_value(
            &["building", "roomSlots", "slot_9", "charInstIds"],
            json!([-1, 32, 121, -1, -1]),
        )
        .expect("unstation cello");
    recompute_char_scales(&mut state, Some(&package)).expect("recompute without cello");
    assert_eq!(scale(&mut state, ORCHID), baseline);
}
