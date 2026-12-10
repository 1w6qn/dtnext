//! 大厅界面预设：按原生 UpdateFlag 隔离字段组，先校验再写入。
//!
//! 编辑非当前预设只修改预设；切换当前预设时才完整校验并应用外观。

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::RuleError;

pub const DEFAULT_PRESET_NAME: &str = "未命名界面配置";
pub const DEFAULT_BACKGROUND: &str = "bg_rhodes_day";
pub const DEFAULT_THEME: &str = "tm_rhodes_day";
pub const DEFAULT_PROFILE: &str = "char_002_amiya#1";
pub const DEFAULT_PROFILE_INST: i64 = 1;

const PRESET_NAME: i64 = 1;
const HOME_BACKGROUND: i64 = 2;
const HOME_THEME: i64 = 4;
const PRESET_SECRETARY: i64 = 8;
const PRESET_SLOTS: i64 = 16;
const ALL_FLAGS: i64 = 31;
const PRESET_NAME_MAX_UTF16: usize = 14;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RotationUpdateOutcome {
    pub changed: bool,
    /// ExaminResultType：0=SUCCESS，1=INVALID_LENGTH。
    pub result: i64,
}

fn package_required(package: Option<&Package>) -> Result<&Package, RuleError> {
    package.ok_or_else(|| RuleError::internal("内容包缺失，无法校验界面配置"))
}

fn game_consts(package: &Package) -> Result<Record<'_>, RuleError> {
    package
        .root_record("gamedata_const", "clz_Torappu_GameDataConsts")
        .ok_or_else(|| RuleError::internal("缺少界面配置常量"))
}

fn limit(package: &Package, field: &str) -> Result<usize, RuleError> {
    game_consts(package)?
        .i64(field)
        .filter(|value| *value > 0)
        .and_then(|value| usize::try_from(value).ok())
        .ok_or_else(|| RuleError::internal(format!("界面配置上限无效：{field}")))
}

fn const_string(data: Record<'_>, field: &str) -> Result<String, RuleError> {
    data.str(field)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| RuleError::internal(format!("缺少默认界面配置：{field}")))
}

fn rotation_value(state: &mut PlayerState) -> Result<Value, RuleError> {
    match state.get(&["charRotation"]) {
        None => Ok(json!({ "preset": {} })),
        Some(value) if value.is_object() => Ok(value),
        Some(_) => Err(RuleError::internal("charRotation 存档必须是对象")),
    }
}

