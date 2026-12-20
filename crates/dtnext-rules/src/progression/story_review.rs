// 回顾组与 status.flags 可能是 Raw 叶子，须整体读写。

use std::collections::BTreeSet;

use dtnext_data::{Package, Record};
use dtnext_rules_core::activity::{april_fool, window::ActivityPeriod};
use dtnext_rules_core::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_ENUM, ACTIVITY_TABLE, HANDBOOK_TABLE};
use dtnext_rules_core::reward::{merge_items, RewardBundle};
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::grant::grant_rewards;
use crate::retro::{RestoreRewardOutcome, grant_restore_reward, restore_already_owned};
use crate::{GrantedItem, RuleError};

pub const STORY_REVIEW_TABLE: &str = "story_review_table";
pub const REVIEWS_CONTAINER: &str = "StoryReviews";
pub const STORY_TABLE: &str = "story_table";
pub const STORIES_CONTAINER: &str = "Stories";
pub use dtnext_rules_core::tables::{STORY_REVIEW_META_TABLE, STORY_REVIEW_META_ROOT_CLASS};
pub const MINI_ACT_TRIAL_DATA: &str = "MiniActTrialData";
pub const MINI_ACT_TRIAL_MAP: &str = "MiniActTrialDataMap";
pub use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
pub const STORY_REVIEW_COIN: &str = "STORY_REVIEW_COIN";

fn empty_review() -> Value {
    json!({"groups":{},"tags":{}})
}

/// The native archive track point and AVG controller read these dictionaries
/// even when the player has never unlocked a chapter or seen the fast-play tip.
pub fn ensure_initialized(state: &mut PlayerState) -> Result<bool, RuleError> {
    let existing = state.get(&["storyreview"]);
    let mut review = match existing {
        None | Some(Value::Null) => return write_review(state, empty_review()),
        Some(Value::Object(review)) => review,
        Some(_) => return Err(RuleError::internal("Invalid story review partition")),
    };
    let mut changed = false;
    for key in ["groups", "tags"] {
        match review.get(key) {
            None | Some(Value::Null) => {
                review.insert(key.to_string(), json!({}));
                changed = true;
            }
            Some(Value::Object(_)) => {}
            Some(_) => return Err(RuleError::internal("Invalid story review dictionary")),
        }
    }
    if !changed {
        return Ok(false);
    }
    write_review(state, Value::Object(review))
}

fn review_value(state: &mut PlayerState) -> Value {
    state.get(&["storyreview"]).unwrap_or_else(empty_review)
}

fn groups_mut(review: &mut Value) -> &mut Map<String, Value> {
    let root = review
        .as_object_mut()
        .expect("storyreview partition must be an object");
    if !root.get("groups").map(Value::is_object).unwrap_or(false) {
        root.insert("groups".to_string(), Value::Object(Map::new()));
    }
    root.get_mut("groups")
        .and_then(Value::as_object_mut)
        .expect("groups just ensured")
}

fn write_review(state: &mut PlayerState, review: Value) -> Result<bool, RuleError> {
    Ok(state.set_value(&["storyreview"], review)?)
}

// 回顾组键可含下划线，须用内容表确认剧情归属，不能只截取 storyId 前缀。
fn package_story<'a>(
    package: &'a Package,
    story_id: &str,
) -> Option<(String, Record<'a>, Record<'a>)> {
    let keys = package.keys(STORY_REVIEW_TABLE, REVIEWS_CONTAINER)?;
    for group_id in keys {
        let Some(record) = package.record(STORY_REVIEW_TABLE, REVIEWS_CONTAINER, group_id.as_str())
        else {
            continue;
        };
        let Some(list) = record.list("InfoUnlockDatas") else {
            continue;
        };
        for index in 0..list.len() {
            let Some(entry) = list.table(index) else {
                continue;
            };
            if entry.str("StoryId") == Some(story_id) {
                return Some((group_id, record, entry));
            }
        }
    }
    None
}

fn story_in_group<'a>(group: &Record<'a>, story_id: &str) -> Option<Record<'a>> {
    let list = group.list("InfoUnlockDatas")?;
    (0..list.len()).find_map(|index| {
        let entry = list.table(index)?;
        (entry.str("StoryId") == Some(story_id)).then_some(entry)
    })
}

fn story_review_entry_type<'a>(group: &Record<'_>, package: &'a Package) -> Option<&'a str> {
    // FlatBuffers 会省略默认枚举值；密录的 EntryType 正是这种情形。
    package.enum_name(
        "enum__Torappu_StoryReviewEntryType",
        group.i64("EntryType").unwrap_or_default(),
    )
}

fn is_story_collection(group: &Record<'_>, package: &Package) -> bool {
    story_review_entry_type(group, package) == Some("MINI_ACTIVITY")
}

// 活动关卡可先于回顾窗口开放，回顾时间不能限制关卡和剧情结算。
fn chapter_archive_available(group: &Record<'_>, package: &Package, now: i64) -> bool {
    if !matches!(story_review_entry_type(group, package), Some("ACTIVITY" | "MAINLINE")) {
        return true;
    }
    group
        .i64("StartShowTime")
        .filter(|start| *start > 0)
        .unwrap_or_else(|| group.i64("StartTime").unwrap_or(0))
        <= now
        && group
            .i64("EndShowTime")
            .is_none_or(|end| end < 0 || now <= end)
}

fn collection_archive_open(group_id: &str, group: &Record<'_>, now: i64) -> bool {
    // 联动公告明确说明「好久不见」不收录，内容表以 2099 年时间占位。
    group_id != "act13mini"
        && group
            .i64("StartShowTime")
            .is_some_and(|start| start > 0 && start <= now)
        && group
            .i64("EndShowTime")
            .is_none_or(|end| end < 0 || now <= end)
}

