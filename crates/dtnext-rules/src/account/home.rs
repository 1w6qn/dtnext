//! 主页外观、低电量模式与 NPC 图鉴语音。背景和主题须有解锁时间，仅有解锁条件不足以证明拥有。

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::Value;

use crate::RuleError;

const DISPLAY_META_TABLE: &str = "display_meta_table";
const DISPLAY_META_CLASS: &str = "clz_Torappu_DisplayMetaData";
const HOME_BACKGROUND_FIELD: &str = "HomeBackgroundData";

/// 客户端认可的语音语种白名单（参考实现 `isVoiceLang`）。
pub const VOICE_LANGS: &[&str] = &[
    "NONE",
    "JP",
    "CN_MANDARIN",
    "EN",
    "KR",
    "CN_TOPOLECT",
    "LINKAGE",
    "ITA",
    "GER",
    "RUS",
    "FRE",
    "SPA",
];

fn home_background_data(package: &Package) -> Option<Record<'_>> {
    package
        .root_record(DISPLAY_META_TABLE, DISPLAY_META_CLASS)?
        .table(HOME_BACKGROUND_FIELD)
}

pub(crate) fn starter_appearance(package: &Package) -> Option<(&str, &str)> {
    let data = package.root_record(dtnext_rules_core::character::GAME_DATA_TABLE, dtnext_rules_core::character::GAME_DATA_CLASS)?;
    let bg = data.str("DefaultCrpresetBgid")?;
    let theme = data.str("DefaultCrpresetThemeId")?;
    (background_known(package, bg) && theme_known(package, theme)).then_some((bg, theme))
}

/// A role materialized before its package was available still has the minimal
/// seed's sentinels. Never replace a real selection or an existing unlock.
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

/// 初始化常驻且无条件的基础场景，不改变所选背景或生效时间已有的记录。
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
    for index in 0..rows.len() {
        let Some(row) = rows.table(index) else {
            continue;
        };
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
    let Some(data) = home_background_data(package) else {
        return false;
    };
    let Some(list) = data.list("HomeBgDataList") else {
        return false;
    };
    for index in 0..list.len() {
        let Some(entry) = list.table(index) else {
            continue;
        };
        if entry.str("BgId") == Some(bg_id) {
            return true;
        }
    }
    false
}

pub fn theme_known(package: &Package, theme_id: &str) -> bool {
    let Some(data) = home_background_data(package) else {
        return false;
    };
    let Some(list) = data.list("ThemeList") else {
        return false;
    };
    for index in 0..list.len() {
        let Some(entry) = list.table(index) else {
            continue;
        };
        if entry.str("Id") == Some(theme_id) {
            return true;
        }
    }
    false
}

pub fn set_home_theme(
    state: &mut PlayerState,
    package: Option<&Package>,
    theme_id: &str,
) -> Result<bool, RuleError> {
    let known = package
        .map(|pkg| theme_known(pkg, theme_id))
        .unwrap_or(false);
    if !known {
        return Err(RuleError::bad_request(format!("未知主题：{theme_id}")));
    }
    if state
        .get_i64(&["homeTheme", "themes", theme_id, "unlock"])
        .unwrap_or(0)
        <= 0
    {
        return Err(RuleError::bad_request(format!("主题未解锁：{theme_id}")));
    }
    Ok(state.set_value(
        &["homeTheme", "selected"],
        Value::String(theme_id.to_string()),
    )?)
}

pub fn set_background(
    state: &mut PlayerState,
    package: Option<&Package>,
    bg_id: &str,
) -> Result<bool, RuleError> {
    let known = package
        .map(|pkg| background_known(pkg, bg_id))
        .unwrap_or(false);
    if !known {
        return Err(RuleError::bad_request(format!("未知背景：{bg_id}")));
    }
    if state
        .get_i64(&["background", "bgs", bg_id, "unlock"])
        .unwrap_or(0)
        <= 0
    {
        return Err(RuleError::bad_request(format!("背景未解锁：{bg_id}")));
    }
    Ok(state.set_value(
        &["background", "selected"],
        Value::String(bg_id.to_string()),
    )?)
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
        .record(crate::char_ops::CHARACTER_TABLE, "Characters", char_id)
        .is_some()
}

/// /npcAudio/changeLan 的兼容回包字段（0 成功 / 1 非音频 NPC 或该语种不可用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NpcAudioOutcome {
    pub changed: bool,
    pub result: i64,
}

/// NPC 图鉴音频独立于玩家 troop 实例；仅接受该 NPC 实际提供的语种。
pub(crate) fn npc_audio_known(package: &Package, npc_id: &str) -> bool {
    package
        .record("handbook_info_table", "NpcDict", npc_id)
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
    (0..languages.len()).any(|index| {
        languages.table(index).is_some_and(|entry| {
            entry.table("Value").is_some()
                && entry
                    .i64("Key")
                    .and_then(|key| package.enum_name("enum__Torappu_VoiceLangType", key))
                    == Some(voice_lan)
        })
    })
}

/// PlayerNpcWithAudio.voiceLan 的 JSON 别名是 npcShowAudioInfoFlag，区别于 NPCData 的同名布尔开关。
pub fn npc_audio_change_lan(
    state: &mut PlayerState,
    package: Option<&Package>,
    char_id: &str,
    voice_lan: &str,
) -> Result<NpcAudioOutcome, RuleError> {
    let known = package
        .map(|pkg| npc_audio_known(pkg, char_id))
        .unwrap_or(false);
    if !known {
        return Ok(NpcAudioOutcome {
            changed: false,
            result: 1,
        });
    }
    if !VOICE_LANGS.contains(&voice_lan) {
        return Err(RuleError::bad_request(format!("非法语种：{voice_lan}")));
    }
    if !package.is_some_and(|pkg| npc_voice_available(pkg, char_id, voice_lan)) {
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
