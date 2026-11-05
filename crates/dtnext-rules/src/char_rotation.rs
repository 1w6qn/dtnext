//! 界面配置（charRotation）四个端点：setCurrent / createPreset / deletePreset / updatePreset。
//!
//! 语义按参考实现 `D:/develop/DoctorateTs/app/game/modules/character/char-rotation-manager.ts`：
//! - setCurrent：预设不存在直接返回（200 空增量）；否则同步 `charRotation.current`、
//!   `background.selected`、`homeTheme.selected`、`status.secretarySkinId` 与 `status.secretary`
//!   （秘书干员优先取 `troop.chars[profileInst].charId`，取不到按 `profile` 的 `#` 前缀回退）；
//! - createPreset：取数值最大的预设 id + 1，写入默认预设（不动 current），响应回 `instId`；
//! - deletePreset：删键，预设不存在也不报错；
//! - updatePreset：预设不存在 → 400；data 里出现的字段逐个覆盖，其中 background / homeTheme /
//!   profile / profileInst 还要同步到 `background.selected` / `homeTheme.selected` /
//!   `status.secretarySkinId` / `status.secretary`（参考实现的兼容旧名 secretarySkinId /
//!   secretaryCharInstId 一并接受）。
//!
//! 状态层约束：`PlayerState::set_value` 把非整数 JSON 落成 Raw 叶子，因此预设对象的局部改写
//! 统一按「整分区读 → 改 Map → 整分区写回」，避免子路径写进 Raw 叶子失败。

use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::RuleError;

/// createPreset 的默认预设（与参考实现逐字段一致）。
pub const DEFAULT_PRESET_NAME: &str = "未命名界面配置";
pub const DEFAULT_BACKGROUND: &str = "bg_rhodes_day";
pub const DEFAULT_THEME: &str = "tm_rhodes_day";
pub const DEFAULT_PROFILE: &str = "char_002_amiya#1";
pub const DEFAULT_PROFILE_INST: i64 = 1;

/// 读整个 charRotation 分区（不存在时返回空对象）。
fn rotation_value(state: &mut PlayerState) -> Value {
    state
        .get(&["charRotation"])
        .unwrap_or_else(|| Value::Object(Map::new()))
}

/// 取预设表（缺失或不是对象时补空对象）。
fn preset_map(rotation: &mut Value) -> &mut Map<String, Value> {
    let root = rotation
        .as_object_mut()
        .expect("charRotation partition must be an object");
    if !root.get("preset").map(Value::is_object).unwrap_or(false) {
        root.insert("preset".to_string(), Value::Object(Map::new()));
    }
    root.get_mut("preset")
        .and_then(Value::as_object_mut)
        .expect("preset just ensured")
}

/// 取数值最大预设 id + 1（非数值键跳过；与参考实现的 `Object.keys().reduce` 同口径）。
fn next_preset_id(presets: &Map<String, Value>) -> String {
    let mut max = 0i64;
    for key in presets.keys() {
        if let Ok(value) = key.parse::<i64>() {
            if value > max {
                max = value;
            }
        }
    }
    (max + 1).to_string()
}

/// 读干员实例的 charId（实例不存在返回 None）。
fn char_id_of_inst(state: &mut PlayerState, inst_id: i64) -> Option<String> {
    let key = inst_id.to_string();
    state
        .get(&["troop", "chars", key.as_str(), "charId"])?
        .as_str()
        .map(str::to_string)
}

/// 从字符串/数字取值（兼容旧客户端把 id 发成数字）。
fn value_i64(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str().and_then(|text| text.parse::<i64>().ok()))
}

fn value_str(value: &Value) -> Option<&str> {
    value.as_str()
}

/// /charRotation/setCurrent：把预设里的界面配置同步到玩家状态。
pub fn set_current(state: &mut PlayerState, preset_id: &str) -> Result<bool, RuleError> {
    let mut rotation = rotation_value(state);
    let preset = preset_map(&mut rotation)
        .get(preset_id)
        .and_then(Value::as_object)
        .cloned();
    let Some(preset) = preset else {
        return Ok(false);
    };
    let background = preset
        .get("background")
        .and_then(Value::as_str)
        .map(str::to_string);
    let theme = preset
        .get("homeTheme")
        .and_then(Value::as_str)
        .map(str::to_string);
    let profile = preset
        .get("profile")
        .and_then(Value::as_str)
        .map(str::to_string);
    let profile_inst = preset.get("profileInst").and_then(value_i64);
    let secretary = profile_inst
        .and_then(|inst| char_id_of_inst(state, inst))
        .or_else(|| {
            profile
                .as_deref()
                .and_then(|value| value.split('#').next())
                .map(str::to_string)
        });

    let root = rotation
        .as_object_mut()
        .expect("charRotation partition must be an object");
    root.insert(
        "current".to_string(),
        Value::String(preset_id.to_string()),
    );
    let mut changed = state.set_value(&["charRotation"], rotation)?;

    if let Some(background) = background {
        if state.get_str(&["background", "selected"]).as_deref() != Some(&background) {
            state.set_value(
                &["background", "selected"],
                Value::String(background),
            )?;
            changed = true;
        }
    }
    if let Some(theme) = theme {
        if state.get_str(&["homeTheme", "selected"]).as_deref() != Some(&theme) {
            state.set_value(&["homeTheme", "selected"], Value::String(theme))?;
            changed = true;
        }
    }
    if let Some(profile) = profile {
        if state
            .get_str(&["status", "secretarySkinId"])
            .as_deref()
            != Some(&profile)
        {
            state.set_value(
                &["status", "secretarySkinId"],
                Value::String(profile),
            )?;
            changed = true;
        }
    }
    if let Some(secretary) = secretary {
        if state.get_str(&["status", "secretary"]).as_deref() != Some(&secretary) {
            state.set_value(
                &["status", "secretary"],
                Value::String(secretary),
            )?;
            changed = true;
        }
    }
    Ok(changed)
}