fn review_group_available(
    state: &mut PlayerState,
    package: &Package,
    group_id: &str,
    group: &Record<'_>,
    now: i64,
) -> bool {
    if !is_story_collection(group, package) {
        return group.i64("StartTime").unwrap_or(0) <= now;
    }
    if collection_archive_open(group_id, group, now) {
        return true;
    }
    crate::story_collection::reward_open(package, group_id, now)
        && crate::story_collection::entered(state)
}

fn review_exchange_available(
    state: &mut PlayerState,
    package: &Package,
    group_id: &str,
    group: &Record<'_>,
    now: i64,
) -> bool {
    if matches!(group_id, "act4d0" | "act6d5" | "act7d5") {
        // 原活动的解锁入口是累计进度奖励。战地秘闻的归档日期与原活动余下的领取期重叠。
        return collection_archive_open(group_id, group, now)
            && !crate::story_collection::reward_open(package, group_id, now);
    }
    review_group_available(state, package, group_id, group, now)
}

fn story_is_unlocked(groups: &Map<String, Value>, group_id: &str, story_id: &str) -> bool {
    groups
        .get(group_id)
        .and_then(|group| group.get("stories"))
        .and_then(Value::as_array)
        .is_some_and(|stories| {
            stories
                .iter()
                .any(|story| story.get("id").and_then(Value::as_str) == Some(story_id))
        })
}

// 密录没有 RequiredStages，资格由 addonStory/unlock 记录证明。
fn character_story_unlocked(
    state: &mut PlayerState,
    package: &Package,
    group_id: &str,
    now: i64,
) -> Option<bool> {
    for char_id in package.keys(HANDBOOK_TABLE, "HandbookDict")? {
        let Some(character) = package.record(HANDBOOK_TABLE, "HandbookDict", &char_id)
        else {
            continue;
        };
        let Some(groups) = character.list("HandbookAvgList") else {
            continue;
        };
        for index in 0..groups.len() {
            let Some(group) = groups.table(index) else {
                continue;
            };
            if group.str("StorySetId") == Some(group_id) {
                return Some(
                    !group.i64("StoryGetTime").is_some_and(|start| start > now)
                        && state.get_i64(&["troop", "addon", &char_id, "story", group_id, "fts"])
                            .is_some_and(|fts| fts > 0),
                );
            }
        }
    }
    None
}

/// StoryReviewInfoClientData 的 RequiredStages 是 PlayerStageState 的闭区间；StageCount 是
/// 所需满足的条件条数，不是关卡星数。未玩过的关卡状态按 UNLOCKED(0) 处理。
fn story_stage_conditions_met(state: &mut PlayerState, story: &Record<'_>) -> bool {
    let needed = story.i64("StageCount").unwrap_or(0).max(0) as usize;
    if needed == 0 {
        return true;
    }
    let Some(conditions) = story.list("RequiredStages") else {
        return false;
    };
    let mut matched = 0;
    for index in 0..conditions.len() {
        let Some(condition) = conditions.table(index) else {
            continue;
        };
        let Some(stage_id) = condition.str("StageId").filter(|id| !id.is_empty()) else {
            continue;
        };
        let current = state
            .get_i64(&["dungeon", "stages", stage_id, "state"])
            .unwrap_or(0);
        let min = condition.i64("MinState").unwrap_or(0);
        let max = condition.i64("MaxState").unwrap_or(0);
        if min <= current && current <= max {
            matched += 1;
            if matched >= needed {
                return true;
            }
        }
    }
    false
}

/// 只用于缺失条目的事件补建；已有解锁记录是权威，不重算或撤销。
fn story_can_seed(
    state: &mut PlayerState,
    package: &Package,
    groups: &Map<String, Value>,
    now: i64,
    group_id: &str,
    group: &Record<'_>,
    story: &Record<'_>,
    visiting: &mut BTreeSet<String>,
) -> bool {
    let Some(story_id) = story.str("StoryId") else {
        return false;
    };
    if story_is_unlocked(groups, group_id, story_id) {
        return true;
    }
    if !visiting.insert(story_id.to_string()) {
        return false;
    }
    let eligible = (|| {
        if !chapter_archive_available(group, package, now)
            || !review_group_available(state, package, group_id, group, now)
        {
            return false;
        }
        let kind = package.enum_name(
            STORY_REVIEW_UNLOCK_ENUM,
            story.i64("UnLockType").unwrap_or(0),
        );
        match kind {
            Some("STAGE_CLEAR") => {
                if story.i64("StageCount").unwrap_or(0) == 0 {
                    if let Some(unlocked) = character_story_unlocked(state, package, group_id, now) {
                        return unlocked;
                    }
                }
                if !story_stage_conditions_met(state, story) {
                    return false;
                }
            }
            Some("BY_START_TIME") | Some("NOTHING") => {}
            // USE_ITEM 只能通过扣碎片或已有解锁记录进入；未知解锁类型同样不补建。
            _ => return false,
        }
        let Some(dependence) = story.str("StoryDependence").filter(|id| !id.is_empty()) else {
            return true;
        };
        // V080 主线中有按自己关卡条件独立开放的条目，StoryDependence 指向自身。
        // 仅在刚刚通过实际关卡条件后视作本条；其他循环依赖仍由 visiting 拒绝。
        if dependence == story_id && kind == Some("STAGE_CLEAR")
            && story.i64("StageCount").is_some_and(|count| count > 0)
            && story_review_entry_type(group, package) == Some("MAINLINE")
        {
            return true;
        }
        if story_is_unlocked(groups, group_id, dependence) {
            return true;
        }
        // 前置剧情可能也尚未播种，递归核验其内容表资格，不能只因存档缺条目就跳过条件。
        let Some(previous) = story_in_group(group, dependence) else {
            return false;
        };
        story_can_seed(
            state, package, groups, now, group_id, group, &previous, visiting,
        )
    })();
    visiting.remove(story_id);
    eligible
}

