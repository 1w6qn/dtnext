// 背景和主题须有解锁时间，仅满足解锁条件不足以证明拥有。

use dtnext_data::{Package, Record};
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER, GAME_DATA_CLASS, GAME_DATA_TABLE};
use dtnext_rules_core::tables::{DISPLAY_META_TABLE, DISPLAY_META_CLASS, HANDBOOK_TABLE};
use dtnext_state::PlayerState;
use serde_json::Value;

use crate::RuleError;

const HOME_BACKGROUND_FIELD: &str = "HomeBackgroundData";

fn home_background_data(package: &Package) -> Option<Record<'_>> {
    package
        .root_record(DISPLAY_META_TABLE, DISPLAY_META_CLASS)?
        .table(HOME_BACKGROUND_FIELD)
}

pub(crate) fn starter_appearance(package: &Package) -> Option<(&str, &str)> {
    let data = package.root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)?;
    let bg = data.str("DefaultCrpresetBgid")?;
    let theme = data.str("DefaultCrpresetThemeId")?;
    (background_known(package, bg) && theme_known(package, theme)).then_some((bg, theme))
}

// 内容包就绪前创建的角色可能留有占位值，只补缺失的选择和解锁记录。
pub(crate) fn initialize_starter_appearance(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let Some((bg, theme)) = starter_appearance(package) else {
        return Ok(());
    };
    for (partition, list, placeholder, id) in [
        ("background", "bgs", "bg_black", bg),
        ("homeTheme", "themes", "default", theme),
    ] {
        let path = [partition, "selected"];
        if state.get_str(&path).as_deref() == Some(placeholder) {
            state.set_value(&path, Value::from(id))?;
        }
        if !state.contains(&[partition, list, id]) {
            state.set_i64(&[partition, list, id, "unlock"], now)?;
        }
    }
    crate::business_card::initialize_default(state, package, now)?;
    initialize_backgrounds(state, package, now)
}

pub(crate) fn initialize_backgrounds(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    if now <= 0 || state.object_len(&["background", "bgs"]).is_none() {
        return Ok(());
    }
    let Some(data) = home_background_data(package) else {
        return Ok(());
    };
    let (Some(rows), Some(limits)) = (data.list("HomeBgDataList"), data.list("BackgroundLimitData"))
    else {
        return Ok(());
    };
    let Some(limited) = (0..limits.len())
        .map(|index| limits.table(index)?.str("Key").filter(|id| !id.is_empty()))
        .collect::<Option<std::collections::HashSet<_>>>()
    else {
        return Ok(());
    };
    for row in rows.records() {
        let Some(id) = row.str("BgId").filter(|id| !id.is_empty()) else {
            continue;
        };
        if row.str("BgType") == Some("BASE")
            && row.i64("BgStartTime") == Some(-1)
            && !row.bool("IsSecret").unwrap_or_default()
            && !row.bool("IsMultiForm").unwrap_or_default()
            && row.string_list("UnlockDesList").is_some_and(|list| list.is_empty())
            && !limited.contains(id)
            && !state.contains(&["background", "bgs", id])
        {
            state.set_i64(&["background", "bgs", id, "unlock"], now)?;
        }
    }
    Ok(())
}

pub fn background_known(package: &Package, bg_id: &str) -> bool {
    home_background_data(package)
        .and_then(|data| data.list("HomeBgDataList")?.find_by_str("BgId", bg_id))
        .is_some()
}

pub fn theme_known(package: &Package, theme_id: &str) -> bool {
    home_background_data(package)
        .and_then(|data| data.list("ThemeList")?.find_by_str("Id", theme_id))
        .is_some()
}

pub(crate) fn appearance_package(package: Option<&Package>) -> Result<&Package, RuleError> {
    package.ok_or_else(|| RuleError::internal("内容包缺失，无法校验界面配置"))
}

pub(crate) fn validate_theme(
    state: &mut PlayerState,
    package: &Package,
    theme_id: &str,
) -> Result<(), RuleError> {
    if !theme_known(package, theme_id) {
        return Err(RuleError::bad_request(format!("未知主题：{theme_id}")));
    }
    if state.get_i64(&["homeTheme", "themes", theme_id, "unlock"]).is_none_or(|ts| ts <= 0) {
        return Err(RuleError::bad_request(format!("主题未解锁：{theme_id}")));
    }
    Ok(())
}

