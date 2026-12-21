// 密录的 FAVOR 使用显示信赖值，须经 FavorFrames 换算为存档中的 favorPoint。

use dtnext_rules_core::prelude::*;
use dtnext_data::List;
use crate::grant::grant_rewards;

pub const CHAR_META_TABLE: &str = "char_meta_table";
pub const CHAR_META_CLASS: &str = "clz_Torappu_CharMetaTable";
pub use dtnext_rules_core::tables::{HANDBOOK_TABLE, HANDBOOK_CLASS, MEDAL_TABLE, MEDAL_CLASS};
pub use super::favor::{FAVOR_CLASS, FAVOR_TABLE};
pub use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
pub const MISSION_COND_ENUM: &str = "enum__Torappu_SpCharMissionCondType";
pub use dtnext_rules_core::tables::DATA_UNLOCK_TYPE_ENUM as UNLOCK_TYPE_ENUM;
pub const CHAR_STORY_UNLOCK_TEMPLATE: &str = "CharStoryUnlock";

#[derive(Debug, Clone, Default)]
pub struct SpCharMissionOutcome {
    pub items: Vec<GrantedItem>,
    pub changed: bool,
}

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

#[derive(Debug, Clone, Default)]
struct CharState {
    evolve_phase: i64,
    level: i64,
    favor_point: i64,
}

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
            evolve_phase: state.get_i64_or_zero(&["troop", "chars", key.as_str(), "evolvePhase"]),
            level: state.get_i64_or_zero(&["troop", "chars", key.as_str(), "level"]),
            favor_point: super::favor::whole_points(
                state.get_f64(&["troop", "chars", key.as_str(), "favorPoint"]).unwrap_or(0.0),
            ),
        });
    }
    None
}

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

fn mission_rewards(package: &Package, mission: &Record) -> Vec<RewardBundle> {
    let mut out = Vec::new();
    let Some(list) = mission.list("Rewards") else {
        return out;
    };
    for bundle in list.records() {
        let id = bundle.str("Id").unwrap_or("").to_string();
        let count = bundle.i64_or_zero("Count");
        if id.is_empty() || count <= 0 {
            continue;
        }
        let ty = bundle.i64_or_zero("Type");
        let item_type = package
            .enum_name(ITEM_TYPE_ENUM, ty)
            .unwrap_or("MATERIAL")
            .to_string();
        out.push(RewardBundle::new(id, count, item_type));
    }
    out
}

pub fn get_sp_char_mission_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    char_id: &str,
    mission_id: &str,
) -> RuleResult<SpCharMissionOutcome> {
    let Some(mission) = sp_char_mission(package, char_id, mission_id) else {
        return Err(RuleError::bad_request(format!(
            "异格干员任务不存在: {char_id}/{mission_id}"
        )));
    };
    let claimed = state.get_i64_or_zero(&["troop", "charMission", char_id, mission_id]);
    if claimed == 2 {
        return Err(RuleError::bad_request(format!(
            "任务奖励已领取: {mission_id}"
        )));
    }
    let cond_type = mission.i64_or_zero("CondType");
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

fn check_unlock_params(
    package: &Package,
    set: &Record,
    character: &CharState,
    story_id: &str,
) -> RuleResult {
    let Some(params) = set.list("UnlockParam") else {
        return Ok(());
    };
    for param in params.records() {
        let raw_type = param.i64_or_zero("UnlockType");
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
                let need = super::favor::points_for_percent(package, favor);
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
        for group in groups.records() {
            if group.str("StorySetId") == Some(story_id) {
                return Some(group);
            }
        }
        return None;
    }
    None
}

fn story_unlock_medal(package: &Package, char_id: &str, story_id: &str) -> Option<String> {
    let root = package.root_record(MEDAL_TABLE, MEDAL_CLASS)?;
    let list = root.list("MedalList")?;
    for medal in list.records() {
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

pub fn addon_story_unlock(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    char_id: &str,
    story_id: &str,
) -> RuleResult<Vec<String>> {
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
        dtnext_rules_core::medal::settle_collection_medals(state, package, now, &finished)?;
    finished.extend(collections);
    dtnext_rules_core::medal::mark_pending_finished(state, &finished)?;
    Ok(finished)
}