fn ensure_group<'a>(
    groups: &'a mut Map<String, Value>,
    group_id: &str,
) -> Option<&'a mut Map<String, Value>> {
    if !groups.contains_key(group_id) {
        groups.insert(group_id.to_string(), json!({ "rts": -1, "stories": [] }));
    }
    groups.get_mut(group_id).and_then(Value::as_object_mut)
}

fn seed_story(group: &mut Map<String, Value>, story_id: &str, now: i64, rc: i64) -> bool {
    let stories = group
        .entry("stories")
        .or_insert_with(|| Value::Array(Vec::new()));
    let Some(stories) = stories.as_array_mut() else {
        return false;
    };
    if stories
        .iter()
        .any(|story| story.get("id").and_then(Value::as_str) == Some(story_id))
    {
        return false;
    }
    stories.push(json!({ "id": story_id, "uts": now, "rc": rc }));
    true
}

// 新档模板完成剧情后，回顾条目仍须保持未读。
pub(crate) fn seed_authored_template_plot(
    state: &mut PlayerState, package: &Package, now: i64, group_id: &str, story_id: &str,
) -> Result<bool, RuleError> {
    let Some(group) = package.record(STORY_REVIEW_TABLE, REVIEWS_CONTAINER, group_id) else {
        return Ok(false);
    };
    let kind = story_review_entry_type(&group, package);
    if !matches!(kind, Some("MAINLINE" | "ACTIVITY"))
        || !review_group_available(state, package, group_id, &group, now)
    {
        return Ok(false);
    }
    if kind == Some("MAINLINE") && !chapter_archive_available(&group, package, now) {
        return Ok(false);
    }
    if kind == Some("ACTIVITY") {
        let Some(row) = package.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, group_id) else {
            return Ok(false);
        };
        if !ActivityPeriod::Play.contains_with_positive_start(row, now) { return Ok(false); }
    }
    let Some(plot) = story_in_group(&group, story_id) else { return Ok(false); };
    if plot.i64("StoryCanEnter") != Some(1) || plot.i64("StoryCanShow") != Some(1) {
        return Ok(false);
    }
    let Some(required) = plot.list("RequiredStages").filter(|list| list.len() == 1) else {
        return Ok(false);
    };
    let Some(stage_id) = required.table(0).and_then(|item| item.str("StageId")) else {
        return Ok(false);
    };
    let Some(stage) = crate::activities::shared::stages::stage_record_at(package, stage_id, now) else {
        return Ok(false);
    };
    if stage.bool("IsStoryOnly") != Some(true)
        || crate::activities::shared::stages::stage_not_open_yet(package, stage_id, now)
        || !story_stage_conditions_met(state, &plot)
    {
        return Ok(false);
    }
    let Some(script) = plot.str("StoryTxt").filter(|s| !s.is_empty()) else { return Ok(false); };
    let Some(authored) = package.record(STORY_TABLE, STORIES_CONTAINER, script) else {
        return Ok(false);
    };
    if authored.bool("Disabled") == Some(true)
        || authored.table("Condition").and_then(|condition| condition.list("ExcludedFlags"))
            .is_some_and(|flags| !flags.is_empty())
    {
        // A template must not select a mutually exclusive player branch.
        return Ok(false);
    }
    let mut review = review_value(state);
    let groups = groups_mut(&mut review);
    if story_is_unlocked(groups, group_id, story_id)
        || plot.str("StoryDependence").filter(|id| !id.is_empty() && *id != story_id)
            .is_some_and(|prior| !story_is_unlocked(groups, group_id, prior))
    {
        return Ok(false);
    }
    let mut candidate = state.fork();
    if authored.bool("NeedCommit") == Some(true) {
        finish_story(&mut candidate, Some(package), now, script)?;
        if candidate.get_i64(&["status", "flags", script]).unwrap_or(0) <= 0 {
            return Ok(false);
        }
    }
    let added = if kind == Some("ACTIVITY") {
        if !record_completed_activity_plot(&mut candidate, package, now, stage_id, &stage)? {
            false
        } else {
            let mut updated = review_value(&mut candidate);
            story_is_unlocked(groups_mut(&mut updated), group_id, story_id)
        }
    } else if story_can_seed(&mut candidate, package, groups, now, group_id, &group, &plot, &mut BTreeSet::new()) {
        let mut candidate_review = review_value(&mut candidate);
        let added = ensure_group(groups_mut(&mut candidate_review), group_id)
            .is_some_and(|bound| seed_story(bound, story_id, now, 0));
        if added { write_review(&mut candidate, candidate_review)?; }
        added
    } else { false };
    if added { *state = candidate; }
    Ok(added)
}