pub(crate) fn validate_background(
    state: &mut PlayerState,
    package: &Package,
    bg_id: &str,
) -> Result<(), RuleError> {
    if !background_known(package, bg_id) {
        return Err(RuleError::bad_request(format!("未知背景：{bg_id}")));
    }
    if state.get_i64(&["background", "bgs", bg_id, "unlock"]).is_none_or(|ts| ts <= 0) {
        return Err(RuleError::bad_request(format!("背景未解锁：{bg_id}")));
    }
    Ok(())
}

pub fn set_home_theme(
    state: &mut PlayerState,
    package: Option<&Package>,
    theme_id: &str,
) -> Result<bool, RuleError> {
    validate_theme(state, appearance_package(package)?, theme_id)?;
    Ok(state.set_value(&["homeTheme", "selected"], Value::from(theme_id))?)
}

pub fn set_background(
    state: &mut PlayerState,
    package: Option<&Package>,
    bg_id: &str,
) -> Result<bool, RuleError> {
    validate_background(state, appearance_package(package)?, bg_id)?;
    Ok(state.set_value(&["background", "selected"], Value::from(bg_id))?)
}

pub fn set_low_power(state: &mut PlayerState, new_value: i64) -> Result<bool, RuleError> {
    if !(0..=1).contains(&new_value) {
        return Err(RuleError::bad_request(format!(
            "低电量模式开关只能是 0/1（收到 {new_value}）"
        )));
    }
    Ok(state.set_i64(&["setting", "perf", "lowPower"], new_value)?)
}

pub fn char_known(package: &Package, char_id: &str) -> bool {
    package
        .record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)
        .is_some()
}

/// /npcAudio/changeLan 的兼容回包字段（0 成功 / 1 非音频 NPC 或该语种不可用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NpcAudioOutcome {
    pub changed: bool,
    pub result: i64,
}

pub(crate) fn npc_audio_known(package: &Package, npc_id: &str) -> bool {
    package
        .record(HANDBOOK_TABLE, "NpcDict", npc_id)
        .is_some_and(|npc| {
            npc.str("NpcId") == Some(npc_id) && npc.bool("NpcShowAudioInfoFlag") == Some(true)
        })
}

pub(crate) fn npc_voice_available(package: &Package, npc_id: &str, voice_lan: &str) -> bool {
    let Some(languages) = package
        .record("charword_table", "VoiceLangDict", npc_id)
        .and_then(|data| data.list("VoiceLangInfoDataDict"))
    else {
        return false;
    };
    languages.records().any(|entry| {
        entry.table("Value").is_some()
            && entry
                .i64("Key")
                .and_then(|key| package.enum_name(dtnext_data::enums::VOICE_LANG, key))
                == Some(voice_lan)
    })
}

/// PlayerNpcWithAudio.voiceLan 的 JSON 别名是 npcShowAudioInfoFlag，区别于 NPCData 的同名布尔开关。
pub fn npc_audio_change_lan(
    state: &mut PlayerState,
    package: Option<&Package>,
    char_id: &str,
    voice_lan: &str,
) -> Result<NpcAudioOutcome, RuleError> {
    let Some(package) = package.filter(|pkg| npc_audio_known(pkg, char_id)) else {
        return Ok(NpcAudioOutcome {
            changed: false,
            result: 1,
        });
    };
    if package.enum_value(dtnext_data::enums::VOICE_LANG, voice_lan).is_none() {
        return Err(RuleError::bad_request(format!("非法语种：{voice_lan}")));
    }
    if !npc_voice_available(package, char_id, voice_lan) {
        return Ok(NpcAudioOutcome {
            changed: false,
            result: 1,
        });
    }
    let changed = state.set_value(
        &["npcAudio", char_id, "npcShowAudioInfoFlag"],
        Value::String(voice_lan.to_string()),
    )?;
    Ok(NpcAudioOutcome { changed, result: 0 })
}
