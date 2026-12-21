use dtnext_data::{Package, Record};
use dtnext_rules_core::character::{SKINS_CONTAINER, SKIN_TABLE, GAME_DATA_CLASS, GAME_DATA_TABLE};
use dtnext_state::{ObjectRow, PlayerState};
use serde_json::{json, Map, Value};

use crate::home::{appearance_package, validate_background, validate_theme};
use crate::RuleError;

pub const DEFAULT_PRESET_NAME: &str = "未命名界面配置";
pub const DEFAULT_BACKGROUND: &str = "bg_rhodes_day";
pub const DEFAULT_THEME: &str = "tm_rhodes_day";

const PRESET_NAME: i64 = 1;
const HOME_BACKGROUND: i64 = 2;
const HOME_THEME: i64 = 4;
const PRESET_SECRETARY: i64 = 8;
const PRESET_SLOTS: i64 = 16;
const ALL_FLAGS: i64 = PRESET_NAME | HOME_BACKGROUND | HOME_THEME | PRESET_SECRETARY | PRESET_SLOTS;
const PRESET_NAME_MAX_UTF16: usize = 14;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RotationUpdateOutcome {
    pub changed: bool,
    /// ExaminResultType：0=SUCCESS，1=INVALID_LENGTH。
    pub result: i64,
}

fn game_consts(package: &Package) -> Result<Record<'_>, RuleError> {
    package
        .root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)
        .ok_or_else(|| RuleError::internal("缺少界面配置常量"))
}

fn limit(package: &Package, field: &str) -> Result<usize, RuleError> {
    game_consts(package)?
        .i64(field)
        .filter(|value| *value > 0)
        .and_then(|value| usize::try_from(value).ok())
        .ok_or_else(|| RuleError::internal(format!("界面配置上限无效：{field}")))
}

fn const_string<'a>(data: Record<'a>, field: &str) -> Result<&'a str, RuleError> {
    data.str(field)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| RuleError::internal(format!("缺少默认界面配置：{field}")))
}

fn rotation_value(state: &mut PlayerState) -> Result<Map<String, Value>, RuleError> {
    match state.get(&["charRotation"]) {
        Some(Value::Object(rotation)) => Ok(rotation),
        None if !state.contains(&["charRotation"]) => Ok(Map::new()),
        _ => Err(RuleError::internal("charRotation 存档必须是对象")),
    }
}

fn preset_map(rotation: &mut Map<String, Value>) -> Result<&mut Map<String, Value>, RuleError> {
    rotation.entry("preset")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or_else(|| RuleError::internal("界面配置预设表必须是对象"))
}

fn next_preset_id(presets: &Map<String, Value>) -> Result<String, RuleError> {
    let max = presets
        .keys()
        .filter_map(|key| key.parse::<i64>().ok())
        .filter(|id| *id > 0)
        .max()
        .unwrap_or(0);
    max.checked_add(1)
        .map(|id| id.to_string())
        .ok_or_else(|| RuleError::bad_request("界面配置预设编号已耗尽"))
}

fn bool_value(value: &Value, field: &str) -> Result<bool, RuleError> {
    match value {
        Value::Bool(value) => Ok(*value),
        Value::Number(_) if value.as_i64() == Some(0) => Ok(false),
        Value::Number(_) if value.as_i64() == Some(1) => Ok(true),
        _ => Err(RuleError::bad_request(format!(
            "{field} 必须是布尔值或 0/1"
        ))),
    }
}

fn string_field<'a>(object: &'a Map<String, Value>, field: &str) -> Result<&'a str, RuleError> {
    object
        .get(field)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| RuleError::bad_request(format!("{field} 必须是非空字符串")))
}

fn alias_value<'a>(object: &'a Map<String, Value>, field: &str, alias: &str) -> Option<&'a Value> {
    object
        .get(field)
        .filter(|value| !value.is_null())
        .or_else(|| object.get(alias).filter(|value| !value.is_null()))
}

struct OwnedAppearance<'a> {
    package: &'a Package,
    state: &'a mut PlayerState,
}

struct ValidatedProfile {
    skin_id: String,
    char_id: String,
    inst_id: i64,
    special: bool,
}

pub(crate) fn secretary_profile(
    state: &mut PlayerState,
    package: &Package,
    inst_id: i64,
    skin_id: &str,
) -> Result<String, RuleError> {
    let mut appearance = OwnedAppearance::read(state, package)?;
    let profile = appearance.profile(skin_id, Some(inst_id), None, false)?;
    Ok(profile.char_id)
}