pub(crate) fn settle_template_collection_archives(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let mut ids = package.keys(STORY_REVIEW_TABLE, REVIEWS_CONTAINER).unwrap_or_default();
    ids.sort_unstable();
    for group_id in ids {
        let Some(group) = package.record(STORY_REVIEW_TABLE, REVIEWS_CONTAINER, &group_id) else {
            continue;
        };
        if !is_story_collection(&group, package)
            || !collection_archive_open(&group_id, &group, now)
            || !review_exchange_available(state, package, &group_id, &group, now)
        {
            continue;
        }
        if let Some(stories) = group.list("InfoUnlockDatas") {
            for row in stories.records() {
                let Some(id) = row.str("StoryId").filter(|id| !id.is_empty()) else { continue; };
                // Archived mini-activities advertise only StoryCanShow;
                // the exchange itself is what makes the story enterable.
                if row.i64("StoryCanShow") != Some(1) {
                    continue;
                }
                let unlock = row.i64("UnLockType").and_then(|n| {
                    package.enum_name(STORY_REVIEW_UNLOCK_ENUM, n)
                });
                match unlock {
                    Some("USE_ITEM") => {
                        let Some(cost) = coin_story(package, &group_id, id) else { continue; };
                        if state.inventory_count(&cost.item_id) >= cost.count {
                            unlock_story_by_coin(state, Some(package), now, id)?;
                        }
                        let mut review = review_value(state);
                        if !story_is_unlocked(groups_mut(&mut review), &group_id, id) {
                            continue;
                        }
                    }
                    Some("BY_START_TIME" | "NOTHING") => {}
                    // A historical battle-based unlock is not a coin exchange.
                    _ => continue,
                }
                read_template_archive_once(state, package, now, &group_id, id)?;
            }
        }
        reward_group(state, Some(package), now, &group_id)?;
        if let Some(trials) = trial_group(package, &group_id)
            .and_then(|row| row.list("RewardList"))
        {
            let ids: Vec<_> = trials.records().filter_map(|row| row.str("TrialRewardId"))
                .map(str::to_owned).collect();
            trail_reward(state, Some(package), now, &group_id, &ids)?;
        }
    }
    Ok(())
}

pub(crate) fn settle_open_archive_rewards(
    state: &mut PlayerState, package: &Package, now: i64,
) -> Result<(usize, usize), RuleError> {
    let ids = state.object_keys(&["storyreview", "groups"]).unwrap_or_default();
    let mut groups = 0;
    let mut trials_claimed = 0;
    for id in ids {
        if !reward_group(state, Some(package), now, &id)?.is_empty() {
            groups += 1;
        }
        let Some(trials) = trial_group(package, &id).and_then(|row| row.list("RewardList")) else {
            continue;
        };
        let configured: Vec<_> = trials.records().filter_map(|row| row.str("TrialRewardId"))
            .map(str::to_owned).collect();
        let claimed = |current: &mut PlayerState| current.get(&["storyreview", "groups", &id, "trailRewards"])
            .and_then(|value| value.as_array().map(Vec::len)).unwrap_or(0);
        let before = claimed(state);
        trail_reward(state, Some(package), now, &id, &configured)?;
        trials_claimed += claimed(state).saturating_sub(before);
    }
    Ok((groups, trials_claimed))
}

pub(crate) fn read_template_archive_once(
    state: &mut PlayerState, package: &Package, now: i64, group_id: &str, story_id: &str,
) -> Result<(), RuleError> {
    let already_read = state.get(&["storyreview", "groups", group_id, "stories"])
        .as_ref().and_then(Value::as_array).is_some_and(|rows| rows.iter().any(|row| {
            row["id"].as_str() == Some(story_id) && row["rc"].as_i64().is_some_and(|count| count > 0)
        }));
    if !already_read {
        read_story(state, Some(package), now, story_id)?;
    }
    Ok(())
}

fn settle_story_medals(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    group: &str,
) -> Result<(), RuleError> {
    let medals = crate::medal_progress::settle_story_group_medals(state, package, now, group)?;
    crate::system_push::enqueue_medals(state, medals.finished_ids)
}

pub(crate) fn unlock_collection_story(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    group_id: &str,
    story_id: &str,
) -> Result<bool, RuleError> {
    let Some(definition) = package.record(STORY_REVIEW_TABLE, REVIEWS_CONTAINER, group_id) else {
        return Ok(false);
    };
    if !is_story_collection(&definition, package) || story_in_group(&definition, story_id).is_none() {
        return Ok(false);
    }
    let mut review = review_value(state);
    let Some(group) = ensure_group(groups_mut(&mut review), group_id) else {
        return Ok(false);
    };
    if !seed_story(group, story_id, now, 0) {
        return Ok(false);
    }
    let mut prepared = state.fork();
    write_review(&mut prepared, review)?;
    settle_story_medals(&mut prepared, package, now, group_id)?;
    *state = prepared;
    Ok(true)
}

