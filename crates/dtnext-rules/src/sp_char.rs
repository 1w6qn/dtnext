//! 异格干员任务奖励与干员密录解锁（charBuild 收尾切片）。
//!
//! 语义对齐参考实现 D:/develop/DoctorateTs/app/game/modules/character/：
//! - char.ts getSpCharMissionReward：CharMetaTable.spCharMissions[charId][missionId] 存在、
//!   未领取（troop.charMission[charId][missionId] != 2）、EVOLVE_PHASE 条件达标后写 2 并发奖；
//! - troop.ts addonStoryUnlock：HandbookInfoTable.HandbookDict[charId].HandbookAvgList[] 里
//!   StorySetId 命中、持有该干员、UnlockParam（AWAKE/FAVOR）达标后写 troop.addon[charId].story，
//!   并发放 CharStoryUnlock 模板勋章（medal.medals[id] = {id,val:[],fts,rts:-1}）。
//!
//! 内容包结构（FBO 实测）：SpCharMissions / HandbookDict 都是 vec<{Key,Value}> 形式的字典，
//! 嵌套 map 必须逐层遍历；UnlockParam 的 UnlockParam1/2 是字符串字段（精英化阶段/等级、
//! 信赖显示值 0~200）。FAVOR 经 favor_table.FavorFrames 换算为存档内部 favorPoint。

use dtnext_data::{List, Package, Record};
use dtnext_state::PlayerState;
use serde_json::json;

use crate::grant::{grant_rewards, RewardBundle};
use crate::{GrantedItem, RuleError};

/// 异格任务表 / 密录表 / 勋章表 / 信赖表。
pub const CHAR_META_TABLE: &str = "char_meta_table";
pub const CHAR_META_CLASS: &str = "clz_Torappu_CharMetaTable";
pub const HANDBOOK_TABLE: &str = "handbook_info_table";
pub const HANDBOOK_CLASS: &str = "clz_Torappu_HandbookInfoTable";
pub const MEDAL_TABLE: &str = "medal_table";
pub const MEDAL_CLASS: &str = "clz_Torappu_MedalData";
pub const FAVOR_TABLE: &str = "favor_table";
pub const FAVOR_CLASS: &str = "clz_Torappu_FavorTable";
pub const ITEM_TYPE_ENUM: &str = "enum__Torappu_ItemType";
pub const MISSION_COND_ENUM: &str = "enum__Torappu_SpCharMissionCondType";
pub const UNLOCK_TYPE_ENUM: &str = "enum__Torappu_DataUnlockType";
pub const CHAR_STORY_UNLOCK_TEMPLATE: &str = "CharStoryUnlock";
/// 信赖上限兜底（favor_table.MaxFavor 缺省值）。
const DEFAULT_MAX_FAVOR: i64 = 25570;

/// 异格任务领奖结果。
#[derive(Debug, Clone, Default)]
pub struct SpCharMissionOutcome {
    pub items: Vec<GrantedItem>,
    pub changed: bool,
}

/// 读 vec<string>（unlockParam/param 这类字符串数组）。
fn string_list(list: Option<List<'_>>) -> Vec<String> {
    let mut out = Vec::new();
    let Some(list) = list else {
        return out;
    };
    for index in 0..list.len() {
        if let Some(text) = list.str(index) {
            out.push(text.to_string());
        }
    }
    out
}

fn param_i64(params: &[String], index: usize) -> Option<i64> {
    params.get(index)?.trim().parse::<i64>().ok()
}

/// 干员实例（用于条件校验的最小字段）。
#[derive(Debug, Clone, Default)]
struct CharState {
    evolve_phase: i64,
    level: i64,
    favor_point: i64,
}

/// 按 charId 在 troop.chars 里找首个实例（参考实现同样取首个）。
fn find_char(state: &mut PlayerState, char_id: &str) -> Option<CharState> {
    let keys = state.object_keys(&["troop", "chars"])?;
    for key in keys {
        let current = state
            .get_str(&["troop", "chars", key.as_str(), "charId"])
            .unwrap_or_default();
        if current != char_id {
            continue;
        }
        return Some(CharState {
            evolve_phase: state
                .get_i64(&["troop", "chars", key.as_str(), "evolvePhase"])
                .unwrap_or(0),
            level: state
                .get_i64(&["troop", "chars", key.as_str(), "level"])
                .unwrap_or(0),
            favor_point: state
                .get_i64(&["troop", "chars", key.as_str(), "favorPoint"])
                .unwrap_or(0),
        });
    }
    None
}

/// 取异格任务定义（缺失 = None）。
fn sp_char_mission<'a>(
    package: &'a Package,
    char_id: &str,
    mission_id: &str,
) -> Option<Record<'a>> {
    let root = package.root_record(CHAR_META_TABLE, CHAR_META_CLASS)?;
    let list = root.list("SpCharMissions")?;
    for index in 0..list.len() {
        let entry = list.table(index)?;
        if entry.str("Key") != Some(char_id) {
            continue;
        }
        let inner = entry.list("Value")?;
        for inner_index in 0..inner.len() {
            let mission_entry = inner.table(inner_index)?;
            if mission_entry.str("Key") == Some(mission_id) {
                return mission_entry.table("Value");
            }
        }
    }
    None
}

