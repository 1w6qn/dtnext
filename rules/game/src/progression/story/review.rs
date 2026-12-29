mod archive;
mod rewards;

use archive::{
    is_story_collection, package_story, review_exchange_available, review_group_available,
    settle_story_medals, story_in_group,
};
pub(crate) use archive::{
    chapter_archive_available, read_template_archive_once, seed_authored_template_plot,
    settle_open_archive_rewards, settle_template_collection_archives, story_review_entry_type,
    unlock_collection_story,
};
use rewards::{announcement_open, story_condition_met};
pub use rewards::{reward_group, trail_reward};

pub use dtnext_data::tables::{REVIEWS_CONTAINER, STORIES_CONTAINER, STORY_REVIEW_TABLE, STORY_TABLE};
use std::collections::BTreeSet;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::{april_fool, stage_state, window::ActivityPeriod};
use dtnext_rules_core::activity::story_collection::LEGACY_IDS;
use dtnext_rules_core::tables::{ACTIVITY_ENUM, HANDBOOK_TABLE};
use dtnext_rules_core::reward::merge_items;
use crate::grant::grant_rewards;
use crate::retro::{RestoreRewardOutcome, grant_restore_reward};
use crate::reward_claim::Selection;

pub use dtnext_rules_core::tables::STORY_REVIEW_META_TABLE;
pub const MINI_ACT_TRIAL_DATA: &str = "MiniActTrialData";
pub const MINI_ACT_TRIAL_MAP: &str = "MiniActTrialDataMap";
pub use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
pub const STORY_REVIEW_COIN: &str = "STORY_REVIEW_COIN";

const REVIEW: &str = "storyreview";

/// 回顾界面首次打开前就会读取两个字典。
pub fn ensure_initialized(state: &mut PlayerState) -> RuleResult<bool> {
    let mut missing = Vec::new();
    for key in ["groups", "tags"] {
        match state.object_row(&[REVIEW, key]) {
            Some(row) if row.is_object() => {}
            Some(row) if !row.is_null() => return Err(RuleError::internal("Invalid story review dictionary")),
            _ => missing.push(key),
        }
    }
    for key in &missing {
        state.set_value_with_delta_root(&[REVIEW], &[key], json!({}))?;
    }
    Ok(!missing.is_empty())
}

fn write_entry(state: &mut PlayerState, section: &str, key: &str, value: Value) -> RuleResult<bool> {
    if !state.contains(&[REVIEW]) {
        let mut root = json!({"groups": {}, "tags": {}});
        root[section][key] = value;
        return Ok(state.set_value(&[REVIEW], root)?);
    }
    if state.object_row(&[REVIEW, section]).is_some_and(|row| !row.is_object()) {
        return Ok(state.set_value_with_delta_root(&[REVIEW], &[section], json!({ (key): value }))?);
    }
    Ok(state.set_value_with_delta_root(&[REVIEW], &[section, key], value)?)
}

struct ReviewGroup<'a> {
    id: &'a str,
    data: Value,
}

impl<'a> ReviewGroup<'a> {
    fn load(state: &mut PlayerState, id: &'a str) -> Self {
        Self {
            id,
            data: state.get(&[REVIEW, "groups", id]).unwrap_or_else(|| json!({"rts": -1, "stories": []})),
        }
    }

    fn unlocked(&self, story_id: &str) -> bool {
        self.data["stories"].array_items().any(|story| story.field_str("id") == Some(story_id))
    }

    fn seed(&mut self, story_id: &str, now: i64, rc: i64) -> bool {
        let Some(group) = self.data.as_object_mut() else { return false };
        let Some(stories) = group.entry("stories").or_insert_with(|| json!([])).as_array_mut() else {
            return false;
        };
        if stories.iter().any(|story| story.field_str("id") == Some(story_id)) {
            return false;
        }
        stories.push(json!({ "id": story_id, "uts": now, "rc": rc }));
        true
    }

    fn store(self, state: &mut PlayerState) -> RuleResult<bool> {
        write_entry(state, "groups", self.id, self.data)
    }
}