// uts 记录剧情完成时间，不表示已阅读或已开放回顾。展示和阅读仍受回顾排期限制。
pub(crate) fn record_completed_activity_plot(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
    stage: &Record<'_>,
) -> Result<bool, RuleError> {
    if now <= 0 || stage.bool("IsStoryOnly") != Some(true) {
        return Ok(false);
    }
    // The prefix is only a fast lookup hint. The native group, exact stage condition
    // and scene definition below prove the association before any state is changed.
    let Some((group_id, _)) = stage_id.split_once('_') else {
        return Ok(false);
    };
    let Some(code) = stage.str("Code").filter(|code| !code.is_empty()) else {
        return Ok(false);
    };
    let Some(chapter) = package.record(STORY_REVIEW_TABLE, REVIEWS_CONTAINER, group_id) else {
        return Ok(false);
    };
    if story_review_entry_type(&chapter, package) != Some("ACTIVITY")
        || !chapter.i64("StartShowTime").is_some_and(|start| {
            start > 0 && chapter.i64("StartTime").is_some_and(|play| play > 0 && start > play)
        })
        || chapter.list("Rewards").is_some_and(|rewards| !rewards.is_empty())
        || chapter.str("StoryCompleteMedalId").is_some_and(|medal| !medal.is_empty())
    {
        return Ok(false);
    }
    let Some(rows) = chapter.list("InfoUnlockDatas") else {
        return Ok(false);
    };
    let mut matches = (0..rows.len()).filter_map(|i| rows.table(i)).filter(|story| {
        story.str("StoryCode") == Some(code)
            && story.str("StoryGroup") == Some(group_id)
            && story.i64("StoryCanEnter") == Some(1)
            && story.i64("StoryCanShow") == Some(1)
            && story.i64("UnLockType").and_then(|kind| {
                package.enum_name(STORY_REVIEW_UNLOCK_ENUM, kind)
            }) == Some("BY_START_TIME")
            && story.i64("StageCount") == Some(1)
            && !story.str("StoryDependence").is_some_and(|dep| !dep.is_empty())
            && story.list("RequiredStages").is_some_and(|stages| {
                stages.len() == 1
                    && stages.table(0).and_then(|cond| cond.str("StageId")) == Some(stage_id)
            })
    });
    let Some(story) = matches.next() else {
        return Ok(false);
    };
    if matches.next().is_some() || !story_stage_conditions_met(state, &story) {
        return Ok(false);
    }
    let Some(story_id) = story.str("StoryId").filter(|id| !id.is_empty()) else {
        return Ok(false);
    };
    let Some(story_txt) = story.str("StoryTxt").filter(|id| !id.is_empty()) else {
        return Ok(false);
    };
    let Some(authored) = package.record(STORY_TABLE, STORIES_CONTAINER, story_txt) else {
        return Ok(false);
    };
    if authored.bool("Disabled").unwrap_or(false)
        || (authored.bool("NeedCommit").unwrap_or(false)
            && !state.get(&["status", "flags"]).is_some_and(|flags| {
                flags.get(story_txt).and_then(Value::as_i64).is_some_and(|n| n > 0)
            }))
    {
        return Ok(false);
    }
    let mut review = review_value(state);
    if !review.is_object() {
        return Ok(false);
    }
    let Some(group) = ensure_group(groups_mut(&mut review), group_id) else {
        return Ok(false);
    };
    if !seed_story(group, story_id, now, 0) {
        return Ok(false);
    }
    write_review(state, review)
}

pub fn group_key_of(story_id: &str, groups: &Map<String, Value>) -> String {
    if groups.contains_key(story_id) {
        return story_id.to_string();
    }
    let mut best = "";
    for key in groups.keys() {
        if story_id.starts_with(key.as_str()) && story_id[key.len()..].starts_with('_') {
            if key.len() > best.len() {
                best = key.as_str();
            }
        }
    }
    if !best.is_empty() {
        return best.to_string();
    }
    let first = story_id.split('_').next().unwrap_or(story_id);
    if first.contains("min") && !first.contains("mini") {
        return format!("{first}i");
    }
    first.to_string()
}

fn group_rewards(package: &Package, group_id: &str) -> Vec<RewardBundle> {
    let Some(record) = package.record(STORY_REVIEW_TABLE, REVIEWS_CONTAINER, group_id) else {
        return Vec::new();
    };
    record
        .list("Rewards")
        .map(|list| RewardBundle::from_list(package, list))
        .unwrap_or_default()
}

fn trial_group<'a>(package: &'a Package, group_id: &str) -> Option<Record<'a>> {
    let root = package.root_record(STORY_REVIEW_META_TABLE, STORY_REVIEW_META_ROOT_CLASS)?;
    let trial = root.table(MINI_ACT_TRIAL_DATA)?;
    let map = trial.list(MINI_ACT_TRIAL_MAP)?;
    for index in 0..map.len() {
        let Some(entry) = map.table(index) else {
            continue;
        };
        if entry.str("Key") != Some(group_id) {
            continue;
        }
        return entry.table("Value");
    }
    None
}

pub fn mark_story_acce_known(state: &mut PlayerState) -> Result<bool, RuleError> {
    let mut review = review_value(state);
    let root = review
        .as_object_mut()
        .expect("storyreview partition must be an object");
    if !root.get("tags").map(Value::is_object).unwrap_or(false) {
        root.insert("tags".to_string(), Value::Object(Map::new()));
    }
    let tags = root
        .get_mut("tags")
        .and_then(Value::as_object_mut)
        .expect("tags just ensured");
    let already = tags
        .get("knownStoryAcceleration")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if already == 1 {
        return Ok(false);
    }
    tags.insert("knownStoryAcceleration".to_string(), json!(1));
    write_review(state, review)
}