/// 异格任务奖励（ItemBundle 列表）。
fn mission_rewards(package: &Package, mission: &Record) -> Vec<RewardBundle> {
    let mut out = Vec::new();
    let Some(list) = mission.list("Rewards") else {
        return out;
    };
    for index in 0..list.len() {
        let Some(bundle) = list.table(index) else {
            continue;
        };
        let id = bundle.str("Id").unwrap_or("").to_string();
        let count = bundle.i64("Count").unwrap_or(0);
        if id.is_empty() || count <= 0 {
            continue;
        }
        let ty = bundle.i64("Type").unwrap_or(0);
        let item_type = package
            .enum_name(ITEM_TYPE_ENUM, ty)
            .unwrap_or("MATERIAL")
            .to_string();
        out.push(RewardBundle::new(id, count, item_type));
    }
    out
}

/// /charBuild/getSpCharMissionReward。
pub fn get_sp_char_mission_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    char_id: &str,
    mission_id: &str,
) -> Result<SpCharMissionOutcome, RuleError> {
    let Some(mission) = sp_char_mission(package, char_id, mission_id) else {
        return Err(RuleError::bad_request(format!(
            "异格干员任务不存在: {char_id}/{mission_id}"
        )));
    };
    let claimed = state
        .get_i64(&["troop", "charMission", char_id, mission_id])
        .unwrap_or(0);
    if claimed == 2 {
        return Err(RuleError::bad_request(format!(
            "任务奖励已领取: {mission_id}"
        )));
    }
    let cond_type = mission.i64("CondType").unwrap_or(0);
    let cond_name = package
        .enum_name(MISSION_COND_ENUM, cond_type)
        .unwrap_or("NONE");
    if cond_name == "EVOLVE_PHASE" || cond_type == 1 {
        let params = string_list(mission.list("Param"));
        let phase_req = param_i64(&params, 0).unwrap_or(0);
        let level_req = param_i64(&params, 1).unwrap_or(0);
        let Some(character) = find_char(state, char_id) else {
            return Err(RuleError::bad_request(format!("干员不存在: {char_id}")));
        };
        if (character.evolve_phase, character.level) < (phase_req, level_req) {
            return Err(RuleError::bad_request(format!(
                "未满足异格干员任务条件（需精{phase_req} 级{level_req}）: {mission_id}"
            )));
        }
    }
    state.set_i64(&["troop", "charMission", char_id, mission_id], 2)?;
    let rewards = mission_rewards(package, &mission);
    let items = grant_rewards(state, Some(package), now, &rewards)?;
    Ok(SpCharMissionOutcome {
        items,
        changed: true,
    })
}

/// 信赖显示值（0~200）→ 存档内部 favorPoint（favor_table.FavorFrames）。
fn favor_point_for(package: &Package, favor: i64) -> i64 {
    if let Some(root) = package.root_record(FAVOR_TABLE, FAVOR_CLASS) {
        if let Some(frames) = root.list("FavorFrames") {
            for index in 0..frames.len() {
                let Some(frame) = frames.table(index) else {
                    continue;
                };
                let Some(data) = frame.table("Data") else {
                    continue;
                };
                let percent = data.i64("Percent").unwrap_or(-1);
                if percent >= favor {
                    return data.i64("FavorPoint").unwrap_or(0);
                }
            }
        }
        let max_favor = root.i64("MaxFavor").unwrap_or(DEFAULT_MAX_FAVOR);
        return ((favor as f64 / 200.0) * max_favor as f64).ceil() as i64;
    }
    ((favor as f64 / 200.0) * DEFAULT_MAX_FAVOR as f64).ceil() as i64
}