pub(crate) fn validate_owned_appearance(
    state: &mut PlayerState,
    package: &Package,
    char_id: &str,
    skin_id: &str,
) -> Result<(), RuleError> {
    OwnedAppearance::read(state, package)?.profile(skin_id, None, Some(char_id), false)?;
    Ok(())
}

impl<'a> OwnedAppearance<'a> {
    fn read(state: &'a mut PlayerState, package: &'a Package) -> Result<Self, RuleError> {
        if state.object_row(&["skin", "characterSkins"]).is_some_and(|row| !row.is_object()) {
            return Err(RuleError::internal("皮肤拥有记录必须是对象"));
        }
        Ok(Self { package, state })
    }

    fn profile(
        &mut self,
        skin_id: &str,
        inst_hint: Option<i64>,
        expected_char: Option<&str>,
        special: bool,
    ) -> Result<ValidatedProfile, RuleError> {
        let skin = self.package.record(SKIN_TABLE, SKINS_CONTAINER, skin_id)
            .ok_or_else(|| RuleError::bad_request(format!("未知皮肤：{skin_id}")))?;
        let char_id = skin
            .str("CharId")
            .filter(|id| !id.is_empty())
            .ok_or_else(|| RuleError::internal("皮肤缺少干员归属"))?;
        if expected_char.is_some_and(|expected| expected != char_id) {
            return Err(RuleError::bad_request("皮肤与干员不匹配"));
        }
        let unlocked = skin_id == format!("{char_id}#1")
            || self.state.get_i64(&["skin", "characterSkins", skin_id]).is_some_and(|ts| ts > 0);
        let elite = skin_id == format!("{char_id}#2");
        let allowed = |row: ObjectRow<'_>| {
            // 异格模板仍归属于基础干员实例，精英阶段取对应模板。
            let phase = if row.get_str("charId").as_deref() == Some(char_id) {
                row.get_i64("evolvePhase")
            } else {
                row.member("tmpl")?.member(char_id)?.get_i64("evolvePhase")
            };
            Some(unlocked || (elite && phase.is_some_and(|phase| phase >= 2)))
        };
        let inst_id = if let Some(inst_id) = inst_hint {
            let accessible = self.state
                .object_row(&["troop", "chars", &inst_id.to_string()])
                .and_then(allowed)
                .ok_or_else(|| RuleError::bad_request("助理干员实例不存在或与皮肤不匹配"))?;
            if !accessible {
                return Err(RuleError::bad_request("助理皮肤尚未解锁"));
            }
            inst_id
        } else {
            self.state.object_rows(&["troop", "chars"])
                .ok_or_else(|| RuleError::bad_request("缺少玩家干员记录"))?
                .filter_map(|(id, row)| {
                    let inst_id = id.parse::<i64>().ok().filter(|id| *id > 0)?;
                    allowed(row)?.then_some(inst_id)
                })
                .min()
                .ok_or_else(|| RuleError::bad_request("未拥有该干员或皮肤尚未解锁"))?
        };
        Ok(ValidatedProfile {
            skin_id: skin_id.to_string(),
            char_id: char_id.to_string(),
            inst_id,
            special,
        })
    }

    fn validate_slot(&mut self, slot: &Value) -> Result<Option<bool>, RuleError> {
        let slot = slot.as_object()
            .ok_or_else(|| RuleError::bad_request("轮换皮肤条目必须是对象"))?;
        let char_id = string_field(slot, "charId")?;
        let skin_id = string_field(slot, "skinId")?;
        self.profile(skin_id, None, Some(char_id), false)?;
        slot.get("skinSp").map(|value| bool_value(value, "skinSp")).transpose()
    }

    fn validate_slots(&mut self, value: &Value, max_slots: usize) -> Result<(), RuleError> {
        for slot in rotation_slots(value, max_slots)? {
            self.validate_slot(slot)?;
        }
        Ok(())
    }

    fn preset_profile(
        &mut self,
        skin_id: &str,
        inst: Option<&Value>,
        special: Option<&Value>,
    ) -> Result<ValidatedProfile, RuleError> {
        let inst = inst.filter(|value| !value.is_null()).map(|value| {
            value.as_i64().or_else(|| value.as_str()?.parse().ok())
                .filter(|id| *id > 0)
                .ok_or_else(|| RuleError::bad_request("profileInst 必须是有效干员实例编号"))
        }).transpose()?;
        let special = special.map(|value| bool_value(value, "profileSp")).transpose()?.unwrap_or(false);
        self.profile(skin_id, inst, None, special)
    }

    // V080 预设不含秘书，只有旧档显式指定时才覆盖全局秘书。
    fn saved_profile(&mut self, preset: &Map<String, Value>) -> Result<Option<ValidatedProfile>, RuleError> {
        if preset.get("profile").is_none_or(Value::is_null) {
            return Ok(None);
        }
        self.preset_profile(
            string_field(preset, "profile")?, preset.get("profileInst"), preset.get("profileSp"),
        ).map(Some)
    }
}