// 密录没有 RequiredStages，资格由 addonStory/unlock 记录证明。
fn character_story_unlocked(
    state: &mut PlayerState,
    package: &Package,
    group_id: &str,
    now: i64,
) -> Option<bool> {
    package.records(HANDBOOK_TABLE, "HandbookDict").find_map(|(char_id, character)| {
        let group = character.list("HandbookAvgList")?.find_by_str("StorySetId", group_id)?;
        Some(group.i64("StoryGetTime")? <= now
            && state.get_i64_or_zero(&["troop", "addon", char_id, "story", group_id, "fts"]) > 0)
    })
}

fn stage_matches(state: &mut PlayerState, condition: Record<'_>) -> bool {
    let Some(id) = condition.nonempty_str("StageId") else { return false };
    let Some((min, max)) = condition.enum_value("MinState").zip(condition.enum_value("MaxState")) else {
        return false;
    };
    (min..=max).contains(&stage_state(state, id))
}

/// StoryReviewInfoClientData 的 RequiredStages 是 PlayerStageState 的闭区间；StageCount 是
/// 所需满足的条件条数，不是关卡星数。未玩过的关卡状态按 UNLOCKED(0) 处理。
fn story_stage_conditions_met(state: &mut PlayerState, story: &Record<'_>) -> bool {
    let Some(needed) = story.i64("StageCount").and_then(|count| usize::try_from(count).ok()) else {
        return false;
    };
    story.records("RequiredStages").filter(|row| stage_matches(state, *row)).take(needed).count() == needed
}

/// 只用于缺失条目的事件补建，已有解锁记录是权威。每条剧情至多有一个前置。
fn story_can_seed<'a>(
    state: &mut PlayerState,
    package: &Package,
    saved: &ReviewGroup<'_>,
    now: i64,
    group: &Record<'a>,
    mut story: Record<'a>,
) -> bool {
    let group_id = saved.id;
    let mut visiting = BTreeSet::new();
    loop {
        let Some(id) = story.str("StoryId") else { return false };
        if saved.unlocked(id) {
            return true;
        }
        if !visiting.insert(id) || !chapter_archive_available(group, now)
            || !review_group_available(state, package, group_id, group, now)
        {
            return false;
        }
        let kind = story.enum_name("UnLockType", STORY_REVIEW_UNLOCK_ENUM);
        match kind {
            Some("STAGE_CLEAR") => {
                if story.i64("StageCount") == Some(0) {
                    if let Some(unlocked) = character_story_unlocked(state, package, group_id, now) {
                        return unlocked;
                    }
                }
                if !story_stage_conditions_met(state, &story) {
                    return false;
                }
            }
            Some("BY_START_TIME" | "NOTHING") => {}
            // USE_ITEM 只能通过扣碎片或已有解锁记录进入，未知类型同样不补建。
            _ => return false,
        }
        let Some(prior) = story.nonempty_str("StoryDependence") else { return true };
        // V080 主线中有按自己关卡条件独立开放的条目，StoryDependence 指向自身。
        if prior == id && kind == Some("STAGE_CLEAR") && story.i64("StageCount").is_some_and(|count| count > 0)
            && story_review_entry_type(group) == Some("MAINLINE")
        {
            return true;
        }
        if saved.unlocked(prior) {
            return true;
        }
        let Some(previous) = story_in_group(group, prior) else { return false };
        story = previous;
    }
}