/// 密录解锁条件里的 AWAKE/FAVOR 校验；返回未满足时的错误。
fn check_unlock_params(
    package: &Package,
    set: &Record,
    character: &CharState,
    story_id: &str,
) -> Result<(), RuleError> {
    let Some(params) = set.list("UnlockParam") else {
        return Ok(());
    };
    for index in 0..params.len() {
        let Some(param) = params.table(index) else {
            continue;
        };
        let raw_type = param.i64("UnlockType").unwrap_or(0);
        let unlock_type = package
            .enum_name(UNLOCK_TYPE_ENUM, raw_type)
            .unwrap_or("NONE");
        match unlock_type {
            "AWAKE" => {
                let phase = param
                    .str("UnlockParam1")
                    .and_then(|text| text.trim().parse::<i64>().ok())
                    .unwrap_or(0);
                let level = param
                    .str("UnlockParam2")
                    .and_then(|text| text.trim().parse::<i64>().ok())
                    .unwrap_or(0);
                if (character.evolve_phase, character.level) < (phase, level) {
                    return Err(RuleError::bad_request(format!(
                        "密录 {story_id} 需精英化{phase} Lv{level}（当前精{} Lv{}）",
                        character.evolve_phase, character.level
                    )));
                }
            }
            "FAVOR" => {
                let favor = param
                    .str("UnlockParam1")
                    .and_then(|text| text.trim().parse::<i64>().ok())
                    .unwrap_or(0);
                let need = favor_point_for(package, favor);
                if character.favor_point < need {
                    return Err(RuleError::bad_request(format!(
                        "密录 {story_id} 需信赖 {favor}（当前信赖点数 {}/{need}）",
                        character.favor_point
                    )));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// 在 handbook_info_table 里找 (charId, storySetId) 对应的密录组。
fn handbook_avg_group<'a>(
    package: &'a Package,
    char_id: &str,
    story_id: &str,
) -> Option<Record<'a>> {
    let root = package.root_record(HANDBOOK_TABLE, HANDBOOK_CLASS)?;
    let list = root.list("HandbookDict")?;
    for index in 0..list.len() {
        let entry = list.table(index)?;
        if entry.str("Key") != Some(char_id) {
            continue;
        }
        let info = entry.table("Value")?;
        let Some(groups) = info.list("HandbookAvgList") else {
            return None;
        };
        for group_index in 0..groups.len() {
            let Some(group) = groups.table(group_index) else {
                continue;
            };
            if group.str("StorySetId") == Some(story_id) {
                return Some(group);
            }
        }
        return None;
    }
    None
}

/// 查 CharStoryUnlock 模板勋章（unlockParam = [charId, storyId]）。
fn story_unlock_medal(package: &Package, char_id: &str, story_id: &str) -> Option<String> {
    let root = package.root_record(MEDAL_TABLE, MEDAL_CLASS)?;
    let list = root.list("MedalList")?;
    for index in 0..list.len() {
        let Some(medal) = list.table(index) else {
            continue;
        };
        if medal.str("Template") != Some(CHAR_STORY_UNLOCK_TEMPLATE) {
            continue;
        }
        let params = string_list(medal.list("UnlockParam"));
        if params.first().map(String::as_str) != Some(char_id) {
            continue;
        }
        if params.get(1).map(String::as_str) != Some(story_id) {
            continue;
        }
        return medal.str("MedalId").map(str::to_string);
    }
    None
}

/// /charBuild/addonStory/unlock：返回本次新达成的勋章（含其集齐章）。
pub fn addon_story_unlock(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    char_id: &str,
    story_id: &str,
) -> Result<Vec<String>, RuleError> {
    let Some(group) = handbook_avg_group(package, char_id, story_id) else {
        return Err(RuleError::bad_request(format!(
            "干员 {char_id} 不存在密录 {story_id}"
        )));
    };
    let original = state.get(&["troop", "addon", char_id, "story", story_id]);
    let unlocked_at = original
        .as_ref()
        .and_then(|entry| entry.get("fts"))
        .and_then(serde_json::Value::as_i64)
        .filter(|ts| *ts > 0);
    if unlocked_at.is_none() {
        if group.i64("StoryGetTime").is_some_and(|start| start > now) {
            return Err(RuleError::bad_request(format!("密录尚未开放: {story_id}")));
        }
        let Some(character) = find_char(state, char_id) else {
            return Err(RuleError::bad_request(format!(
                "未持有干员 {char_id}，无法解锁密录 {story_id}"
            )));
        };
        check_unlock_params(package, &group, &character, story_id)?;
        state.set_value(
            &["troop", "addon", char_id, "story", story_id],
            json!({ "fts": now, "rts": now }),
        )?;
    }
    let Some(medal_id) = story_unlock_medal(package, char_id, story_id) else {
        return Ok(Vec::new());
    };
    let already = state
        .get_i64(&["medal", "medals", medal_id.as_str(), "fts"])
        .unwrap_or(-1)
        > 0;
    if already {
        return Ok(Vec::new());
    }
    // 只补本次缺失的勋章字段；重试不能覆盖原 fts、镀层进度或已领奖的 rts/reward。
    if state.get(&["medal", "medals", &medal_id]).is_none() {
        state.set_value(
            &["medal", "medals", &medal_id],
            json!({ "id": medal_id, "val": [], "fts": unlocked_at.unwrap_or(now), "rts": -1 }),
        )?;
    } else {
        state.set_i64(
            &["medal", "medals", &medal_id, "fts"],
            unlocked_at.unwrap_or(now),
        )?;
    }
    let mut finished = vec![medal_id];
    let collections =
        crate::medal_progress::settle_collection_medals(state, package, now, &finished)?;
    finished.extend(collections);
    crate::medal_progress::mark_pending_finished(state, &finished);
    Ok(finished)
}

/// 特殊干员置顶（`/troop/pinSpecialOperator`）：把实例对应的 charId 写入
/// `mission.pinnedSpecialOperator`。实例不存在时保持原值，不抛错。
pub fn pin_special_operator(state: &mut PlayerState, inst_id: &str) -> Result<bool, RuleError> {
    let inst_id = inst_id.trim();
    if inst_id.is_empty() {
        return Err(RuleError::bad_request("缺少干员实例 id"));
    }
    let Some(char_id) = state.get_str(&["troop", "chars", inst_id, "charId"]) else {
        return Ok(false);
    };
    state.set_value(&["mission", "pinnedSpecialOperator"], json!(char_id))?;
    Ok(true)
}
