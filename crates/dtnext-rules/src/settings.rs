//! 基建辅助设置切片：/building/changeBGM 与 /building/setBuildingAssist。
//!
//! 参考实现（DoctorateTs app/game/modules/building）：
//! - changeBGM（logic/misc.ts:33）：`building_data.MusicData.MusicDatas` 里有该 id 才允许，
//!   写 `building.music.selected = musicId`、`building.music.inUse = !!musicId`；否则 BadRequestError/BGM_UNKNOWN。
//! - setBuildingAssist（logic/chars.ts:99）：`charInstId != -1` 时必须真实存在于 `troop.chars`
//!   （-1 是"清空该位"的既有标记，放行）；若该干员已在 assist 其它位置 → 先置 -1；再写 `assist[type]`。
//!
//! 与参考实现的偏离（都记在这里而不是埋在代码里）：
//! - 业务拒绝用 `ShardError` 回 400 + `contracts/errors.json` 的静态 body；参考实现的消息带具体 id，
//!   本端为了让 body 字节稳定（可进契约表）不带 id。
//! - `type` 越界时参考实现会把 JS 数组撑成稀疏数组写进存档；本端 no-op + warn。
//! - 不触发 SetBuildingAssist 任务事件（本项目没有任务系统）。

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::Value;

use crate::RuleError;

/// changeBGM 的业务拒绝：音乐 id 不在内容包的 MusicData.MusicDatas 里（内容包缺失同样拒绝）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeBgmReject {
    UnknownMusic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChangeBgmOutcome {
    pub changed: bool,
    pub reject: Option<ChangeBgmReject>,
}

/// 音乐 id 是否在 building_data.MusicData.MusicDatas（客户端切 BGM 的权威表）里。
pub fn music_known(package: &Package, music_id: &str) -> bool {
    let Some(root) = package.root_record("building_data", "clz_Torappu_BuildingData") else {
        return false;
    };
    let Some(music) = root.table("MusicData") else {
        return false;
    };
    let Some(datas) = music.list("MusicDatas") else {
        return false;
    };
    for i in 0..datas.len() {
        let Some(entry) = datas.table(i) else { continue };
        if entry.str("Key") == Some(music_id) && entry.table("Value").is_some() {
            return true;
        }
    }
    false
}

