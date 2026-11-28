use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{Value, json};

use crate::RuleError;
use crate::battle::StandardBattleStage;
use crate::grant::{RewardBundle, grant_activity_rewards, grant_rewards_with_chars};

const ACTIVITY_TABLE: &str = "activity_table";
const PARTITION: &str = "TYPE_ACT4D0";
const ACTIVITY_IDS: [&str; 3] = ["act4d0", "act6d5", "act7d5"];
const CLEAR: i64 = 2;
const COMPLETE: i64 = 3;
const NEW_STORY: i64 = 1;
const READ_STORY: i64 = 2;

fn rows<'a>(row: Record<'a>, field: &str) -> impl Iterator<Item = Record<'a>> {
    row.list(field)
        .into_iter()
        .flat_map(|list| (0..list.len()).filter_map(move |index| list.table(index)))
}

fn detail<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    if !ACTIVITY_IDS.contains(&id) {
        return None;
    }
    let activity = package
        .root_record(ACTIVITY_TABLE, "clz_Torappu_ActivityTable")?
        .table("Activity")?;
    rows(activity, "TypeAct4d0Data")
        .find(|row| row.str("Key") == Some(id))?
        .table("Value")
}

fn battle_open(package: &Package, id: &str, now: i64) -> bool {
    package
        .record(ACTIVITY_TABLE, "BasicInfo", id)
        .and_then(|row| Some((row.i64("StartTime")?, row.i64("EndTime")?)))
        .is_some_and(|(start, end)| start > 0 && (start..=end).contains(&now))
}

fn available<'a>(
    state: &mut PlayerState,
    package: &'a Package,
    now: i64,
    id: &str,
) -> Result<Record<'a>, RuleError> {
    let detail = detail(package, id).ok_or_else(|| RuleError::bad_request("未知的旧故事集活动"))?;
    if !super::reward_open(package, id, now) || !super::entered(state) {
        return Err(RuleError::bad_request("旧故事集尚未解锁或领奖期已结束"));
    }
    Ok(detail)
}

fn init(state: &mut PlayerState, id: &str) -> Result<(), RuleError> {
    let root = ["activity", PARTITION, id];
    if !state.get(&root).is_some_and(|entry| entry.is_object()) {
        state.set_value(
            &root,
            json!({ "milestone": { "point": 0, "rewards": {} }, "story": {} }),
        )?;
        return Ok(());
    }
    let point = ["activity", PARTITION, id, "milestone", "point"];
    if state.get_i64(&point).is_none() {
        state.set_i64(&point, 0)?;
    }
    for path in [
        &["activity", PARTITION, id, "milestone", "rewards"][..],
        &["activity", PARTITION, id, "story"][..],
    ] {
        if !state.get(path).is_some_and(|entry| entry.is_object()) {
            state.set_value(path, json!({}))?;
        }
    }
    Ok(())
}

pub fn has_open_rewards(package: &Package, now: i64) -> bool {
    ACTIVITY_IDS
        .iter()
        .any(|id| super::reward_open(package, id, now))
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    if super::entered(state) {
        for id in ACTIVITY_IDS {
            if super::reward_open(package, id, now) && detail(package, id).is_some() {
                init(state, id)?;
                if battle_open(package, id, now) {
                    super::seed_stages(state, package, id, now)?;
                }
            }
        }
    }
    Ok(())
}

fn point_total(state: &mut PlayerState, id: &str) -> i64 {
    state
        .get_i64(&["activity", PARTITION, id, "milestone", "point"])
        .unwrap_or(0)
}

fn check_threshold(state: &mut PlayerState, id: &str, row: &Record<'_>) -> Result<(), RuleError> {
    let threshold = row
        .i64("TokenNum")
        .filter(|threshold| *threshold > 0)
        .ok_or_else(|| RuleError::internal("旧故事集里程碑缺少累计点数"))?;
    if point_total(state, id) < threshold {
        return Err(RuleError::bad_request("旧故事集累计点数不足"));
    }
    Ok(())
}

