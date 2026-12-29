//! PC 2.8.01 的 IL2CPP 常量。部分 FBO schema 按声明次序编号，或缺少新增成员。
use std::collections::BTreeMap;

pub const ACTIVITY_TYPE: &str = "enum__Torappu_ActivityType";
pub const GACHA_RULE_TYPE: &str = "enum__Torappu_GachaRuleType";
pub const ITEM_TYPE: &str = "enum__Torappu_ItemType";
pub const ITEM_CLASSIFY_TYPE: &str = "enum__Torappu_ItemClassifyType";
pub const MISSION_TYPE: &str = "enum__Torappu_MissionType";
pub const PLAYER_BATTLE_RANK: &str = "enum__Torappu_PlayerBattleRank";
pub const PROFESSION_CATEGORY: &str = "enum__Torappu_ProfessionCategory";
pub const PROFESSION_ID: &str = "enum__Torappu_ProfessionID";
pub const STAGE_DROP_TYPE: &str = "enum__Torappu_StageDropType";
pub const STAGE_TYPE: &str = "enum__Torappu_StageType";
pub const VOICE_LANG: &str = "enum__Torappu_VoiceLangType";
pub const AUTOCHESS_MODE: &str = "enum__Torappu_ActAutoChessModeType";
pub const AUTOCHESS_DIFFICULTY: &str = "enum__Torappu_ActAutoChessModeDifficultyType";
pub const AUTOCHESS_PERIOD: &str = "enum__Torappu_AutoChessPeriodType";

// 自定义内容 v1 按此顺序从 1 编号，原生 ProfessionID 从 0 编号。
const PROFESSIONS: &[&str] = &[
    "WARRIOR", "SNIPER", "TANK", "MEDIC", "SUPPORT", "CASTER", "SPECIAL", "TOKEN", "TRAP",
    "PIONEER",
];

pub fn profession_name(mask: i64) -> Option<&'static str> {
    let mask = u64::try_from(mask).ok()?;
    if !mask.is_power_of_two() {
        return None;
    }
    PROFESSIONS.get(mask.trailing_zeros() as usize).copied()
}

pub(crate) fn custom_profession(value: &serde_json::Value) -> Option<i64> {
    let index = match value.as_str() {
        Some("NONE") => return Some(0),
        Some(name) => PROFESSIONS.iter().position(|&job| job == name)?,
        None => match usize::try_from(value.as_u64()?).ok()? {
            0 => return Some(0),
            n if n <= PROFESSIONS.len() => n - 1,
            _ => return None,
        },
    };
    Some(1 << index)
}

pub const ROOM_TYPE_FUNCTIONAL: i64 = 11902;
const ROOMS: &[(&str, i64)] = &[
    ("NONE", 0),
    ("CONTROL", 1),
    ("POWER", 2),
    ("MANUFACTURE", 4),
    ("SHOP", 8),
    ("DORMITORY", 16),
    ("MEETING", 32),
    ("HIRE", 64),
    ("ELEVATOR", 128),
    ("CORRIDOR", 256),
    ("TRADING", 512),
    ("WORKSHOP", 1024),
    ("TRAINING", 2048),
    ("PRIVATE", 4096),
    ("RECYCLE", 8192),
    ("FUNCTIONAL", ROOM_TYPE_FUNCTIONAL),
    ("ALL", 16383),
];

pub fn room_type_flag(name: &str) -> Option<i64> {
    ROOMS
        .iter()
        .find(|(room, _)| *room == name)
        .map(|&(_, flag)| flag)
}