fn preset_map(rotation: &mut Value) -> Result<&mut Map<String, Value>, RuleError> {
    let root = rotation
        .as_object_mut()
        .ok_or_else(|| RuleError::internal("charRotation 存档必须是对象"))?;
    if !root.contains_key("preset") {
        root.insert("preset".to_string(), Value::Object(Map::new()));
    }
    root.get_mut("preset")
        .and_then(Value::as_object_mut)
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

fn value_i64(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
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

fn validate_background(
    state: &mut PlayerState,
    package: &Package,
    id: &str,
) -> Result<(), RuleError> {
    if !crate::home::background_known(package, id) {
        return Err(RuleError::bad_request(format!("未知背景：{id}")));
    }
    if state
        .get_i64(&["background", "bgs", id, "unlock"])
        .unwrap_or(0)
        <= 0
    {
        return Err(RuleError::bad_request(format!("背景未解锁：{id}")));
    }
    Ok(())
}

fn validate_theme(state: &mut PlayerState, package: &Package, id: &str) -> Result<(), RuleError> {
    if !crate::home::theme_known(package, id) {
        return Err(RuleError::bad_request(format!("未知主题：{id}")));
    }
    if state
        .get_i64(&["homeTheme", "themes", id, "unlock"])
        .unwrap_or(0)
        <= 0
    {
        return Err(RuleError::bad_request(format!("主题未解锁：{id}")));
    }
    Ok(())
}

struct OwnedAppearance<'a> {
    package: &'a Package,
    chars: Map<String, Value>,
    skins: Map<String, Value>,
}

struct ValidatedProfile {
    skin_id: String,
    char_id: String,
    inst_id: i64,
    special: bool,
}

/// 单秘书与轮换预设使用同一套干员、模板和皮肤拥有权校验。
pub(crate) fn secretary_profile(
    state: &mut PlayerState,
    package: &Package,
    inst_id: i64,
    skin_id: &str,
) -> Result<String, RuleError> {
    let appearance = OwnedAppearance::read(state, package)?;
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
    fn read(state: &mut PlayerState, package: &'a Package) -> Result<Self, RuleError> {
        let chars = match state.get(&["troop", "chars"]) {
            Some(Value::Object(chars)) => chars,
            _ => return Err(RuleError::bad_request("缺少玩家干员记录")),
        };
        let skins = match state.get(&["skin", "characterSkins"]) {
            Some(Value::Object(skins)) => skins,
            None => Map::new(),
            _ => return Err(RuleError::internal("皮肤拥有记录必须是对象")),
        };
        Ok(Self {
            package,
            chars,
            skins,
        })
    }

    fn character<'b>(&self, value: &'b Value, char_id: &str) -> Option<&'b Value> {
        if value.get("charId").and_then(Value::as_str) == Some(char_id) {
            Some(value)
        } else {
            // 已解锁并保存的异格模板仍归属于基础干员实例。
            value.get("tmpl")?.get(char_id)
        }
    }

    fn skin_allowed(&self, char: &Value, char_id: &str, skin_id: &str) -> bool {
        skin_id == format!("{char_id}#1")
            || (skin_id == format!("{char_id}#2")
                && char.get("evolvePhase").and_then(Value::as_i64).unwrap_or(0) >= 2)
            || self.skins.get(skin_id).and_then(Value::as_i64).unwrap_or(0) > 0
    }

    fn profile(
        &self,
        skin_id: &str,
        inst_hint: Option<i64>,
        expected_char: Option<&str>,
        special: bool,
    ) -> Result<ValidatedProfile, RuleError> {
        let skin = self
            .package
            .record(
                crate::char_ops::SKIN_TABLE,
                crate::char_ops::SKINS_CONTAINER,
                skin_id,
            )
            .ok_or_else(|| RuleError::bad_request(format!("未知皮肤：{skin_id}")))?;
        let char_id = skin
            .str("CharId")
            .filter(|id| !id.is_empty())
            .ok_or_else(|| RuleError::internal("皮肤缺少干员归属"))?;
        if expected_char.is_some_and(|expected| expected != char_id) {
            return Err(RuleError::bad_request("皮肤与干员不匹配"));
        }
        let inst_id = if let Some(inst_id) = inst_hint {
            let character = self
                .chars
                .get(&inst_id.to_string())
                .and_then(|value| self.character(value, char_id))
                .ok_or_else(|| RuleError::bad_request("助理干员实例不存在或与皮肤不匹配"))?;
            if !self.skin_allowed(character, char_id, skin_id) {
                return Err(RuleError::bad_request("助理皮肤尚未解锁"));
            }
            inst_id
        } else {
            self.chars
                .iter()
                .filter_map(|(id, value)| {
                    let inst_id = id.parse::<i64>().ok().filter(|id| *id > 0)?;
                    let character = self.character(value, char_id)?;
                    self.skin_allowed(character, char_id, skin_id)
                        .then_some(inst_id)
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

    fn slots(&self, value: &Value, max_slots: usize) -> Result<Vec<Value>, RuleError> {
        let slots = value
            .as_array()
            .ok_or_else(|| RuleError::bad_request("slots 必须是数组"))?;
        if slots.len() > max_slots {
            return Err(RuleError::bad_request("轮换皮肤列表超过上限"));
        }
        let mut result = Vec::with_capacity(slots.len());
        for slot in slots {
            let mut slot = slot
                .as_object()
                .cloned()
                .ok_or_else(|| RuleError::bad_request("轮换皮肤条目必须是对象"))?;
            let char_id = string_field(&slot, "charId")?;
            let skin_id = string_field(&slot, "skinId")?;
            let special = slot
                .get("skinSp")
                .map(|value| bool_value(value, "skinSp"))
                .transpose()?
                .unwrap_or(false);
            self.profile(skin_id, None, Some(char_id), special)?;
            // 同一干员的不同皮肤可以同时入列；不按 charId 去重。
            if slot.contains_key("skinSp") {
                slot.insert("skinSp".to_string(), Value::Bool(special));
            }
            result.push(Value::Object(slot));
        }
        Ok(result)
    }
}

fn preset_profile(
    catalog: &OwnedAppearance<'_>,
    preset: &Map<String, Value>,
) -> Result<ValidatedProfile, RuleError> {
    let profile = string_field(preset, "profile")?;
    let inst = preset
        .get("profileInst")
        .filter(|value| !value.is_null())
        .map(|value| {
            value_i64(value)
                .filter(|id| *id > 0)
                .ok_or_else(|| RuleError::bad_request("profileInst 必须是有效干员实例编号"))
        })
        .transpose()?;
    let special = preset
        .get("profileSp")
        .map(|value| bool_value(value, "profileSp"))
        .transpose()?
        .unwrap_or(false);
    catalog.profile(profile, inst, None, special)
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

/// 先完整校验预设，再切换 current 和全局显示；未知 id 保持幂等空操作。
pub fn set_current(
    state: &mut PlayerState,
    package: Option<&Package>,
    preset_id: &str,
) -> Result<bool, RuleError> {
    let mut rotation = rotation_value(state)?;
    let Some(value) = rotation
        .get("preset")
        .and_then(Value::as_object)
        .and_then(|map| map.get(preset_id))
    else {
        return Ok(false);
    };
    let preset = value
        .as_object()
        .ok_or_else(|| RuleError::bad_request("界面配置预设必须是对象"))?;
    let package = package_required(package)?;
    let background = string_field(preset, "background")?.to_string();
    let theme = string_field(preset, "homeTheme")?.to_string();
    validate_background(state, package, &background)?;
    validate_theme(state, package, &theme)?;
    let catalog = OwnedAppearance::read(state, package)?;
    // V080 presets only contain background, theme and slots. Preserve global
    // secretary when applying one; continue honoring explicit older data.
    let profile = preset.get("profile").filter(|value| !value.is_null())
        .map(|_| preset_profile(&catalog, preset)).transpose()?;
    let slots = preset
        .get("slots")
        .ok_or_else(|| RuleError::bad_request("缺少轮换皮肤列表"))?;
    catalog.slots(slots, limit(package, "CharRotationSkinListMaxCnt")?)?;
    rotation
        .as_object_mut()
        .ok_or_else(|| RuleError::internal("charRotation 存档必须是对象"))?
        .insert("current".to_string(), Value::String(preset_id.to_string()));
    let changed = state.set_value(&["charRotation"], rotation)?;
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

/// PC uses the current preset to initialize the home background, theme and
/// assistant editors. Recover a missing/dangling selection without replacing
/// existing presets or changing the player's current appearance.
pub(crate) fn initialize_preset(state: &mut PlayerState, package: &Package) -> Result<(), RuleError> {
    let Ok(mut rotation) = rotation_value(state) else {
        return Ok(());
    };
    let current = rotation.get("current").and_then(Value::as_str).map(str::to_owned);
    let Ok(presets) = preset_map(&mut rotation) else {
        return Ok(());
    };
    if current.as_deref().filter(|id| !id.is_empty())
        .and_then(|id| presets.get(id))
        .is_some_and(Value::is_object)
    {
        return Ok(());
    }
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
    let Ok(catalog) = OwnedAppearance::read(state, package) else {
        return Ok(());
    };
    let skin_sp = state.get(&["status", "secretarySkinSp"])
        .and_then(|value| bool_value(&value, "secretarySkinSp").ok())
        .unwrap_or(false);
    if catalog.profile(&skin_id, None, Some(&char_id), skin_sp).is_err() {
        return Ok(());
    }
    let compatible = limit(package, "CharRotationSkinListMaxCnt").ok().and_then(|max| {
        find_compatible_preset(presets, &background, &theme, |preset| {
            let profile_matches = preset.get("profile").filter(|value| !value.is_null())
                .is_none_or(|_| preset_profile(&catalog, preset).is_ok_and(|profile| {
                    profile.char_id == char_id && profile.skin_id == skin_id
                        && profile.special == skin_sp
                }));
            profile_matches && preset.get("slots")
                .is_some_and(|slots| catalog.slots(slots, max).is_ok())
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
            .unwrap_or_else(|_| DEFAULT_PRESET_NAME.to_owned());
        let slots = json!([{ "charId": char_id, "skinId": skin_id, "skinSp": skin_sp }]);
        presets.insert(
            id.clone(),
            json!({ "name": name, "background": background, "homeTheme": theme, "slots": slots }),
        );
        id
    };
    rotation["current"] = json!(id);
    if rotation.get("presetRandomized").is_none() {
        rotation["presetRandomized"] = Value::Bool(false);
    }
    state.set_value(&["charRotation"], rotation)?;
    Ok(())
}
/// 新建预设使用内容包默认值与玩家实际拥有的干员实例，不切换 current。
pub fn create_preset(
    state: &mut PlayerState,
    package: Option<&Package>,
) -> Result<String, RuleError> {
    let mut rotation = rotation_value(state)?;
    let package = package_required(package)?;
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
    validate_background(state, package, &background)?;
    validate_theme(state, package, &theme)?;
    let catalog = OwnedAppearance::read(state, package)?;
    let profile = catalog.profile(&profile_id, None, Some(&char_id), false)?;
    presets.insert(
        inst_id.clone(),
        json!({
            "name": name, "background": background, "homeTheme": theme,
            "profile": profile.skin_id, "profileInst": profile.inst_id, "profileSp": false,
            "slots": [{"charId": char_id, "skinId": profile_id, "skinSp": false}],
        }),
    );
    state.set_value(&["charRotation"], rotation)?;
    Ok(inst_id)
}

/// 当前预设不能删除；未知预设保持幂等空操作。
pub fn delete_preset(state: &mut PlayerState, preset_id: &str) -> Result<bool, RuleError> {
    let rotation = rotation_value(state)?;
    let exists = rotation
        .get("preset")
        .and_then(Value::as_object)
        .is_some_and(|presets| presets.contains_key(preset_id));
    if !exists {
        return Ok(false);
    }
    if rotation.get("current").and_then(Value::as_str) == Some(preset_id) {
        return Err(RuleError::bad_request("不能删除正在使用的界面配置"));
    }
    Ok(state.remove_value_with_delta(&["charRotation", "preset", preset_id])?)
}

/// 按原生位标志编辑；未选中的字段组即使有默认值也不会被读取或写入。
pub fn update_preset(
    state: &mut PlayerState,
    package: Option<&Package>,
    preset_id: &str,
    flag: i64,
    data: &Value,
) -> Result<RotationUpdateOutcome, RuleError> {
    if flag < 0 || flag & !ALL_FLAGS != 0 {
        return Err(RuleError::bad_request("无效的界面配置更新标志"));
    }
    let patch = data
        .as_object()
        .ok_or_else(|| RuleError::bad_request("data 必须是对象"))?;
    let mut rotation = rotation_value(state)?;
    let original = rotation
        .get("preset")
        .and_then(Value::as_object)
        .and_then(|presets| presets.get(preset_id))
        .and_then(Value::as_object)
        .cloned()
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
        validate_background(state, package_required(package)?, id)?;
        preset.insert("background".to_string(), Value::String(id.to_string()));
        background = Some(id.to_string());
    }
    if flag & HOME_THEME != 0 {
        let id = string_field(patch, "homeTheme")?;
        validate_theme(state, package_required(package)?, id)?;
        preset.insert("homeTheme".to_string(), Value::String(id.to_string()));
        theme = Some(id.to_string());
    }
    if flag & (PRESET_SECRETARY | PRESET_SLOTS) != 0 {
        let package = package_required(package)?;
        let catalog = OwnedAppearance::read(state, package)?;
        if flag & PRESET_SECRETARY != 0 {
            let requested_skin = alias_value(patch, "profile", "secretarySkinId");
            let skin = match requested_skin {
                Some(value) => value
                    .as_str()
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| RuleError::bad_request("profile 必须是非空字符串"))?,
                None => string_field(&preset, "profile")?,
            };
            let requested_inst = alias_value(patch, "profileInst", "secretaryCharInstId");
            let skin_changed = preset.get("profile").and_then(Value::as_str) != Some(skin);
            let hint = requested_inst
                .or_else(|| (!skin_changed).then(|| preset.get("profileInst")).flatten());
            let inst = hint
                .filter(|value| !value.is_null())
                .map(|value| {
                    value_i64(value)
                        .filter(|id| *id > 0)
                        .ok_or_else(|| RuleError::bad_request("profileInst 必须是有效干员实例编号"))
                })
                .transpose()?;
            let requested_sp = alias_value(patch, "profileSp", "secretaryShowSpDynIllust");
            let special = requested_sp
                .or_else(|| preset.get("profileSp"))
                .map(|value| bool_value(value, "profileSp"))
                .transpose()?
                .unwrap_or(false);
            let selected = catalog.profile(skin, inst, None, special)?;
            preset.insert(
                "profile".to_string(),
                Value::String(selected.skin_id.clone()),
            );
            if requested_inst.is_some() || preset.contains_key("profileInst") {
                preset.insert("profileInst".to_string(), Value::from(selected.inst_id));
            }
            if requested_sp.is_some() {
                preset.insert("profileSp".to_string(), Value::Bool(special));
            }
            profile = Some(selected);
        }
        if flag & PRESET_SLOTS != 0 {
            let value = patch
                .get("slots")
                .ok_or_else(|| RuleError::bad_request("缺少 slots"))?;
            let slots = catalog.slots(value, limit(package, "CharRotationSkinListMaxCnt")?)?;
            preset.insert("slots".to_string(), Value::Array(slots));
        }
    }
    // 到此所有内容、拥有权、容量和类型校验都已完成，之前只操作本地克隆。
    let is_current = rotation.get("current").and_then(Value::as_str) == Some(preset_id);
    let mut changed = preset != original;
    if changed {
        preset_map(&mut rotation)?.insert(preset_id.to_string(), Value::Object(preset));
        state.set_value(&["charRotation"], rotation)?;
    }
    if is_current {
        changed |= apply_selected(
            state,
            background.as_deref(),
            theme.as_deref(),
            profile.as_ref(),
        )?;
    }
    Ok(RotationUpdateOutcome { changed, result: 0 })
}