pub fn claim_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    reward_id: &str,
) -> Result<Value, RuleError> {
    let activity = available(state, package, now, id)?;
    let row = rows(activity, "MileStoneItemList")
        .find(|row| row.str("MileStoneId") == Some(reward_id))
        .ok_or_else(|| RuleError::bad_request("未知的旧故事集奖励"))?;
    let claimed = ["activity", PARTITION, id, "milestone", "rewards", reward_id];
    if state.get_i64(&claimed).is_some_and(|value| value > 0) {
        return Err(RuleError::bad_request("旧故事集里程碑奖励已领取"));
    }
    check_threshold(state, id, &row)?;
    let reward = row
        .table("Item")
        .map(|item| RewardBundle::from_record(package, item))
        .filter(|item| !item.id.is_empty() && item.count > 0)
        .ok_or_else(|| RuleError::internal("旧故事集奖励缺少道具配置"))?;
    let output = if reward.item_type == "CHAR" {
        grant_rewards_with_chars(state, package, now, std::slice::from_ref(&reward))?
            .reward_items
            .into_iter()
            .next()
            .ok_or_else(|| RuleError::internal("旧故事集干员奖励未入账"))?
    } else {
        let mut expiries = serde_json::Map::new();
        for row in rows(activity, "ApSupplyOutOfDateDict") {
            if let (Some(key), Some(value)) = (row.str("Key"), row.i64("Value")) {
                expiries.insert(key.to_owned(), json!(value));
            }
        }
        grant_activity_rewards(
            state,
            package,
            now,
            id,
            std::slice::from_ref(&reward),
            Some(&Value::Object(expiries)),
        )?
        .into_iter()
        .next()
        .ok_or_else(|| RuleError::internal("旧故事集道具奖励未入账"))?
        .to_json()
    };
    init(state, id)?;
    state.set_i64(&claimed, 1)?;
    Ok(output)
}

fn story_log_id<'a>(package: &'a Package, activity_id: &str, story_txt: &str) -> Option<&'a str> {
    let group = package.record("story_review_table", "StoryReviews", activity_id)?;
    rows(group, "InfoUnlockDatas")
        .find(|story| story.str("StoryTxt") == Some(story_txt))?
        .str("StoryId")
}

pub fn unlock_story(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    reward_id: &str,
) -> Result<String, RuleError> {
    let activity = available(state, package, now, id)?;
    let row = rows(activity, "MileStoneStoryList")
        .find(|row| row.str("MileStoneId") == Some(reward_id))
        .ok_or_else(|| RuleError::bad_request("未知的旧故事集剧情奖励"))?;
    let story_key = row
        .str("StoryKey")
        .ok_or_else(|| RuleError::internal("旧故事集剧情奖励缺少剧情键"))?;
    let story_txt = rows(activity, "StoryInfoList")
        .find(|story| story.str("StoryKey") == Some(story_key))
        .and_then(|story| story.str("StoryId"))
        .ok_or_else(|| RuleError::internal("旧故事集缺少剧本资源路径"))?;
    let saved = ["activity", PARTITION, id, "story", story_key];
    let unlocked = state
        .get_i64(&saved)
        .is_some_and(|value| value >= NEW_STORY);
    if !unlocked {
        check_threshold(state, id, &row)?;
    }
    let log_id = story_log_id(package, id, story_txt)
        .ok_or_else(|| RuleError::internal("旧故事集剧情缺少回顾条目"))?;
    crate::story_review::unlock_collection_story(state, package, now, id, log_id)?;
    if !unlocked {
        init(state, id)?;
        state.set_i64(&saved, NEW_STORY)?;
    }
    Ok(story_txt.to_owned())
}

pub fn finish_story(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    story_key: &str,
) -> Result<(), RuleError> {
    let activity = available(state, package, now, id)?;
    let story_txt = rows(activity, "StoryInfoList")
        .find(|story| story.str("StoryKey") == Some(story_key))
        .and_then(|story| story.str("StoryId"))
        .ok_or_else(|| RuleError::bad_request("未知的旧故事集剧情"))?;
    let saved = ["activity", PARTITION, id, "story", story_key];
    let status = state.get_i64(&saved).unwrap_or(0);
    if status < NEW_STORY {
        return Err(RuleError::bad_request("旧故事集剧情尚未解锁"));
    }
    if status == NEW_STORY {
        let log_id = story_log_id(package, id, story_txt)
            .ok_or_else(|| RuleError::internal("旧故事集剧情缺少回顾条目"))?;
        crate::story_review::unlock_collection_story(state, package, now, id, log_id)?;
        // 当前请求已校验限时活动的读档条件。回顾页有独立的开放时间。
        crate::story_review::read_story(state, None, now, log_id)?;
        state.set_i64(&saved, READ_STORY)?;
    }
    Ok(())
}