// 缺失条目仅在显式上报阅读时补建，不能在登录时回算。
pub fn read_story(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    story_id: &str,
) -> Result<Option<i64>, RuleError> {
    if let Some((id @ "act45side", _)) = story_id.split_once('_') {
        if package
            .and_then(|pkg| pkg.record(STORY_REVIEW_TABLE, REVIEWS_CONTAINER, id))
            .and_then(|row| row.i64("StartShowTime"))
            .is_none()
        {
            return Ok(None);
        }
    }
    let mut review = review_value(state);
    let mut new_rc = None;
    let mut unlocked_group = None;
    {
        let groups = groups_mut(&mut review);
        let group_key = group_key_of(story_id, groups);
        if package.is_some_and(|package| {
            package
                .record(STORY_REVIEW_TABLE, REVIEWS_CONTAINER, &group_key)
                .is_some_and(|group| {
                    !chapter_archive_available(&group, package, now)
                        || (story_review_entry_type(&group, package) == Some("NONE")
                            && character_story_unlocked(state, package, &group_key, now) == Some(false))
                        || (is_story_collection(&group, package)
                            && !review_group_available(state, package, &group_key, &group, now))
                })
        }) {
            return Ok(None);
        }
        if let Some(Value::Object(group)) = groups.get_mut(&group_key) {
            if let Some(Value::Array(stories)) = group.get_mut("stories") {
                for story in stories.iter_mut() {
                    let Some(object) = story.as_object_mut() else {
                        continue;
                    };
                    if object.get("id").and_then(Value::as_str) != Some(story_id) {
                        continue;
                    }
                    // 客户端 rc/readCount 是 int；异常存档不应造成溢出或返回越界整数。
                    let count = object
                        .get("rc")
                        .and_then(Value::as_i64)
                        .unwrap_or(0)
                        .clamp(0, i32::MAX as i64)
                        .saturating_add(1)
                        .min(i32::MAX as i64);
                    object.insert("rc".to_string(), json!(count));
                    new_rc = Some(count);
                    break;
                }
            }
        }
    }
    if new_rc.is_none() {
        let Some(package) = package else {
            return Ok(None);
        };
        let Some((group_key, group_def, story_def)) = package_story(package, story_id) else {
            return Ok(None);
        };
        if !story_can_seed(
            state,
            package,
            groups_mut(&mut review),
            now,
            &group_key,
            &group_def,
            &story_def,
            &mut BTreeSet::new(),
        ) {
            return Ok(None);
        }
        let groups = groups_mut(&mut review);
        let Some(group) = ensure_group(groups, &group_key) else {
            return Ok(None);
        };
        if seed_story(group, story_id, now, 1) {
            new_rc = Some(1);
            unlocked_group = Some(group_key);
        }
    }
    let Some(count) = new_rc else {
        return Ok(None);
    };
    write_review(state, review)?;
    if let (Some(package), Some(group_id)) = (package, unlocked_group) {
        settle_story_medals(state, package, now, &group_id)?;
    }
    Ok(Some(count))
}

pub const STORY_REVIEW_UNLOCK_ENUM: &str = "enum__Torappu_StoryReviewUnlockType";

struct CoinStory {
    item_id: String,
    count: i64,
}

fn coin_story(package: &Package, group_id: &str, story_id: &str) -> Option<CoinStory> {
    let record = package.record(STORY_REVIEW_TABLE, REVIEWS_CONTAINER, group_id)?;
    let list = record.list("InfoUnlockDatas")?;
    for index in 0..list.len() {
        let Some(entry) = list.table(index) else {
            continue;
        };
        if entry.str("StoryId") != Some(story_id) {
            continue;
        }
        let unlock_type = entry.i64("UnLockType").unwrap_or(0);
        if package
            .enum_name(STORY_REVIEW_UNLOCK_ENUM, unlock_type)
            .unwrap_or("STAGE_CLEAR")
            != "USE_ITEM"
        {
            return None;
        }
        let item_id = entry
            .str("CostItemId")
            .filter(|id| !id.is_empty())
            .unwrap_or(STORY_REVIEW_COIN)
            .to_string();
        let count = entry.i64("CostItemCount").unwrap_or(1).max(1);
        return Some(CoinStory { item_id, count });
    }
    None
}

// 仅 USE_ITEM 可扣碎片解锁，不能用碎片绕过关卡或时间门槛。
pub fn unlock_story_by_coin(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    story_id: &str,
) -> Result<Option<i64>, RuleError> {
    let Some(package) = package else {
        return Err(RuleError::internal("内容包未加载，无法校验剧情解锁条件"));
    };
    let mut review = review_value(state);
    let Some((group_key, group_def, _)) = package_story(package, story_id) else {
        return Ok(None);
    };
    if !review_exchange_available(state, package, &group_key, &group_def, now) {
        return Ok(None);
    }
    let Some(cost) = coin_story(package, &group_key, story_id) else {
        return Ok(None);
    };
    {
        let groups = groups_mut(&mut review);
        let Some(group) = ensure_group(groups, &group_key) else {
            return Ok(None);
        };
        let stories = group
            .entry("stories")
            .or_insert_with(|| Value::Array(Vec::new()));
        let Some(stories) = stories.as_array_mut() else {
            return Ok(None);
        };
        if stories
            .iter()
            .any(|story| story.get("id").and_then(Value::as_str) == Some(story_id))
        {
            return Ok(None);
        }
        if state.inventory_count(&cost.item_id) < cost.count {
            return Err(RuleError::bad_request("事相碎片不足"));
        }
        dtnext_rules_core::item::Resource::Inventory(&cost.item_id).debit(state, Some((package, now)), "事相碎片", cost.count)?;
        stories.push(json!({ "id": story_id, "uts": now, "rc": 0 }));
    }
    write_review(state, review)?;
    settle_story_medals(state, package, now, &group_key)?;
    Ok(Some(now))
}

