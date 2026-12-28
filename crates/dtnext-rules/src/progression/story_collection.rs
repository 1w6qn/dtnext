use crate::battle::activity::{DropRound, Drops};
use dtnext_data::record::{strings, List};
use dtnext_rules_core::prelude::*;
pub(crate) use dtnext_rules_core::activity::story_collection::entered;
pub use dtnext_rules_core::activity::story_collection::{stage_belongs, MAIN_ENTRY};
use dtnext_rules_core::activity::story_collection::{
    detail_rows, modern_basic, modern_token, stage_activity, stage_gate, wallet, LEGACY_IDS, TYPE,
};
use dtnext_rules_core::activity::window::ActivityPeriod;
use dtnext_rules_core::stage::{
    resolve_stage, stage_conditions_satisfied, COMPLETE_STATE, STAGE_TABLE,
};
use dtnext_rules_core::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE};

pub mod legacy {
    use dtnext_rules_core::prelude::*;
    use dtnext_rules_core::activity::story_collection::legacy::{
        currency_activity, init, point_total, PARTITION,
    };
    use dtnext_rules_core::activity::story_collection::{legacy_detail as detail, LEGACY_IDS};
    use dtnext_rules_core::activity::window::ActivityPeriod;
    use super::{DropRound, Drops, COMPLETE_STATE};
    use crate::grant::{grant_activity_rewards, grant_rewards_with_chars};
    use crate::PlayerEdit;

    const CLEAR: i64 = 2;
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
        let group = package.record("story_review_table", "StoryReviews", activity_id)?;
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

    pub(super) fn adjust_drops(round: DropRound<'_>, drops: &mut Drops) -> bool {
        let DropRound { package, stage, started_at, rank: victory, ap_charged, .. } = round;
        let mut changed = false;
        for items in [&mut drops.first, &mut drops.unusual, &mut drops.additional] {
            let before = items.len();
            items.retain(|item| currency_activity(&item.id).is_none());
            changed |= items.len() != before;
        }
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
        for id in LEGACY_IDS {
            if !ActivityPeriod::Play.is_open_with_positive_start(package, id, started_at) {
                continue;
            }
            let activity = some_or!(detail(package, id), continue);
            let currency = some_or!(activity.table("TokenItem").and_then(|item| item.str("Id")), continue);
            let own_stage =
                activity.records("StageInfo").position(|row| row.str("StageId") == Some(normal));
            if let Some(index) = own_stage {
                if victory == COMPLETE_STATE && stage.first_rewards.iter().any(|item| item.id == currency) {
                    // 同时期首通只保留掉落类别。数量按最邻近的微型故事集同档关卡推定。
                    let amount = [20, 20, 30, 30, 40, 40, 50, 50]
                        .get(index)
                        .copied()
                        .unwrap_or(0);
                    if amount > 0 {
                        drops.first.push(RewardBundle::new(currency, amount, "ACTIVITY_ITEM"));
                        changed = true;
                    }
                }
            }
            if !hard {
                changed |= super::grant_token(round, drops, currency, own_stage.is_some(), activity.list("ExtraDropZones"));
            }
        }
        changed
    }
}


const DISPLAY_TYPE: &str = "enum__Torappu_ActivityDisplayType";

fn reward_window(package: &Package, id: &str) -> Option<std::ops::RangeInclusive<i64>> {
    let basic = package.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, id)?;
    if package.enum_name(DISPLAY_TYPE, basic.i64("DisplayType")?) != Some(TYPE) {
        return None;
    }
    ActivityPeriod::Claim.positive_range(basic)
}

pub(crate) fn reward_open(package: &Package, id: &str, now: i64) -> bool {
    reward_window(package, id).is_some_and(|window| window.contains(&now))
}

pub fn has_open_rewards(package: &Package, now: i64) -> bool {
    struct RewardWindows(Vec<std::ops::RangeInclusive<i64>>);
    let windows = package.cached_projection(|| {
        let ids = LEGACY_IDS.into_iter().chain(detail_rows(package).filter_map(|row| row.str("Key")));
        RewardWindows(ids.filter_map(|id| reward_window(package, id)).collect())
    });
    windows.0.iter().any(|window| window.contains(&now))
}

use crate::activities::shared::stages::favor_chars;

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    legacy::refresh(state, package, now)?;
    if !entered(state) {
        return Ok(());
    }
    for row in detail_rows(package) {
        let Some(id) = row.str("Key") else { continue };
        let basic = some_or!(modern_basic(package, id), continue);
        if !ActivityPeriod::Claim.contains_with_positive_start(basic, now) {
            continue;
        }
        if let (Some(shop), Some(data)) = (basic.str("TemplateShopId"), row.table("Value")) {
            if let Some(token) = data.str("TokenItemId") {
                wallet(id, shop, token).credit(state, 0)?;
                let path = ["activity", TYPE, id, "favorList"];
                let favor = json!(favor_chars(data, now)?);
                if state.get(&path).as_ref() != Some(&favor) {
                    state.set_value(&path, favor)?;
                }
            }
        }
        if ActivityPeriod::Play.contains_with_positive_start(basic, now) {
            seed_stages(state, package, id, now)?;
        }
    }
    Ok(())
}