fn rotation_slots(value: &Value, max_slots: usize) -> Result<&[Value], RuleError> {
    let slots = value.as_array().ok_or_else(|| RuleError::bad_request("slots 必须是数组"))?;
    if slots.len() > max_slots {
        return Err(RuleError::bad_request("轮换皮肤列表超过上限"));
    }
    Ok(slots)
}

fn apply_selected(
    state: &mut PlayerState,
    background: Option<&str>,
    theme: Option<&str>,
    profile: Option<&ValidatedProfile>,
) -> Result<bool, RuleError> {
    let mut changed = false;
    if let Some(id) = background {
        changed |= state.set_value(&["background", "selected"], Value::String(id.to_string()))?;
    }
    if let Some(id) = theme {
        changed |= state.set_value(&["homeTheme", "selected"], Value::String(id.to_string()))?;
    }
    if let Some(profile) = profile {
        changed |= state.set_value(
            &["status", "secretarySkinId"],
            Value::String(profile.skin_id.clone()),
        )?;
        changed |= state.set_value(
            &["status", "secretary"],
            Value::String(profile.char_id.clone()),
        )?;
        // 缺键在原生 bool 中即为 false；普通切换不平白补一个默认键。
        if profile.special || state.contains(&["status", "secretarySkinSp"]) {
            changed |=
                state.set_value(&["status", "secretarySkinSp"], Value::Bool(profile.special))?;
        }
    }
    Ok(changed)
}

pub fn set_current(
    state: &mut PlayerState,
    package: Option<&Package>,
    preset_id: &str,
) -> Result<bool, RuleError> {
    let mut rotation = rotation_value(state)?;
    let Some(value) = rotation.get("preset").and_then(|map| map.get(preset_id)) else {
        return Ok(false);
    };
    let preset = value
        .as_object()
        .ok_or_else(|| RuleError::bad_request("界面配置预设必须是对象"))?;
    let package = appearance_package(package)?;
    let background = string_field(preset, "background")?.to_string();
    let theme = string_field(preset, "homeTheme")?.to_string();
    validate_background(state, package, &background)?;
    validate_theme(state, package, &theme)?;
    let mut catalog = OwnedAppearance::read(state, package)?;
    let profile = catalog.saved_profile(preset)?;
    let slots = preset
        .get("slots")
        .ok_or_else(|| RuleError::bad_request("缺少轮换皮肤列表"))?;
    catalog.validate_slots(slots, limit(package, "CharRotationSkinListMaxCnt")?)?;
    rotation.insert("current".into(), Value::from(preset_id));
    let changed = state.set_value(&["charRotation"], Value::Object(rotation))?;
    Ok(apply_selected(state, Some(&background), Some(&theme), profile.as_ref())? || changed)
}

/// 开启时客户端本地抽取预设；关闭时固定到客户端当时展示的实例。
pub fn set_preset_random(
    state: &mut PlayerState,
    package: Option<&Package>,
    enabled: bool,
    preset_id: &str,
) -> Result<(), RuleError> {
    if !enabled && !preset_id.is_empty() {
        if !state.contains(&["charRotation", "preset", preset_id]) {
            return Err(RuleError::bad_request("未知界面配置预设"));
        }
        set_current(state, package, preset_id)?;
    }
    state.set_value(&["charRotation", "presetRandomized"], Value::Bool(enabled))?;
    Ok(())
}

fn find_compatible_preset(
    presets: &Map<String, Value>,
    background: &str,
    theme: &str,
    mut valid: impl FnMut(&Map<String, Value>) -> bool,
) -> Option<String> {
    presets
        .iter()
        .filter_map(|(id, preset)| {
            let preset = preset.as_object()?;
            let id_num = id.parse::<u64>().ok().filter(|n| *n > 0)?;
            (preset.get("background").and_then(Value::as_str) == Some(background)
                && preset.get("homeTheme").and_then(Value::as_str) == Some(theme)
                && valid(preset))
                .then_some((id_num, id))
        })
        .min()
        .map(|(_, id)| id.clone())
}