// uts 记录剧情完成时间，不表示已阅读或已开放回顾。展示和阅读仍受回顾排期限制。
pub(crate) fn record_completed_activity_plot(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
    stage: &Record<'_>,
) -> RuleResult<bool> {
    if now <= 0 || stage.bool("IsStoryOnly") != Some(true) {
        return Ok(false);
    }
    // The prefix is only a fast lookup hint. The native group, exact stage condition
    // and scene definition below prove the association before any state is changed.
    let (group_id, _) = some_or!(stage_id.split_once('_'), return Ok(false));
    let code = some_or!(stage.nonempty_str("Code"), return Ok(false));
    let chapter = some_or!(package.story_review(group_id), return Ok(false));
    if story_review_entry_type(&chapter) != Some("ACTIVITY")
        || !chapter.i64("StartShowTime").is_some_and(|start| {
            start > 0 && chapter.i64("StartTime").is_some_and(|play| play > 0 && start > play)
        })
        || chapter.list("Rewards").is_some_and(|rewards| !rewards.is_empty())
        || chapter.nonempty_str("StoryCompleteMedalId").is_some()
    {
        return Ok(false);
    }
    let mut matches = chapter.records("InfoUnlockDatas").filter(|story| {
        story.str("StoryCode") == Some(code)
            && story.str("StoryGroup") == Some(group_id)
            && story.i64("StoryCanEnter") == Some(1)
            && story.i64("StoryCanShow") == Some(1)
            && story.enum_name("UnLockType", STORY_REVIEW_UNLOCK_ENUM) == Some("BY_START_TIME")
            && story.i64("StageCount") == Some(1)
            && story.nonempty_str("StoryDependence").is_none()
            && story.list("RequiredStages").is_some_and(|stages| {
                stages.len() == 1
                    && stages.table(0).and_then(|cond| cond.str("StageId")) == Some(stage_id)
            })
    });
    let story = some_or!(matches.next(), return Ok(false));
    if matches.next().is_some() || !story_stage_conditions_met(state, &story) {
        return Ok(false);
    }
    let story_id = some_or!(story.nonempty_str("StoryId"), return Ok(false));
    let story_txt = some_or!(story.nonempty_str("StoryTxt"), return Ok(false));
    let authored = some_or!(package.story(story_txt), return Ok(false));
    if authored.require_bool("Disabled")?
        || (authored.require_bool("NeedCommit")?
            && !state.get(&["status", "flags"]).is_some_and(|flags| {
                flags.get(story_txt).and_then(Value::as_i64).is_some_and(|n| n > 0)
            }))
    {
        return Ok(false);
    }
    let mut saved = ReviewGroup::load(state, group_id);
    if !saved.seed(story_id, now, 0) {
        return Ok(false);
    }
    saved.store(state)
}

fn group_key_of(state: &mut PlayerState, story_id: &str) -> String {
    let mut key = story_id;
    loop {
        if state.contains(&[REVIEW, "groups", key]) {
            return key.to_owned();
        }
        let Some((prefix, _)) = key.rsplit_once('_') else { break };
        key = prefix;
    }
    let first = key;
    if first.contains("min") && !first.contains("mini") {
        return format!("{first}i");
    }
    first.to_string()
}

fn trial_group<'a>(package: &'a Package, group_id: &str) -> Option<Record<'a>> {
    package.root(STORY_REVIEW_META_TABLE)?
        .table(MINI_ACT_TRIAL_DATA)?.dict_record(MINI_ACT_TRIAL_MAP, group_id)
}

pub fn mark_story_acce_known(state: &mut PlayerState) -> RuleResult<bool> {
    write_entry(state, "tags", "knownStoryAcceleration", json!(1))
}

// 缺失条目仅在显式上报阅读时补建，不能在登录时回算。
pub fn read_story(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    story_id: &str,
) -> RuleResult<Option<i64>> {
    if let Some((id @ "act45side", _)) = story_id.split_once('_') {
        if package
            .and_then(|pkg| pkg.story_review(id))
            .and_then(|row| row.i64("StartShowTime"))
            .is_none()
        {
            return Ok(None);
        }
    }
    let key = group_key_of(state, story_id);
    if let Some(pkg) = package {
        if let Some(group) = pkg.story_review(&key) {
            if !chapter_archive_available(&group, now)
                || (story_review_entry_type(&group) == Some("NONE")
                    && character_story_unlocked(state, pkg, &key, now) == Some(false))
                || (is_story_collection(&group) && !review_group_available(state, pkg, &key, &group, now))
            {
                return Ok(None);
            }
        }
    }
    let mut saved = ReviewGroup::load(state, &key);
    let existing = saved.data.get_mut("stories").and_then(Value::as_array_mut)
        .and_then(|stories| stories.iter_mut().find(|row| row.field_str("id") == Some(story_id)));
    if let Some(story) = existing {
        // 客户端 rc/readCount 是 int。
        let count = story["rc"].i64_or_zero().clamp(0, i32::MAX as i64 - 1) + 1;
        story["rc"] = json!(count);
        saved.store(state)?;
        return Ok(Some(count));
    }
    let Some(package) = package else { return Ok(None) };
    let Some((id, group, story)) = package_story(package, story_id) else { return Ok(None) };
    let mut saved = if id == key { saved } else { ReviewGroup::load(state, &id) };
    if !story_can_seed(state, package, &saved, now, &group, story)
        || !saved.seed(story_id, now, 1)
    {
        return Ok(None);
    }
    saved.store(state)?;
    settle_story_medals(state, package, now, &id)?;
    Ok(Some(1))
}