/// 打包和加载既有发布共用同一份筛选与修正。
pub fn retain_enum(name: &str, members: &mut BTreeMap<String, i64>) -> bool {
    // 旧活动 sandbox_table 只保留 JSON。常驻表的相似类型有独立编号。
    // 卫戍协议的 BuffInfoData 已移除 countType，effectCounterType 属于另一个字段。
    if matches!(
        name,
        "enum__Torappu_SandboxBuildingItemType"
            | "enum__Torappu_SandboxCraftItemType"
            | "enum__Torappu_SandboxDailyDescTemplateType"
            | "enum__Torappu_SandboxEnemyRushType"
            | "enum__Torappu_SandboxEventChoiceType"
            | "enum__Torappu_SandboxEventType"
            | "enum__Torappu_SandboxItemType"
            | "enum__Torappu_SandboxNodeType"
            | "enum__Torappu_SandboxRewardTrapDropType"
            | "enum__Torappu_SandboxWeatherType"
            | "enum__Torappu_AutoChessCountType"
    ) {
        return false;
    }
    normalize(name, members);
    true
}

fn normalize(name: &str, members: &mut BTreeMap<String, i64>) {
    let updates: &[(&str, i64)] = match name {
        PROFESSION_CATEGORY | PROFESSION_ID => {
            for (index, &job) in PROFESSIONS.iter().enumerate() {
                let value = if name == PROFESSION_ID {
                    index as i64
                } else {
                    1 << index
                };
                members.insert(job.into(), value);
            }
            if name == PROFESSION_CATEGORY {
                members.insert("NONE".into(), 0);
            }
            return;
        }
        ACTIVITY_TYPE => &[
            ("TYPE_ACT54SIDE", 65),
            ("ACT_DP", 66),
            ("REWARD_ONLY", 67),
            ("AUTOCHESS", 68),
            ("TYPE_ACT55SIDE", 69),
            ("ENUM", 70),
        ],
        GACHA_RULE_TYPE => &[("GACHAWITHSPECIFIED6", 12)],
        ITEM_TYPE => &[
            ("LINKAGE_TKT_GACHA", 94),
            ("AUTOCHESS_SKIN", 95),
            ("AUTOCHESS_MISSION_POINT", 96),
            ("OPEN_SERVER_CREDIT", 97),
        ],
        ITEM_CLASSIFY_TYPE => &[("MEMENTO", 4)],
        MISSION_TYPE => &[("GUIDE_V3", 12)],
        "enum__Torappu_BuildingData_RoomType" => ROOMS,
        AUTOCHESS_MODE | AUTOCHESS_DIFFICULTY if members.get("NONE") == Some(&0) => {
            // 2.7.91 的声明从 NONE=0 开始，实际槽位从 NONE=-1 开始。
            for value in members.values_mut() {
                *value -= 1;
            }
            return;
        }
        PLAYER_BATTLE_RANK | "enum__Torappu_ActArchiveCopperType" => {
            if members.get("ERR_ZERO") == Some(&0) {
                members.remove("ERR_ZERO");
            }
            return;
        }
        "enum__Torappu_AbnormalCombo" => &[("ISOLATE", 2), ("NIGHTMARE", 3), ("E_NUM", 4)],
        "enum__Torappu_ActArcadeData_SubModeType" => &[("FISH", 4), ("E_NUM", 5)],
        "enum__Torappu_BattleFunctionDisableMask" => &[("DRAG_UI_CARD", 262144), ("ALL", 524287)],
        "enum__Torappu_PlayerSideMask" => &[("SIDE_C", 8), ("SIDE_D", 16)],
        "enum__Torappu_RoguelikeMoveScrapRangeType" => &[("FULL_ROW_COL", 2)],
        "enum__Torappu_RoguelikeRewardExDropTagSrcType" => &[("ADVENTURER_EXTRA", 11)],
        "enum__Torappu_TemplateMissionBigRewardType" => &[("POINT_REWARD_LIST", 5)],
        "enum__Torappu_UIGuideTarget" => &[
            ("ACT54SIDE_CARD", 57),
            ("ACT_VASEBREAKER", 58),
            ("BUILDING_RECYCLE", 59),
            ("ACT_ARCADE_V2", 60),
            ("OPEN_SERVER_V3", 61),
            ("ARK_NEWS", 62),
        ],
        _ => return,
    };
    for &(member, value) in updates {
        let entry = members.entry(member.into()).or_insert(value);
        if matches!(member, "ENUM" | "E_NUM" | "ALL" | "FUNCTIONAL") {
            *entry = (*entry).max(value);
        }
    }
}