/// /charRotation/createPreset：新建默认预设并回 `instId`（不动 current）。
pub fn create_preset(state: &mut PlayerState) -> Result<String, RuleError> {
    let mut rotation = rotation_value(state);
    let presets = preset_map(&mut rotation);
    let inst_id = next_preset_id(presets);
    presets.insert(
        inst_id.clone(),
        json!({
            "name": DEFAULT_PRESET_NAME,
            "background": DEFAULT_BACKGROUND,
            "homeTheme": DEFAULT_THEME,
            "profile": DEFAULT_PROFILE,
            "profileInst": DEFAULT_PROFILE_INST,
            "profileSp": false,
            "slots": [{
                "charId": "char_002_amiya",
                "skinId": DEFAULT_PROFILE,
            }],
        }),
    );
    state.set_value(&["charRotation"], rotation)?;
    Ok(inst_id)
}

/// /charRotation/deletePreset：删预设（不存在视为成功空操作）。
pub fn delete_preset(state: &mut PlayerState, preset_id: &str) -> Result<bool, RuleError> {
    let mut rotation = rotation_value(state);
    let mut changed = false;
    if let Some(presets) = rotation.get_mut("preset").and_then(Value::as_object_mut) {
        if presets.remove(preset_id).is_some() {
            changed = true;
        }
    }
    if changed {
        state.set_value(&["charRotation"], rotation)?;
    }
    Ok(changed)
}

/// /charRotation/updatePreset：按 data 里出现的字段覆盖预设，并同步全局选中项。
pub fn update_preset(
    state: &mut PlayerState,
    preset_id: &str,
    data: &Value,
) -> Result<bool, RuleError> {
    let Some(patch) = data.as_object() else {
        return Err(RuleError::bad_request("data 必须是对象"));
    };
    let mut rotation = rotation_value(state);
    let exists = rotation
        .get("preset")
        .and_then(Value::as_object)
        .map(|presets| presets.contains_key(preset_id))
        .unwrap_or(false);
    if !exists {
        return Err(RuleError::bad_request(format!(
            "未知界面配置预设：{preset_id}"
        )));
    }

    let mut changed = false;
    let mut background_update: Option<String> = None;
    let mut theme_update: Option<String> = None;
    let mut profile_update: Option<String> = None;
    let mut secretary_update: Option<String> = None;
    {
        let presets = rotation
            .get_mut("preset")
            .and_then(Value::as_object_mut)
            .expect("preset table already verified");
        let preset = presets
            .get_mut(preset_id)
            .and_then(Value::as_object_mut)
            .expect("preset entry already verified");

        if let Some(name) = patch.get("name").and_then(value_str) {
            if preset.get("name").and_then(value_str) != Some(name) {
                preset.insert("name".to_string(), Value::String(name.to_string()));
                changed = true;
            }
        }
        if let Some(background) = patch.get("background").and_then(value_str) {
            if preset.get("background").and_then(value_str) != Some(background) {
                preset.insert(
                    "background".to_string(),
                    Value::String(background.to_string()),
                );
                changed = true;
            }
            background_update = Some(background.to_string());
        }
        if let Some(theme) = patch.get("homeTheme").and_then(value_str) {
            if preset.get("homeTheme").and_then(value_str) != Some(theme) {
                preset.insert("homeTheme".to_string(), Value::String(theme.to_string()));
                changed = true;
            }
            theme_update = Some(theme.to_string());
        }
        let profile = patch
            .get("profile")
            .or_else(|| patch.get("secretarySkinId"))
            .and_then(value_str);
        if let Some(profile) = profile {
            if preset.get("profile").and_then(value_str) != Some(profile) {
                preset.insert("profile".to_string(), Value::String(profile.to_string()));
                changed = true;
            }
            profile_update = Some(profile.to_string());
        }
        let profile_inst = patch
            .get("profileInst")
            .or_else(|| patch.get("secretaryCharInstId"))
            .and_then(value_i64);
        if let Some(inst_id) = profile_inst {
            if preset.get("profileInst").and_then(value_i64) != Some(inst_id) {
                preset.insert("profileInst".to_string(), Value::from(inst_id));
                changed = true;
            }
            secretary_update = char_id_of_inst(state, inst_id);
        }
        if let Some(slots) = patch.get("slots") {
            if slots.is_array() {
                if preset.get("slots") != Some(slots) {
                    preset.insert("slots".to_string(), slots.clone());
                    changed = true;
                }
            }
        }
    }

    if changed {
        state.set_value(&["charRotation"], rotation)?;
    }
    if let Some(background) = background_update {
        if state.get_str(&["background", "selected"]).as_deref() != Some(&background) {
            state.set_value(
                &["background", "selected"],
                Value::String(background),
            )?;
            changed = true;
        }
    }
    if let Some(theme) = theme_update {
        if state.get_str(&["homeTheme", "selected"]).as_deref() != Some(&theme) {
            state.set_value(&["homeTheme", "selected"], Value::String(theme))?;
            changed = true;
        }
    }
    if let Some(profile) = profile_update {
        if state
            .get_str(&["status", "secretarySkinId"])
            .as_deref()
            != Some(&profile)
        {
            state.set_value(
                &["status", "secretarySkinId"],
                Value::String(profile),
            )?;
            changed = true;
        }
    }
    if let Some(secretary) = secretary_update {
        if state.get_str(&["status", "secretary"]).as_deref() != Some(&secretary) {
            state.set_value(
                &["status", "secretary"],
                Value::String(secretary),
            )?;
            changed = true;
        }
    }
    Ok(changed)
}