// PC 从当前预设初始化背景、主题和助理编辑器。修复悬空引用时应保留现有外观。
pub(crate) fn initialize_preset(state: &mut PlayerState, package: &Package) -> Result<(), RuleError> {
    crate::onboarding::recover_appearance(state, package)?;
    if state.get_str(&["charRotation", "current"]).is_some_and(|id| {
        !id.is_empty() && state.object_len(&["charRotation", "preset", &id]).is_some()
    }) {
        return Ok(());
    }
    let Ok(mut rotation) = rotation_value(state) else {
        return Ok(());
    };
    let Ok(presets) = preset_map(&mut rotation) else {
        return Ok(());
    };
    let (Some(background), Some(theme), Some(char_id), Some(skin_id)) = (
        state.get_str(&["background", "selected"]),
        state.get_str(&["homeTheme", "selected"]),
        state.get_str(&["status", "secretary"]),
        state.get_str(&["status", "secretarySkinId"]),
    ) else {
        return Ok(());
    };
    if validate_background(state, package, &background).is_err()
        || validate_theme(state, package, &theme).is_err()
    {
        return Ok(());
    }
    let skin_sp = state.get(&["status", "secretarySkinSp"])
        .and_then(|value| bool_value(&value, "secretarySkinSp").ok())
        .unwrap_or(false);
    let Ok(mut catalog) = OwnedAppearance::read(state, package) else {
        return Ok(());
    };
    if catalog.profile(&skin_id, None, Some(&char_id), skin_sp).is_err() {
        return Ok(());
    }
    let compatible = limit(package, "CharRotationSkinListMaxCnt").ok().and_then(|max| {
        find_compatible_preset(presets, &background, &theme, |preset| {
            let profile_matches = catalog.saved_profile(preset).is_ok_and(|profile| {
                profile.is_none_or(|profile| {
                    profile.char_id == char_id && profile.skin_id == skin_id
                        && profile.special == skin_sp
                })
            });
            profile_matches && preset.get("slots")
                .is_some_and(|slots| catalog.validate_slots(slots, max).is_ok())
        })
    });
    let id = if let Some(id) = compatible {
        id
    } else {
        if !presets.is_empty() && !limit(package, "CharRotationPresetMaxCnt")
            .is_ok_and(|max_presets| presets.len() < max_presets)
        {
            return Ok(());
        }
        let Ok(id) = next_preset_id(presets) else {
            return Ok(());
        };
        let name = game_consts(package)
            .and_then(|data| const_string(data, "DefaultCrpresetName"))
            .unwrap_or(DEFAULT_PRESET_NAME);
        let slots = json!([{ "charId": char_id, "skinId": skin_id, "skinSp": skin_sp }]);
        presets.insert(
            id.clone(),
            json!({ "name": name, "background": background, "homeTheme": theme, "slots": slots }),
        );
        id
    };
    rotation.insert("current".into(), Value::String(id));
    if !rotation.contains_key("presetRandomized") && !rotation.contains_key("presetRandom") {
        rotation.insert("presetRandomized".into(), Value::Bool(false));
    }
    state.set_value(&["charRotation"], Value::Object(rotation))?;
    Ok(())
}

pub fn create_preset(
    state: &mut PlayerState,
    package: Option<&Package>,
) -> Result<String, RuleError> {
    let mut rotation = rotation_value(state)?;
    let package = appearance_package(package)?;
    let max_presets = limit(package, "CharRotationPresetMaxCnt")?;
    let presets = preset_map(&mut rotation)?;
    if presets.len() >= max_presets {
        return Err(RuleError::bad_request("界面配置预设数量已达上限"));
    }
    let inst_id = next_preset_id(presets)?;
    let data = game_consts(package)?;
    let name = const_string(data, "DefaultCrpresetName")?;
    let background = const_string(data, "DefaultCrpresetBgid")?;
    let theme = const_string(data, "DefaultCrpresetThemeId")?;
    let profile_id = const_string(data, "DefaultCrpresetCharSkinId")?;
    let char_id = const_string(data, "DefaultCrpresetCharId")?;
    validate_background(state, package, background)?;
    validate_theme(state, package, theme)?;
    let mut catalog = OwnedAppearance::read(state, package)?;
    let profile = catalog.profile(profile_id, None, Some(char_id), false)?;
    presets.insert(
        inst_id.clone(),
        json!({
            "name": name, "background": background, "homeTheme": theme,
            "profile": profile.skin_id, "profileInst": profile.inst_id, "profileSp": false,
            "slots": [{"charId": char_id, "skinId": profile_id, "skinSp": false}],
        }),
    );
    state.set_value(&["charRotation"], Value::Object(rotation))?;
    Ok(inst_id)
}