pub fn stage_gate(package: &Package, stage_id: &str, now: i64) -> Option<bool> {
    let (id, _) = stage_id.split_once('_')?;
    let activity = detail(package, id)?;
    let normal = stage_id.strip_suffix("#f#").unwrap_or(stage_id);
    rows(activity, "StageInfo")
        .any(|stage| stage.str("StageId") == Some(normal))
        .then(|| battle_open(package, id, now))
}

fn currency_activity(item_id: &str) -> Option<&'static str> {
    match item_id {
        "act4d0_intelligencepoint" => Some("act4d0"),
        "act6d5_point_firecracker" => Some("act6d5"),
        "act7d5_point_coupon" => Some("act7d5"),
        _ => None,
    }
}

pub(crate) fn grant_currency(
    state: &mut PlayerState,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    let Some(id) = currency_activity(&reward.id) else {
        return Ok(false);
    };
    init(state, id)?;
    let total = point_total(state, id)
        .saturating_add(reward.count)
        .min(i64::from(i32::MAX));
    state.set_i64(&["activity", PARTITION, id, "milestone", "point"], total)?;
    Ok(true)
}

pub(crate) fn adjust_drops(
    package: &Package,
    started_at: i64,
    stage: &StandardBattleStage,
    victory: i64,
    ap_charged: i64,
    first: &mut Vec<RewardBundle>,
    unusual: &mut Vec<RewardBundle>,
    additional: &mut Vec<RewardBundle>,
) -> bool {
    let before = first.len() + unusual.len() + additional.len();
    first.retain(|item| currency_activity(&item.id).is_none());
    unusual.retain(|item| currency_activity(&item.id).is_none());
    additional.retain(|item| currency_activity(&item.id).is_none());
    let mut changed = first.len() + unusual.len() + additional.len() != before;
    if ap_charged <= 0 || victory < CLEAR || stage.is_campaign() {
        return changed;
    }
    let hard = stage.stage_id.ends_with("#f#")
        || stage.stage_id.starts_with("hard_")
        || stage.stage_id.starts_with("tough_");
    let normal = stage
        .stage_id
        .strip_suffix("#f#")
        .unwrap_or(&stage.stage_id);
    for id in ACTIVITY_IDS {
        if !battle_open(package, id, started_at) {
            continue;
        }
        let Some(activity) = detail(package, id) else {
            continue;
        };
        let Some(currency) = activity.table("TokenItem").and_then(|item| item.str("Id")) else {
            continue;
        };
        let own_stage =
            rows(activity, "StageInfo").position(|row| row.str("StageId") == Some(normal));
        let eligible = if let Some(index) = own_stage {
            if victory == COMPLETE && stage.first_rewards.iter().any(|item| item.id == currency) {
                // 同时期首通只保留掉落类别。数量按最邻近的微型故事集同档关卡推定。
                let amount = [20, 20, 30, 30, 40, 40, 50, 50]
                    .get(index)
                    .copied()
                    .unwrap_or(0);
                if amount > 0 {
                    first.push(RewardBundle::new(currency, amount, "ACTIVITY_ITEM"));
                    changed = true;
                }
            }
            stage
                .drop_entries
                .iter()
                .any(|entry| entry.drop_type == 3 && entry.item_id == currency)
        } else {
            activity.list("ExtraDropZones").is_some_and(|zones| {
                (0..zones.len()).any(|index| zones.str(index) == Some(stage.zone_id.as_str()))
            })
        };
        if hard || !eligible {
            continue;
        }
        let count = if victory == COMPLETE {
            ap_charged
        } else {
            ap_charged / 2
        };
        if count > 0 {
            let rewards = if own_stage.is_some() {
                &mut *unusual
            } else {
                &mut *additional
            };
            rewards.push(RewardBundle::new(currency, count, "ACTIVITY_ITEM"));
            changed = true;
        }
    }
    changed
}

pub(crate) fn battle_favor(
    package: Option<&Package>,
    started_at: i64,
    stage_id: &str,
) -> Vec<&'static str> {
    if stage_id.starts_with("camp_") {
        return Vec::new();
    }
    let Some(package) = package else {
        return Vec::new();
    };
    let mut chars = Vec::new();
    if battle_open(package, "act4d0", started_at) {
        chars.extend([
            "char_248_mgllan",
            "char_279_excu",
            "char_131_flameb",
            "char_190_clour",
        ]);
    }
    if battle_open(package, "act7d5", started_at) {
        chars.extend(["char_2013_cerber", "char_306_leizi"]);
    }
    chars
}