pub fn reward_group(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    group_id: &str,
) -> Result<Vec<GrantedItem>, RuleError> {
    let mut review = review_value(state);
    let groups = groups_mut(&mut review);
    let Some(Value::Object(group)) = groups.get_mut(group_id) else {
        return Ok(Vec::new());
    };
    let claimed = group
        .get("rts")
        .and_then(Value::as_i64)
        .map(|value| value > 0)
        .unwrap_or(false);
    if claimed {
        return Ok(Vec::new());
    }
    let Some(package) = package else {
        return Err(RuleError::internal("内容包未加载，无法发放剧情回顾奖励"));
    };
    let Some(definition) = package.record(STORY_REVIEW_TABLE, REVIEWS_CONTAINER, group_id) else {
        return Ok(Vec::new());
    };
    if is_story_collection(&definition, package)
        && !review_exchange_available(state, package, group_id, &definition, now)
    {
        return Ok(Vec::new());
    }
    let Some(required) = definition.list("InfoUnlockDatas") else {
        return Ok(Vec::new());
    };
    let unlocked: BTreeSet<&str> = group
        .get("stories")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|story| story.get("id").and_then(Value::as_str))
        .collect();
    for index in 0..required.len() {
        let Some(story_id) = required.table(index).and_then(|story| story.str("StoryId")) else {
            return Ok(Vec::new());
        };
        if !unlocked.contains(story_id) {
            return Ok(Vec::new());
        }
    }
    let rewards = group_rewards(package, group_id);
    if rewards.is_empty() {
        return Ok(Vec::new());
    }
    let items = grant_rewards(state, Some(package), now, &rewards)?;
    group.insert("rts".to_string(), json!(now));
    write_review(state, review)?;
    Ok(items)
}

pub fn trail_reward(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    group_id: &str,
    reward_ids: &[String],
) -> Result<RestoreRewardOutcome, RuleError> {
    let Some(package) = package else {
        return Ok(RestoreRewardOutcome::default());
    };
    let Some(trial) = trial_group(package, group_id) else {
        return Ok(RestoreRewardOutcome::default());
    };
    if trial.i64("RewardStartTime").unwrap_or(i64::MAX) > now {
        return Ok(RestoreRewardOutcome::default());
    }
    let Some(reward_defs) = trial.list("RewardList") else {
        return Ok(RestoreRewardOutcome::default());
    };
    let Some(definition) = package.record(STORY_REVIEW_TABLE, REVIEWS_CONTAINER, group_id) else {
        return Ok(RestoreRewardOutcome::default());
    };
    if !collection_archive_open(group_id, &definition, now) {
        return Ok(RestoreRewardOutcome::default());
    }
    let Some(story_defs) = definition.list("InfoUnlockDatas") else {
        return Ok(RestoreRewardOutcome::default());
    };
    let configured: BTreeSet<&str> = (0..story_defs.len())
        .filter_map(|index| story_defs.table(index).and_then(|story| story.str("StoryId")))
        .collect();
    let mut review = review_value(state);
    let mut pending = Vec::new();
    {
        let groups = groups_mut(&mut review);
        let Some(Value::Object(group)) = groups.get_mut(group_id) else {
            return Ok(RestoreRewardOutcome::default());
        };
        let claimed: BTreeSet<&str> = match group.get("trailRewards") {
            Some(Value::Array(array)) => array.iter().filter_map(Value::as_str).collect(),
            None => BTreeSet::new(),
            // 不能先发奖再发现无法登记，否则同一奖励可以重复领取。
            Some(_) => return Err(RuleError::internal("剧情回顾试玩领取记录不是数组")),
        };
        let unlocked: BTreeSet<&str> = group
            .get("stories")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|story| story.get("id").and_then(Value::as_str))
            .filter(|id| configured.contains(id))
            .collect();
        let mut requested = BTreeSet::new();
        for index in 0..reward_defs.len() {
            let Some(reward) = reward_defs.table(index) else {
                continue;
            };
            let Some(trial_id) = reward.str("TrialRewardId") else {
                continue;
            };
            if !reward_ids.iter().any(|id| id == trial_id)
                || claimed.contains(trial_id)
                || !requested.insert(trial_id)
            {
                continue;
            }
            let Some(target) = reward.i64("TargetStoryCount").filter(|count| *count >= 0) else {
                continue;
            };
            if unlocked.len() < target as usize {
                continue;
            }
            let Some(item) = reward.table("Item") else {
                continue;
            };
            pending.push((trial_id, RewardBundle::from_record(package, item)));
        }
        if pending.is_empty() {
            return Ok(RestoreRewardOutcome::default());
        }
    }
    let group = groups_mut(&mut review)
        .get_mut(group_id)
        .and_then(Value::as_object_mut)
        .expect("trial group was validated");
    let claimed = group
        .entry("trailRewards")
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .expect("trial reward records were validated");
    let mut prepared = state.fork();
    let mut outcome = RestoreRewardOutcome::default();
    let mut settled = false;
    for (id, reward) in pending {
        let applied = grant_restore_reward(&mut prepared, package, now, reward.clone())?;
        if !applied.items.is_empty() || restore_already_owned(&mut prepared, package, &reward) {
            settled = true;
            claimed.push(json!(id));
            merge_items(&mut outcome.items, applied.items);
            outcome.push_messages.extend(applied.push_messages);
        }
    }
    if settled {
        write_review(&mut prepared, review)?;
        *state = prepared;
    }
    Ok(outcome)
}

fn story_condition_met(
    state: &mut PlayerState,
    condition: &Record<'_>,
    flags: &Map<String, Value>,
) -> bool {
    let progress = state.get_i64(&["status", "progress"]).unwrap_or(0);
    let min = condition.i64("MinProgress").unwrap_or(0);
    let max = condition.i64("MaxProgress").unwrap_or(0);
    if (min >= 0 && progress < min) || (max >= 0 && progress > max) {
        return false;
    }
    if state.get_i64(&["status", "level"]).unwrap_or(0)
        < condition.i64("MinPlayerLevel").unwrap_or(0)
    {
        return false;
    }
    let has_flag = |flag: &str| {
        flags.get(flag).and_then(Value::as_i64).unwrap_or(0) > 0
    };
    if let Some(required) = condition.list("RequiredFlags") {
        for index in 0..required.len() {
            if !required.str(index).is_some_and(has_flag) {
                return false;
            }
        }
    }
    if let Some(excluded) = condition.list("ExcludedFlags") {
        for index in 0..excluded.len() {
            if excluded.str(index).is_some_and(has_flag) {
                return false;
            }
        }
    }
    if let Some(stages) = condition.list("RequiredStages") {
        for index in 0..stages.len() {
            let Some(stage) = stages.table(index) else {
                return false;
            };
            let Some(id) = stage.str("StageId").filter(|id| !id.is_empty()) else {
                return false;
            };
            let current = state.get_i64(&["dungeon", "stages", id, "state"]).unwrap_or(0);
            if current < stage.i64("MinState").unwrap_or(0)
                || current > stage.i64("MaxState").unwrap_or(0)
            {
                return false;
            }
        }
    }
    true
}

