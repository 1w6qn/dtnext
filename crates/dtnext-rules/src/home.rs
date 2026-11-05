//! 主页/背景/低电量/家具音效语言设置四个端点，语义按参考实现
//! `D:/develop/DoctorateTs/app/game/modules/home/home-manager.ts`：
//!
//! - setBackground：背景 id 必须在 `display_meta_table.homeBackgroundData.homeBgDataList[].bgId`；
//! - setHomeTheme：主题 id 必须在 `...homeBackgroundData.themeList[].id`；
//! - setLowPower：直接写 `setting.perf.lowPower`（客户端只发 0/1，越界由契约 check 拦成 400）；
//! - changeLan：干员 id 不在 character_table 时返回业务结果 1（参考实现返回 false 后包成 result:1），
//!   语种不在客户端白名单里 400，成功后写 `npcAudio[id].npcShowAudioInfoFlag`。
//!
//! 与参考实现的偏离：任务事件（如设置背景触发的任务进度）不实现；`npcAudio` 缺条目时只补
//! `npcShowAudioInfoFlag`（旧实现的 `voiceLan` 字段在 2.7 客户端已不存在）。

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::Value;

use crate::RuleError;

/// display_meta_table 的顶层类名（FlatBuffers 根记录）。
const DISPLAY_META_TABLE: &str = "display_meta_table";
const DISPLAY_META_CLASS: &str = "clz_Torappu_DisplayMetaData";
/// 主页数据容器字段。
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

/// 主页显示数据（背景/主题白名单）。
fn home_background_data(package: &Package) -> Option<Record<'_>> {
    package
        .root_record(DISPLAY_META_TABLE, DISPLAY_META_CLASS)?
        .table(HOME_BACKGROUND_FIELD)
}

/// 背景 id 是否在官方 `homeBgDataList[].bgId` 里。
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

/// 主题 id 是否在官方 `themeList[].id` 里。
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

/// /homeTheme/change：写 `homeTheme.selected`。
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
    Ok(state.set_value(&["homeTheme", "selected"], Value::String(theme_id.to_string()))?)
}

/// /background/setBackground：写 `background.selected`。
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
    Ok(state.set_value(&["background", "selected"], Value::String(bg_id.to_string()))?)
}

/// /setting/perf/setLowPower：写 `setting.perf.lowPower`。
pub fn set_low_power(state: &mut PlayerState, new_value: i64) -> Result<bool, RuleError> {
    if !(0..=1).contains(&new_value) {
        return Err(RuleError::bad_request(format!(
            "低电量模式开关只能是 0/1（收到 {new_value}）"
        )));
    }
    Ok(state.set_i64(&["setting", "perf", "lowPower"], new_value)?)
}

/// 干员 id 是否在 character_table.Characters 里。
pub fn char_known(package: &Package, char_id: &str) -> bool {
    package
        .record(crate::char_ops::CHARACTER_TABLE, "Characters", char_id)
        .is_some()
}

/// /npcAudio/changeLan 的结果：`result` 是回包字段（0 成功 / 1 未知干员）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NpcAudioOutcome {
    pub changed: bool,
    pub result: i64,
}

/// /npcAudio/changeLan：校验干员与语种后写 `npcAudio[id].npcShowAudioInfoFlag`。
pub fn npc_audio_change_lan(
    state: &mut PlayerState,
    package: Option<&Package>,
    char_id: &str,
    voice_lan: &str,
) -> Result<NpcAudioOutcome, RuleError> {
    let known = package
        .map(|pkg| char_known(pkg, char_id))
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
    let changed = state.set_value(
        &["npcAudio", char_id, "npcShowAudioInfoFlag"],
        Value::String(voice_lan.to_string()),
    )?;
    Ok(NpcAudioOutcome {
        changed,
        result: 0,
    })
}