pub const STORY_REVIEW_UNLOCK_ENUM: &str = "enum__Torappu_StoryReviewUnlockType";

fn coin_cost(entry: Record<'_>) -> RuleResult<(&str, i64)> {
    let item = entry.nonempty_str("CostItemId").or_internal("剧情解锁缺少消耗物品")?;
    let count = entry.i64("CostItemCount").filter(|n| *n > 0).or_internal("剧情解锁消耗数量无效")?;
    Ok((item, count))
}

// 仅 USE_ITEM 可扣碎片解锁，不能用碎片绕过关卡或时间门槛。
pub fn unlock_story_by_coin(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    story_id: &str,
) -> RuleResult<Option<i64>> {
    let package = package.or_internal("内容包未加载，无法校验剧情解锁条件")?;
    let (group_key, group_def, story) = some_or!(package_story(package, story_id), return Ok(None));
    if !review_exchange_available(state, package, &group_key, &group_def, now) {
        return Ok(None);
    }
    if story.require_enum("UnLockType", STORY_REVIEW_UNLOCK_ENUM)? != "USE_ITEM" {
        return Ok(None);
    }
    let (item, count) = coin_cost(story)?;
    let mut saved = ReviewGroup::load(state, &group_key);
    if !saved.seed(story_id, now, 0) {
        return Ok(None);
    }
    RuleError::reject_if(state.inventory_count(item) < count, "事相碎片不足")?;
    dtnext_rules_core::item::Resource::Inventory(item).debit(state, Some((package, now)), "事相碎片", count)?;
    saved.store(state)?;
    settle_story_medals(state, package, now, &group_key)?;
    Ok(Some(now))
}

// Repeatable 只允许重复播放，CompletedRewards 仍只发一次。
pub fn finish_story(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    story_id: &str,
) -> RuleResult<Vec<RewardBundle>> {
    let package = package.or_internal("内容包未加载，无法校验剧情")?;
    let Some(story) = package.story(story_id) else {
        return Err(RuleError::bad_request(format!("未知剧情：{story_id}")));
    };
    let mut flags = state
        .get(&["status", "flags"])
        .unwrap_or_else(|| Value::Object(Map::new()));
    let map = flags.as_object_mut().or_internal("剧情完成标记不是对象")?;
    if map.get(story_id).and_then(Value::as_i64).unwrap_or(0) > 0
        || story.require_bool("Disabled")?
        || !story.require_bool("NeedCommit")?
        || !announcement_open(package, story, now)?
    {
        return Ok(Vec::new());
    }
    if let Some(condition) = story.table("Condition") {
        if !story_condition_met(state, &condition, map)? {
            return Ok(Vec::new());
        }
    }
    map.insert(story_id.to_string(), json!(1));
    for flag in dtnext_data::record::strings(story.list("SetFlags")).filter(|flag| !flag.is_empty()) {
        map.insert(flag.to_string(), json!(1));
    }
    let list = story.table_list_or_empty("CompletedRewards").or_internal("剧情完成奖励列表无效")?;
    let rewards = RewardBundle::from_list(package, list)?;
    let items = grant_rewards(state, Some(package), now, &rewards)?;
    let progress = state.get_i64_or_zero(&["status", "progress"]);
    let target = story.require_i64("SetProgress")?;
    if target > progress {
        state.set_i64(&["status", "progress"], target)?;
    }
    state.set_value(&["status", "flags"], flags)?;
    Ok(items)
}