/// /building/changeBGM：写 building.music.selected 与 inUse。
pub fn change_bgm(
    state: &mut PlayerState,
    package: Option<&Package>,
    music_id: &str,
) -> Result<ChangeBgmOutcome, RuleError> {
    let known = package
        .map(|pkg| music_known(pkg, music_id))
        .unwrap_or(false);
    if !known {
        return Ok(ChangeBgmOutcome {
            changed: false,
            reject: Some(ChangeBgmReject::UnknownMusic),
        });
    }
    let mut changed = false;
    if state.get_str(&["building", "music", "selected"]).as_deref() != Some(music_id) {
        state.set_value(
            &["building", "music", "selected"],
            Value::String(music_id.to_string()),
        )?;
        changed = true;
    }
    let in_use = state
        .get(&["building", "music", "inUse"])
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    if !in_use {
        state.set_value(&["building", "music", "inUse"], Value::Bool(true))?;
        changed = true;
    }
    Ok(ChangeBgmOutcome {
        changed,
        reject: None,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssistReject {
    UnknownCharInst(i64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetAssistOutcome {
    pub changed: bool,
    pub reject: Option<AssistReject>,
}

/// troop.chars 里是否有该实例（只取键名，不克隆整棵子树）。
pub fn char_inst_exists(state: &mut PlayerState, inst_id: i64) -> bool {
    let Some(keys) = state.object_keys(&["troop", "chars"]) else {
        return false;
    };
    keys.iter().any(|key| key.parse::<i64>() == Ok(inst_id))
}

/// /building/setBuildingAssist：把干员放到助战位 type（-1 清空），同一干员只能占一个位。
pub fn set_building_assist(
    state: &mut PlayerState,
    slot_type: i64,
    char_inst_id: i64,
) -> Result<SetAssistOutcome, RuleError> {
    if char_inst_id != -1 && !char_inst_exists(state, char_inst_id) {
        return Ok(SetAssistOutcome {
            changed: false,
            reject: Some(AssistReject::UnknownCharInst(char_inst_id)),
        });
    }
    let Some(current) = state.get(&["building", "assist"]).and_then(|value| {
        value
            .as_array()
            .map(|items| items.iter().filter_map(Value::as_i64).collect::<Vec<_>>())
    }) else {
        return Ok(SetAssistOutcome {
            changed: false,
            reject: None,
        });
    };
    let mut assist = current;
    if slot_type < 0 || slot_type as usize >= assist.len() {
        tracing::warn!(
            slot_type,
            len = assist.len(),
            "setBuildingAssist slot out of range; no-op"
        );
        return Ok(SetAssistOutcome {
            changed: false,
            reject: None,
        });
    }
    let slot = slot_type as usize;
    let mut changed = false;
    if char_inst_id != -1 {
        if let Some(existing) = assist.iter().position(|value| *value == char_inst_id) {
            if existing != slot && assist[existing] != -1 {
                assist[existing] = -1;
                changed = true;
            }
        }
    }
    if assist[slot] != char_inst_id {
        assist[slot] = char_inst_id;
        changed = true;
    }
    if changed {
        state.set_value(
            &["building", "assist"],
            Value::Array(assist.iter().map(|value| Value::from(*value)).collect()),
        )?;
    }
    Ok(SetAssistOutcome {
        changed,
        reject: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dtnext_state::PlayerState;

    const PKG_HASH: &str =
        "7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793";

    fn open_pkg() -> Option<Package> {
        Package::open(&format!("../../data/pkg/{PKG_HASH}")).ok()
    }

    const SAVE: &str = r#"{
        "building": {
            "music": {"inUse": true, "selected": "bgm_building_default", "state": {}},
            "assist": [309, 302, -1, -1, -1]
        },
        "troop": {"chars": {"309": {"charId": "char_002_amiya"}, "302": {"charId": "char_003_kalts"}}}
    }"#;

    fn state() -> PlayerState {
        PlayerState::from_save_str(SAVE).expect("parse save")
    }

    fn assist(state: &mut PlayerState) -> Vec<i64> {
        state
            .get(&["building", "assist"])
            .and_then(|value| {
                value
                    .as_array()
                    .map(|items| items.iter().filter_map(Value::as_i64).collect())
            })
            .unwrap_or_default()
    }

    #[test]
    fn music_known_reads_real_content_package() {
        let Some(package) = open_pkg() else {
            eprintln!("skip: package not found");
            return;
        };
        assert!(music_known(&package, "bgm_building_default"));
        assert!(music_known(&package, "bgm_bg_default"));
        assert!(!music_known(&package, "bgm_not_a_real_track"));
        assert!(!music_known(&package, ""));
    }

    #[test]
    fn change_bgm_writes_selected_and_in_use() {
        let Some(package) = open_pkg() else {
            eprintln!("skip: package not found");
            return;
        };
        let mut state = state();
        let outcome = change_bgm(&mut state, Some(&package), "bgm_bg_default").expect("change");
        assert!(outcome.changed);
        assert!(outcome.reject.is_none());
        assert_eq!(
            state.get_str(&["building", "music", "selected"]).as_deref(),
            Some("bgm_bg_default")
        );
        assert_eq!(
            state.get(&["building", "music", "inUse"]).and_then(|v| v.as_bool()),
            Some(true)
        );
        let delta = state.take_delta_json().expect("delta");
        assert!(delta.contains("bgm_bg_default"), "{delta}");
        // 同值再设不产生增量。
        let again = change_bgm(&mut state, Some(&package), "bgm_bg_default").expect("again");
        assert!(!again.changed);
        assert!(state.take_delta_json().is_none());
    }

    #[test]
    fn change_bgm_rejects_unknown_music_and_missing_package() {
        let package = open_pkg();
        let mut state = state();
        if let Some(package) = package.as_ref() {
            let outcome = change_bgm(&mut state, Some(package), "bgm_nope").expect("reject");
            assert!(!outcome.changed);
            assert_eq!(outcome.reject, Some(ChangeBgmReject::UnknownMusic));
            assert_eq!(
                state.get_str(&["building", "music", "selected"]).as_deref(),
                Some("bgm_building_default")
            );
        }
        // 没有内容包时 fail-closed：任何 id 都拒绝（不能盲写客户端不认的 BGM）。
        let no_pkg = change_bgm(&mut state, None, "bgm_building_default").expect("no package");
        assert_eq!(no_pkg.reject, Some(ChangeBgmReject::UnknownMusic));
    }

    #[test]
    fn set_assist_moves_char_to_another_slot() {
        let mut state = state();
        let outcome = set_building_assist(&mut state, 3, 309).expect("assist");
        assert!(outcome.changed);
        assert!(outcome.reject.is_none());
        assert_eq!(assist(&mut state), vec![-1, 302, -1, 309, -1]);
        let delta = state.take_delta_json().expect("delta");
        assert!(delta.contains("assist"), "{delta}");
    }

    #[test]
    fn set_assist_same_slot_is_noop() {
        let mut state = state();
        let outcome = set_building_assist(&mut state, 0, 309).expect("assist");
        assert!(!outcome.changed);
        assert_eq!(assist(&mut state), vec![309, 302, -1, -1, -1]);
        assert!(state.take_delta_json().is_none());
    }

    #[test]
    fn set_assist_clears_slot_with_minus_one() {
        let mut state = state();
        let outcome = set_building_assist(&mut state, 1, -1).expect("assist");
        assert!(outcome.changed);
        assert_eq!(assist(&mut state), vec![309, -1, -1, -1, -1]);
        let again = set_building_assist(&mut state, 1, -1).expect("assist");
        assert!(!again.changed);
    }

    #[test]
    fn set_assist_rejects_unknown_char_inst() {
        let mut state = state();
        let outcome = set_building_assist(&mut state, 0, 987_654_321).expect("assist");
        assert!(!outcome.changed);
        assert_eq!(outcome.reject, Some(AssistReject::UnknownCharInst(987_654_321)));
        assert_eq!(assist(&mut state), vec![309, 302, -1, -1, -1]);
    }

    #[test]
    fn set_assist_out_of_range_is_noop() {
        let mut state = state();
        for slot in [5, -1] {
            let outcome = set_building_assist(&mut state, slot, 309).expect("assist");
            assert!(!outcome.changed, "slot {slot}");
            assert!(outcome.reject.is_none());
        }
        assert_eq!(assist(&mut state), vec![309, 302, -1, -1, -1]);
    }
}