fn announcement_open(package: &Package, story: Record<'_>, now: i64) -> bool {
    let Some(trigger) = story.table("Trigger") else {
        return true;
    };
    let trigger_type = trigger
        .i64("Type")
        .and_then(|value| package.enum_name("enum__Torappu_StoryData_Trigger_TriggerType", value));
    if trigger_type != Some("ACTIVITY_ANNOUNCE") {
        return true;
    }
    let Some(id) = trigger.str("Key") else {
        return true;
    };
    let Some(row) = package.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, id) else {
        return true;
    };
    match row.i64("Type").and_then(|ty| package.enum_name(ACTIVITY_ENUM, ty)) {
        Some("AVG_ONLY") => {
            ActivityPeriod::Play.contains_with_positive_start(row, now)
                || (id == "act8d2" && april_fool::archive_open_since_2021(package, now))
        }
        Some("TYPE_ACT17D7") if id == april_fool::RAP_ACTIVITY => {
            april_fool::archive_open_since_2021(package, now)
        }
        Some("APRIL_FOOL") if april_fool::FAMILIES.contains(&id) => {
            april_fool::family_open(package, id, now, ActivityPeriod::Play)
        }
        _ => true,
    }
}

// Repeatable 只允许重复播放，CompletedRewards 仍只发一次。
pub fn finish_story(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    story_id: &str,
) -> Result<Vec<GrantedItem>, RuleError> {
    let Some(package) = package else {
        return Err(RuleError::internal("内容包未加载，无法校验剧情"));
    };
    let Some(story) = package.record(STORY_TABLE, STORIES_CONTAINER, story_id) else {
        return Err(RuleError::bad_request(format!("未知剧情：{story_id}")));
    };
    let mut flags = state
        .get(&["status", "flags"])
        .unwrap_or_else(|| Value::Object(Map::new()));
    let Some(map) = flags.as_object_mut() else {
        return Err(RuleError::internal("剧情完成标记不是对象"));
    };
    if map.get(story_id).and_then(Value::as_i64).unwrap_or(0) > 0
        || story.bool("Disabled").unwrap_or(false)
        || !story.bool("NeedCommit").unwrap_or(false)
        || !announcement_open(package, story, now)
    {
        return Ok(Vec::new());
    }
    if let Some(condition) = story.table("Condition") {
        if !story_condition_met(state, &condition, map) {
            return Ok(Vec::new());
        }
    }
    map.insert(story_id.to_string(), json!(1));
    if let Some(additional) = story.list("SetFlags") {
        for index in 0..additional.len() {
            if let Some(flag) = additional.str(index).filter(|flag| !flag.is_empty()) {
                map.insert(flag.to_string(), json!(1));
            }
        }
    }
    let rewards = story
        .list("CompletedRewards")
        .map(|list| RewardBundle::from_list(package, list))
        .unwrap_or_default();
    let items = grant_rewards(state, Some(package), now, &rewards)?;
    let progress = state.get_i64(&["status", "progress"]).unwrap_or(0);
    if let Some(target) = story.i64("SetProgress").filter(|target| *target > progress) {
        state.set_i64(&["status", "progress"], target)?;
    }
    state.set_value(&["status", "flags"], flags)?;
    Ok(items)
}

#[cfg(test)]
mod initialization_tests {
    use super::*;

    #[test]
    fn archive_and_avg_get_empty_dictionaries_on_a_fresh_player() {
        let mut player = PlayerState::default_minimal();
        assert!(ensure_initialized(&mut player).unwrap());
        assert_eq!(player.get(&["storyreview"]), Some(json!({"groups":{},"tags":{}})));
        let stable = player.storage_bytes();
        assert!(!ensure_initialized(&mut player).unwrap());
        assert_eq!(player.storage_bytes(), stable);
    }

    #[test]
    fn only_missing_story_review_dictionaries_are_added() {
        let mut player = PlayerState::from_save_json(br#"{"storyreview":{
            "groups":{"act5mini":{"rts":123,"stories":[{"id":"episode","uts":99,"rc":1}],"trailRewards":["first"]}}
        }}"#).unwrap();
        let previous = player.get(&["storyreview","groups"]);
        assert!(ensure_initialized(&mut player).unwrap());
        assert_eq!(player.get(&["storyreview","groups"]), previous);
        assert_eq!(player.get(&["storyreview","tags"]), Some(json!({})));
        assert!(!player.contains(&["storyreview","tags","knownStoryAcceleration"]));
    }

    #[test]
    fn malformed_review_stays_intact_on_rejection() {
        let mut player = PlayerState::from_save_json(br#"{"storyreview":{"tags":[1]}}"#).unwrap();
        let previous = player.storage_bytes();
        assert!(ensure_initialized(&mut player).is_err());
        assert_eq!(player.storage_bytes(), previous);
    }
}