pub(crate) fn seed_stages(
    state: &mut PlayerState,
    package: &Package,
    id: &str,
    now: i64,
) -> RuleResult {
    let prefix = format!("{id}_");
    for stage_id in package
        .keys(STAGE_TABLE, "Stages")
        .into_iter()
        .flatten()
        .filter(|stage| stage.starts_with(&prefix))
    {
        let path = ["dungeon", "stages", stage_id.as_str()];
        if !state.contains(&path)
            && stage_gate(package, &stage_id, now) == Some(true)
            && resolve_stage(package, &stage_id).is_some_and(|stage| {
                stage_conditions_satisfied(state, &stage.unlock_conditions)
            })
        {
            state.seed_dungeon_stage(&stage_id)?;
        }
    }
    Ok(())
}

// 各期关卡首通数量取 PRTS 明细。内容包的掉落展示只有物品 ID 和掉落类型。
fn first_coin(id: &str, stage: &str) -> Option<i64> {
    let suffix = stage.get(id.len() + 1..)?;
    let number = suffix.trim_end_matches("#f#").parse::<usize>().ok()?;
    if id == "act9mini" && suffix == "05#f#" {
        return Some(60);
    }
    let amounts: &[i64] = match id {
        "act7mini" => &[30, 30, 40, 40, 60],
        "act8mini" => &[30, 30, 40, 40, 50, 50, 60],
        "act9mini" => &[30, 30, 40, 50, 50, 70],
        "act10mini" => &[20, 20, 30, 30, 40, 40, 50, 50, 50, 50],
        _ => &[20, 20, 30, 30, 40, 40, 50, 50],
    };
    amounts.get(number.checked_sub(1)?).copied()
}

pub(crate) fn adjust_first_rewards(package: &Package, stage: &str, rewards: &mut [RewardBundle]) {
    let id = some_or!(stage_activity(stage).filter(|id| modern_basic(package, id).is_some()), return);
    let token = some_or!(modern_token(package, id), return);
    if let Some(count) = first_coin(id, stage) {
        for reward in rewards.iter_mut().filter(|reward| reward.id == token) {
            reward.count = count;
        }
    }
}

fn grant_token(
    round: DropRound<'_>,
    drops: &mut Drops,
    token: &str,
    own_stage: bool,
    extra_zones: Option<List<'_>>,
) -> bool {
    let DropRound { stage, rank, ap_charged, .. } = round;
    let eligible = if own_stage {
        stage.drop_entries.iter().any(|entry| entry.item_id == token && entry.drop_type == 3)
    } else {
        strings(extra_zones).any(|zone| zone == stage.zone_id)
    };
    let count = if rank == COMPLETE_STATE { ap_charged } else { ap_charged / 2 };
    if !eligible || count <= 0 {
        return false;
    }
    let rewards = if own_stage { &mut drops.unusual } else { &mut drops.additional };
    rewards.push(RewardBundle::new(token, count, "ACTIVITY_ITEM"));
    true
}

pub(crate) fn adjust_drops(round: DropRound<'_>, drops: &mut Drops) -> bool {
    let DropRound { package, stage, started_at, .. } = round;
    adjust_first_rewards(package, &stage.stage_id, &mut drops.first);
    let mut changed = false;
    let stage_activity = stage_activity(&stage.stage_id);
    for row in detail_rows(package) {
        let Some(id) = row.str("Key") else { continue };
        let basic = some_or!(modern_basic(package, id), continue);
        if !ActivityPeriod::Play.contains_with_positive_start(basic, started_at) {
            continue;
        }
        let data = some_or!(row.table("Value"), continue);
        let token = some_or!(data.str("TokenItemId"), continue);
        drops.unusual.retain(|reward| reward.id != token);
        let own_stage = stage_activity == Some(id);
        if own_stage || !stage.stage_id.starts_with("hard_") {
            changed |= grant_token(round, drops, token, own_stage, data.list("ExtraDropZoneList"));
        }
    }
    changed |= legacy::adjust_drops(round, drops);
    changed
}

pub(crate) fn battle_favor<'a>(
    package: Option<&'a Package>,
    now: i64,
    stage: &str,
) -> RuleResult<Vec<&'a str>> {
    let package = some_or!(package, return Ok(Vec::new()));
    let record = some_or!(package.record(STAGE_TABLE, "Stages", stage), return Ok(Vec::new()));
    let zone = record.str("ZoneId");
    let mut boosted = Vec::new();
    for row in detail_rows(package) {
        let Some(id) = row.str("Key") else { continue };
        let basic = some_or!(modern_basic(package, id), continue);
        let data = some_or!(row.table("Value"), continue);
        if ActivityPeriod::Play.contains_with_positive_start(basic, now)
            && (stage_activity(stage) == Some(id)
                || (!stage.starts_with("hard_")
                    && data.list("ExtraDropZoneList").is_some_and(|zones| {
                        (0..zones.len()).any(|index| zones.str(index) == zone)
                    })))
        {
            boosted.extend(favor_chars(data, now)?);
        }
    }
    Ok(boosted)
}
