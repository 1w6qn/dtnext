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

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::Value;

use crate::RuleError;

/// changeBGM 的业务拒绝：音乐 id 不在内容包的 MusicData.MusicDatas 里（内容包缺失同样拒绝）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeBgmReject {
    UnknownMusic,
    LockedMusic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChangeBgmOutcome {
    pub changed: bool,
    pub reject: Option<ChangeBgmReject>,
}

/// 音乐 id 是否在 building_data.MusicData.MusicDatas（客户端切 BGM 的权威表）里。
pub fn music_known(package: &Package, music_id: &str) -> bool {
    music_record(package, music_id).is_some()
}

fn music_record<'a>(package: &'a Package, music_id: &str) -> Option<Record<'a>> {
    let Some(root) = package.root_record("building_data", "clz_Torappu_BuildingData") else {
        return None;
    };
    let datas = root.table("MusicData")?.list("MusicDatas")?;
    (0..datas.len()).find_map(|i| {
        let entry = datas.table(i)?;
        if entry.str("Key") == Some(music_id) {
            entry.table("Value")
        } else {
            None
        }
    })
}

/// /building/changeBGM：只允许已解锁曲目；试听不会走此路由。
pub fn change_bgm(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    music_id: &str,
) -> Result<ChangeBgmOutcome, RuleError> {
    let Some(row) = package.and_then(|pkg| music_record(pkg, music_id)) else {
        return Ok(ChangeBgmOutcome {
            changed: false,
            reject: Some(ChangeBgmReject::UnknownMusic),
        });
    };
    let already_unlocked = state
        .get(&["building", "music", "state", music_id])
        .and_then(|entry| entry.get("unlock").and_then(Value::as_bool))
        == Some(true);
    if !already_unlocked
        && crate::base::building_push::music_unlock_eligible(state, &row, now) != Some(true)
    {
        return Ok(ChangeBgmOutcome {
            changed: false,
            reject: Some(ChangeBgmReject::LockedMusic),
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
    pub settled_at: Option<i64>,
}

/// troop.chars 里是否有该实例（只取键名，不克隆整棵子树）。
pub fn char_inst_exists(state: &mut PlayerState, inst_id: i64) -> bool {
    let Some(keys) = state.object_keys(&["troop", "chars"]) else {
        return false;
    };
    keys.iter().any(|key| key.parse::<i64>() == Ok(inst_id))
}

/// 历史 WAL 直接写入副手名单，不补做信赖结算。
pub fn set_building_assist(
    state: &mut PlayerState,
    package: Option<&Package>,
    slot_type: i64,
    char_inst_id: i64,
) -> Result<SetAssistOutcome, RuleError> {
    set_building_assist_inner(state, package, slot_type, char_inst_id, None)
}

/// 实时换人先结算旧名单，再写入副手位（-1 清空）。
pub fn set_building_assist_at(
    state: &mut PlayerState,
    package: Option<&Package>,
    constants: &crate::BuildingConstants,
    now: i64,
    slot_type: i64,
    char_inst_id: i64,
) -> Result<SetAssistOutcome, RuleError> {
    set_building_assist_inner(state, package, slot_type, char_inst_id, Some((constants, now)))
}

fn set_building_assist_inner(
    state: &mut PlayerState,
    package: Option<&Package>,
    slot_type: i64,
    char_inst_id: i64,
    timing: Option<(&crate::BuildingConstants, i64)>,
) -> Result<SetAssistOutcome, RuleError> {
    if char_inst_id != -1 && !char_inst_exists(state, char_inst_id) {
        return Ok(SetAssistOutcome {
            changed: false,
            reject: Some(AssistReject::UnknownCharInst(char_inst_id)),
            settled_at: None,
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
            settled_at: None,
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
            settled_at: None,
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
    let mut settled_at = None;
    if changed {
        if let Some((constants, now)) = timing {
            settled_at = Some(crate::accrue::settle_assist_change(
                state,
                constants,
                package,
                char_inst_id,
                now,
            )?);
        }
        state.set_value(
            &["building", "assist"],
            Value::Array(assist.iter().map(|value| Value::from(*value)).collect()),
        )?;
        // 任务事件：设置基建助战位（SetBuildingAssist）。
        if let Some(package) = package {
            crate::mission::on_set_building_assist(state, package)?;
        }
    }
    Ok(SetAssistOutcome {
        changed,
        reject: None,
        settled_at,
    })
}
