//! 主页/背景/低电量/NPC 图鉴语音设置，参考路由入口位于
//! `D:/develop/DoctorateTs/app/game/modules/home/home-manager.ts`：
//!
//! - setBackground：背景 id 必须在 `display_meta_table.homeBackgroundData.homeBgDataList[].bgId`，
//!   且玩家 `background.bgs[id].unlock` 为正时间戳；仅有解锁条件的记录不表示已拥有；
//! - setHomeTheme：主题 id 必须在 `...homeBackgroundData.themeList[].id` 且玩家已解锁；
//! - setLowPower：直接写 `setting.perf.lowPower`（客户端只发 0/1，越界由契约 check 拦成 400）；
//! - changeLan：id 必须是图鉴中有音频的 NPC，且该 NPC 的 VoiceLangDict 包含请求语种；
//!   未知 NPC/未提供的语种回 result:1，全局非法语种回 400，成功后写语言枚举的 JSON 字段
//!   `npcAudio[id].npcShowAudioInfoFlag`（此处不是 NPCData 中同名的 bool 展示开关）。
//!
//! 与参考实现的偏离：任务事件（如设置背景触发的任务进度）不实现；`npcAudio` 缺条目时只补
//! `npcShowAudioInfoFlag`。原生 PlayerNpcWithAudio.voiceLan 使用该 JSON 别名，不能另写 voiceLan。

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

/// /background/setBackground：校验内容与玩家解锁记录后写 `background.selected`。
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

/// /npcAudio/changeLan：写入 PlayerNpcWithAudio.voiceLan 的 JSON 别名，保留兼容结果形状。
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