pub fn delete_preset(state: &mut PlayerState, preset_id: &str) -> Result<bool, RuleError> {
    let path = ["charRotation", "preset", preset_id];
    if state.get_str(&["charRotation", "current"]).as_deref() == Some(preset_id)
        && state.contains(&path)
    {
        return Err(RuleError::bad_request("不能删除正在使用的界面配置"));
    }
    Ok(state.remove_value_with_delta(&path)?)
}

pub fn update_preset(
    state: &mut PlayerState,
    package: Option<&Package>,
    preset_id: &str,
    flag: i64,
    data: &Value,
) -> Result<RotationUpdateOutcome, RuleError> {
    if flag & !ALL_FLAGS != 0 {
        return Err(RuleError::bad_request("无效的界面配置更新标志"));
    }
    let patch = data
        .as_object()
        .ok_or_else(|| RuleError::bad_request("data 必须是对象"))?;
    let mut rotation = rotation_value(state)?;
    let is_current = rotation.get("current").and_then(Value::as_str) == Some(preset_id);
    let original = rotation
        .get_mut("preset")
        .and_then(|presets| presets.get_mut(preset_id))
        .and_then(Value::as_object_mut)
        .ok_or_else(|| RuleError::bad_request(format!("未知界面配置预设：{preset_id}")))?;
    let mut preset = original.clone();
    if flag & PRESET_NAME != 0 {
        let name = patch
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| RuleError::bad_request("name 必须是字符串"))?;
        if name.encode_utf16().count() > PRESET_NAME_MAX_UTF16 {
            return Ok(RotationUpdateOutcome {
                changed: false,
                result: 1,
            });
        }
        preset.insert("name".to_string(), Value::String(name.to_string()));
    }
    let mut background = None;
    let mut theme = None;
    let mut profile = None;
    if flag & HOME_BACKGROUND != 0 {
        let id = string_field(patch, "background")?;
        validate_background(state, appearance_package(package)?, id)?;
        preset.insert("background".into(), Value::from(id));
        background = Some(id);
    }
    if flag & HOME_THEME != 0 {
        let id = string_field(patch, "homeTheme")?;
        validate_theme(state, appearance_package(package)?, id)?;
        preset.insert("homeTheme".into(), Value::from(id));
        theme = Some(id);
    }
    if flag & (PRESET_SECRETARY | PRESET_SLOTS) != 0 {
        let package = appearance_package(package)?;
        let mut catalog = OwnedAppearance::read(state, package)?;
        if flag & PRESET_SECRETARY != 0 {
            let skin = alias_value(patch, "profile", "secretarySkinId")
                .or_else(|| preset.get("profile"))
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
                .ok_or_else(|| RuleError::bad_request("profile 必须是非空字符串"))?;
            let requested_inst = alias_value(patch, "profileInst", "secretaryCharInstId");
            let skin_changed = preset.get("profile").and_then(Value::as_str) != Some(skin);
            let requested_sp = alias_value(patch, "profileSp", "secretaryShowSpDynIllust");
            let selected = catalog.preset_profile(
                skin,
                requested_inst.or_else(|| preset.get("profileInst").filter(|_| !skin_changed)),
                requested_sp.or_else(|| preset.get("profileSp")),
            )?;
            preset.insert(
                "profile".to_string(),
                Value::String(selected.skin_id.clone()),
            );
            if requested_inst.is_some() || preset.contains_key("profileInst") {
                preset.insert("profileInst".to_string(), Value::from(selected.inst_id));
            }
            if requested_sp.is_some() {
                preset.insert("profileSp".to_string(), Value::Bool(selected.special));
            }
            profile = Some(selected);
        }
        if flag & PRESET_SLOTS != 0 {
            let value = patch
                .get("slots")
                .ok_or_else(|| RuleError::bad_request("缺少 slots"))?;
            let mut slots = rotation_slots(value, limit(package, "CharRotationSkinListMaxCnt")?)?.to_vec();
            for slot in &mut slots {
                if let Some(special) = catalog.validate_slot(slot)? {
                    slot["skinSp"] = Value::Bool(special);
                }
            }
            preset.insert("slots".to_string(), Value::Array(slots));
        }
    }
    let mut changed = preset != *original;
    if changed {
        *original = preset;
        state.set_value(&["charRotation"], Value::Object(rotation))?;
    }
    if is_current {
        changed |= apply_selected(state, background, theme, profile.as_ref())?;
    }
    Ok(RotationUpdateOutcome { changed, result: 0 })
}
