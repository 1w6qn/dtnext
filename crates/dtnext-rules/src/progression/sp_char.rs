// 密录的 FAVOR 使用显示信赖值，须经 FavorFrames 换算为存档中的 favorPoint。

use dtnext_rules_core::prelude::*;
use dtnext_data::record::strings;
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

#[derive(Debug, Clone, Default)]
struct CharState {
    evolve_phase: i64,
    level: i64,
    favor_point: i64,
}

fn find_char(state: &mut PlayerState, char_id: &str) -> Option<CharState> {
    let key = state.object_keys(&["troop", "chars"])?.into_iter().find(|key| {
        state.get_str(&["troop", "chars", key, "charId"]).unwrap_or_default() == char_id
    })?;
    let row = state.object_row(&["troop", "chars", &key])?;
    Some(CharState {
        evolve_phase: row.get_i64("evolvePhase").unwrap_or(0),
        level: row.get_i64("level").unwrap_or(0),
        favor_point: super::favor::whole_points(row.get_f64("favorPoint").unwrap_or(0.0)),
    })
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
    let closes_at = dtnext_rules_core::gamedata::root(package)
        .and_then(|row| row.i64("RejectSpCharMission"))
        .filter(|&ts| ts > 0);
    RuleError::reject_if(closes_at.is_some_and(|ts| now >= ts), "旧异格干员任务已结束")?;
    let cond_type = mission.i64_or_zero("CondType");
    let cond_name = package
        .enum_name(MISSION_COND_ENUM, cond_type)
        .unwrap_or("NONE");
    if cond_name == "EVOLVE_PHASE" || cond_type == 1 {
        let mut params = strings(mission.list("Param"));
        let mut next = || params.next().and_then(|s| s.trim().parse::<i64>().ok()).unwrap_or(0);
        let (phase_req, level_req) = (next(), next());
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
    let rewards: Vec<_> = mission.records("Rewards")
        .map(|row| RewardBundle::from_record(package, row))
        .filter(|reward| !reward.id.is_empty() && reward.count > 0)
        .collect();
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
    for param in set.records("UnlockParam") {
        let number = |key| param.str(key).and_then(|s| s.trim().parse::<i64>().ok()).unwrap_or(0);
        let raw_type = param.i64_or_zero("UnlockType");
        let unlock_type = package
            .enum_name(UNLOCK_TYPE_ENUM, raw_type)
            .unwrap_or("NONE");
        match unlock_type {
            "AWAKE" => {
                let phase = number("UnlockParam1");
                let level = number("UnlockParam2");
                if (character.evolve_phase, character.level) < (phase, level) {
                    return Err(RuleError::bad_request(format!(
                        "密录 {story_id} 需精英化{phase} Lv{level}（当前精{} Lv{}）",
                        character.evolve_phase, character.level
                    )));
                }
            }
            "FAVOR" => {
                let favor = param.str("UnlockParam1").and_then(|raw| raw.trim().parse::<i64>().ok())
                    .filter(|n| *n >= 0).or_internal("密录缺少有效的信赖要求")?;
                let curve = super::favor::FavorCurve::from_package(package)?;
                let need = curve.points_for_percent(favor).or_internal("密录信赖要求超出内容包曲线")?;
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
        return entry.table("Value")?.list("HandbookAvgList")?.find_by_str("StorySetId", story_id);
    }
    None
}

fn story_unlock_medal(package: &Package, char_id: &str, story_id: &str) -> Option<String> {
    let root = package.root_record(MEDAL_TABLE, MEDAL_CLASS)?;
    let medal = root.records("MedalList").find(|medal| {
        medal.str("Template") == Some(CHAR_STORY_UNLOCK_TEMPLATE)
            && strings(medal.list("UnlockParam")).take(2).eq([char_id, story_id])
    })?;
    medal.str("MedalId").map(str::to_owned)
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
    let unlocked_at = original.as_ref().and_then(|row| row.field_i64("fts")).filter(|&ts| ts > 0);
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
    let medal_id = some_or!(story_unlock_medal(package, char_id, story_id), return Ok(Vec::new()));
    if state.get_i64_or_zero(&["medal", "medals", &medal_id, "fts"]) > 0 {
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
