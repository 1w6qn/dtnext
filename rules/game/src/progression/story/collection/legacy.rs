use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::story_collection::legacy::{init, point_total, PARTITION};
use dtnext_rules_core::activity::story_collection::{legacy_detail as detail, LEGACY_IDS};
use dtnext_rules_core::activity::window::ActivityPeriod;
use crate::grant::{grant_activity_rewards, grant_rewards_with_chars};
use crate::PlayerEdit;

const NEW_STORY: i64 = 1;
const READ_STORY: i64 = 2;

pub struct GetReward {
    pub activity_id: String,
    pub reward_id: String,
}

pub struct UnlockStory {
    pub activity_id: String,
    pub reward_id: String,
}

pub struct FinishStory {
    pub activity_id: String,
    pub story_id: String,
}

pub struct ClaimedReward {
    pub reward: Value,
}

pub struct UnlockedStory {
    pub story_id: String,
}

fn available<'a>(
    state: &mut PlayerState,
    package: &'a Package,
    now: i64,
    id: &str,
) -> RuleResult<Record<'a>> {
    let detail = detail(package, id).or_bad_request("未知的旧故事集活动")?;
    RuleError::reject_if(!super::reward_open(package, id, now) || !super::entered(state), "旧故事集尚未解锁或领奖期已结束")?;
    Ok(detail)
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    if super::entered(state) {
        for id in LEGACY_IDS {
            if super::reward_open(package, id, now) && detail(package, id).is_some() {
                init(state, id)?;
                if ActivityPeriod::Play.is_open_with_positive_start(package, id, now) {
                    super::seed_stages(state, package, id, now)?;
                }
            }
        }
    }
    Ok(())
}

fn check_threshold(state: &mut PlayerState, id: &str, row: &Record<'_>) -> RuleResult {
    let threshold = row
        .i64("TokenNum").filter(|threshold| *threshold > 0).or_internal("旧故事集里程碑缺少累计点数")?;
    RuleError::reject_if(point_total(state, id) < threshold, "旧故事集累计点数不足")?;
    Ok(())
}

pub fn get_reward(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: GetReward,
) -> RuleResult<ClaimedReward> {
    let state = player.state;
    let id = command.activity_id.as_str();
    let reward_id = command.reward_id.as_str();
    let activity = available(state, package, now, id)?;
    let row = activity.records("MileStoneItemList")
        .find(|row| row.str("MileStoneId") == Some(reward_id)).or_bad_request("未知的旧故事集奖励")?;
    let claimed = ["activity", PARTITION, id, "milestone", "rewards", reward_id];
    RuleError::reject_if(state.get_i64(&claimed).is_some_and(|value| value > 0), "旧故事集里程碑奖励已领取")?;
    check_threshold(state, id, &row)?;
    let reward = row
        .table("Item")
        .map(|item| RewardBundle::from_record(package, item)).transpose()?
        .filter(|item| !item.id.is_empty() && item.count > 0).or_internal("旧故事集奖励缺少道具配置")?;
    let output = if reward.item_type == "CHAR" {
        grant_rewards_with_chars(state, package, now, std::slice::from_ref(&reward))?
            .reward_items
            .into_iter().next().or_internal("旧故事集干员奖励未入账")?
    } else {
        let mut expiries = serde_json::Map::new();
        for row in activity.records("ApSupplyOutOfDateDict") {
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
        .into_iter().next().or_internal("旧故事集道具奖励未入账")?
        .to_json()
    };
    init(state, id)?;
    crate::reward_claim::mark(state, &claimed, 1, "旧故事集累计点数达到领奖档位")?;
    Ok(ClaimedReward { reward: output })
}

fn story_log_id<'a>(package: &'a Package, activity_id: &str, story_txt: &str) -> Option<&'a str> {
    let group = package.story_review(activity_id)?;
    group.records("InfoUnlockDatas")
        .find(|story| story.str("StoryTxt") == Some(story_txt))?
        .str("StoryId")
}

pub fn unlock_story(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: UnlockStory,
) -> RuleResult<UnlockedStory> {
    let state = player.state;
    let id = command.activity_id.as_str();
    let reward_id = command.reward_id.as_str();
    let activity = available(state, package, now, id)?;
    let row = activity.records("MileStoneStoryList")
        .find(|row| row.str("MileStoneId") == Some(reward_id)).or_bad_request("未知的旧故事集剧情奖励")?;
    let story_key = row.str("StoryKey").or_internal("旧故事集剧情奖励缺少剧情键")?;
    let story_txt = activity.records("StoryInfoList")
        .find(|story| story.str("StoryKey") == Some(story_key))
        .and_then(|story| story.str("StoryId")).or_internal("旧故事集缺少剧本资源路径")?;
    let saved = ["activity", PARTITION, id, "story", story_key];
    let unlocked = state
        .get_i64(&saved)
        .is_some_and(|value| value >= NEW_STORY);
    if !unlocked {
        check_threshold(state, id, &row)?;
    }
    let log_id = story_log_id(package, id, story_txt).or_internal("旧故事集剧情缺少回顾条目")?;
    crate::story_review::unlock_collection_story(state, package, now, id, log_id)?;
    if !unlocked {
        init(state, id)?;
        state.set_i64(&saved, NEW_STORY)?;
    }
    Ok(UnlockedStory { story_id: story_txt.to_owned() })
}

pub fn finish_story(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: FinishStory,
) -> RuleResult {
    let state = player.state;
    let id = command.activity_id.as_str();
    let story_key = command.story_id.as_str();
    let activity = available(state, package, now, id)?;
    let story_txt = activity.records("StoryInfoList")
        .find(|story| story.str("StoryKey") == Some(story_key))
        .and_then(|story| story.str("StoryId")).or_bad_request("未知的旧故事集剧情")?;
    let saved = ["activity", PARTITION, id, "story", story_key];
    let status = state.get_i64_or_zero(&saved);
    RuleError::reject_if(status < NEW_STORY, "旧故事集剧情尚未解锁")?;
    if status == NEW_STORY {
        let log_id = story_log_id(package, id, story_txt).or_internal("旧故事集剧情缺少回顾条目")?;
        crate::story_review::unlock_collection_story(state, package, now, id, log_id)?;
        // 当前请求已校验限时活动的读档条件。回顾页有独立的开放时间。
        crate::story_review::read_story(state, None, now, log_id)?;
        state.set_i64(&saved, READ_STORY)?;
    }
    Ok(())
}
