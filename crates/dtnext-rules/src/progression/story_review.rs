// 回顾组与 status.flags 可能是 Raw 叶子，须整体读写。

use std::collections::BTreeSet;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::{april_fool, stage_state, window::ActivityPeriod};
use dtnext_rules_core::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_ENUM, ACTIVITY_TABLE, HANDBOOK_TABLE};
use dtnext_rules_core::reward::merge_items;
use crate::grant::grant_rewards;
use crate::retro::{RestoreRewardOutcome, grant_restore_reward, restore_already_owned};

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
pub fn ensure_initialized(state: &mut PlayerState) -> RuleResult<bool> {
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

fn dictionary<'a>(review: &'a mut Value, name: &str) -> &'a mut Map<String, Value> {
    let root = review.as_object_mut().expect("storyreview partition must be an object");
    let entry = root.entry(name).or_insert(Value::Null);
    if !entry.is_object() {
        *entry = json!({});
    }
    entry.as_object_mut().expect("story review dictionary just ensured")
}

fn groups_mut(review: &mut Value) -> &mut Map<String, Value> {
    dictionary(review, "groups")
}

fn write_review(state: &mut PlayerState, review: Value) -> RuleResult<bool> {
    Ok(state.set_value(&["storyreview"], review)?)
}

// 回顾组键可含下划线，须用内容表确认剧情归属，不能只截取 storyId 前缀。
fn package_story<'a>(
    package: &'a Package,
    story_id: &str,
) -> Option<(String, Record<'a>, Record<'a>)> {
    package.keys(STORY_REVIEW_TABLE, REVIEWS_CONTAINER)?.into_iter().find_map(|id| {
        let group = package.record(STORY_REVIEW_TABLE, REVIEWS_CONTAINER, &id)?;
        let story = story_in_group(&group, story_id)?;
        Some((id, group, story))
    })
}

fn story_in_group<'a>(group: &Record<'a>, story_id: &str) -> Option<Record<'a>> {
    group.list("InfoUnlockDatas")?.find_by_str("StoryId", story_id)
}

fn story_review_entry_type<'a>(group: &Record<'_>, package: &'a Package) -> Option<&'a str> {
    // FlatBuffers 会省略默认枚举值；密录的 EntryType 正是这种情形。
    package.enum_name(
        "enum__Torappu_StoryReviewEntryType",
        group.i64_or_zero("EntryType"),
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
        .unwrap_or_else(|| group.i64_or_zero("StartTime"))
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
        return group.i64_or_zero("StartTime") <= now;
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
    groups.get(group_id).is_some_and(|group| {
        group["stories"].array_items().any(|story| story.field_str("id") == Some(story_id))
    })
}

// 密录没有 RequiredStages，资格由 addonStory/unlock 记录证明。
fn character_story_unlocked(
    state: &mut PlayerState,
    package: &Package,
    group_id: &str,
    now: i64,
) -> Option<bool> {
    package.keys(HANDBOOK_TABLE, "HandbookDict")?.into_iter().find_map(|char_id| {
        let character = package.record(HANDBOOK_TABLE, "HandbookDict", &char_id)?;
        let group = character.list("HandbookAvgList")?.find_by_str("StorySetId", group_id)?;
        Some(group.i64("StoryGetTime").is_none_or(|start| start <= now)
            && state.get_i64_or_zero(&["troop", "addon", &char_id, "story", group_id, "fts"]) > 0)
    })
}

fn stage_matches(state: &mut PlayerState, condition: Record<'_>) -> bool {
    let Some(id) = condition.nonempty_str("StageId") else { return false };
    let range = condition.i64_or_zero("MinState")..=condition.i64_or_zero("MaxState");
    range.contains(&stage_state(state, id))
}

/// StoryReviewInfoClientData 的 RequiredStages 是 PlayerStageState 的闭区间；StageCount 是
/// 所需满足的条件条数，不是关卡星数。未玩过的关卡状态按 UNLOCKED(0) 处理。
fn story_stage_conditions_met(state: &mut PlayerState, story: &Record<'_>) -> bool {
    let needed = story.i64_or_zero("StageCount").max(0) as usize;
    story.records("RequiredStages").filter(|row| stage_matches(state, *row)).take(needed).count() == needed
}

/// 只用于缺失条目的事件补建，已有解锁记录是权威。每条剧情至多有一个前置。
fn story_can_seed<'a>(
    state: &mut PlayerState,
    package: &Package,
    groups: &Map<String, Value>,
    now: i64,
    group_id: &str,
    group: &Record<'a>,
    mut story: Record<'a>,
) -> bool {
    let mut visiting = BTreeSet::new();
    loop {
        let Some(id) = story.str("StoryId") else { return false };
        if story_is_unlocked(groups, group_id, id) {
            return true;
        }
        if !visiting.insert(id) || !chapter_archive_available(group, package, now)
            || !review_group_available(state, package, group_id, group, now)
        {
            return false;
        }
        let kind = package.enum_name(STORY_REVIEW_UNLOCK_ENUM, story.i64_or_zero("UnLockType"));
        match kind {
            Some("STAGE_CLEAR") => {
                if story.i64_or_zero("StageCount") == 0 {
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
        if prior == id && kind == Some("STAGE_CLEAR") && story.i64_or_zero("StageCount") > 0
            && story_review_entry_type(group, package) == Some("MAINLINE")
        {
            return true;
        }
        if story_is_unlocked(groups, group_id, prior) {
            return true;
        }
        let Some(previous) = story_in_group(group, prior) else { return false };
        story = previous;
    }
}

fn seed_story(review: &mut Value, group_id: &str, story_id: &str, now: i64, rc: i64) -> bool {
    let group = groups_mut(review).entry(group_id).or_insert_with(|| json!({"rts": -1, "stories": []}));
    let Some(object) = group.as_object_mut() else { return false };
    let stories = some_or!(object.entry("stories").or_insert_with(|| json!([])).as_array_mut(), return false);
    if stories.iter().any(|story| story.field_str("id") == Some(story_id)) {
        return false;
    }
    stories.push(json!({ "id": story_id, "uts": now, "rc": rc }));
    true
}

// 新档模板完成剧情后，回顾条目仍须保持未读。
pub(crate) fn seed_authored_template_plot(
    state: &mut PlayerState, package: &Package, now: i64, group_id: &str, story_id: &str,
) -> RuleResult<bool> {
    let group = some_or!(package.record(STORY_REVIEW_TABLE, REVIEWS_CONTAINER, group_id), return Ok(false));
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
        let row = some_or!(package.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, group_id), return Ok(false));
        if !ActivityPeriod::Play.contains_with_positive_start(row, now) { return Ok(false); }
    }
    let Some(plot) = story_in_group(&group, story_id) else { return Ok(false); };
    if plot.i64("StoryCanEnter") != Some(1) || plot.i64("StoryCanShow") != Some(1) {
        return Ok(false);
    }
    let required = some_or!(plot.list("RequiredStages").filter(|list| list.len() == 1), return Ok(false));
    let stage_id = some_or!(required.table(0).and_then(|item| item.str("StageId")), return Ok(false));
    let Some(stage) = crate::activities::shared::stages::stage_record_at(package, stage_id, now) else {
        return Ok(false);
    };
    if stage.bool("IsStoryOnly") != Some(true)
        || crate::activities::shared::stages::stage_not_open_yet(package, stage_id, now)
        || !story_stage_conditions_met(state, &plot)
    {
        return Ok(false);
    }
    let Some(script) = plot.nonempty_str("StoryTxt") else { return Ok(false); };
    let authored = some_or!(package.record(STORY_TABLE, STORIES_CONTAINER, script), return Ok(false));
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
    } else if story_can_seed(&mut candidate, package, groups, now, group_id, &group, plot) {
        let mut candidate_review = review_value(&mut candidate);
        let added = seed_story(&mut candidate_review, group_id, story_id, now, 0);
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
) -> RuleResult {
    let mut ids = package.keys(STORY_REVIEW_TABLE, REVIEWS_CONTAINER).unwrap_or_default();
    ids.sort_unstable();
    for group_id in ids {
        let group = some_or!(package.record(STORY_REVIEW_TABLE, REVIEWS_CONTAINER, &group_id), continue);
        if !is_story_collection(&group, package)
            || !collection_archive_open(&group_id, &group, now)
            || !review_exchange_available(state, package, &group_id, &group, now)
        {
            continue;
        }
        if let Some(stories) = group.list("InfoUnlockDatas") {
            for row in stories.records() {
                let Some(id) = row.nonempty_str("StoryId") else { continue; };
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
                        let Some((item, count)) = story_in_group(&group, id).and_then(|story| coin_cost(package, story)) else {
                            continue;
                        };
                        if state.inventory_count(item) >= count {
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
        settle_archive_rewards(state, package, now, &group_id)?;
    }
    Ok(())
}

fn settle_archive_rewards(
    state: &mut PlayerState, package: &Package, now: i64, id: &str,
) -> RuleResult<(usize, usize)> {
    let groups = usize::from(!reward_group(state, Some(package), now, id)?.is_empty());
    let trials = some_or!(trial_group(package, id).and_then(|row| row.list("RewardList")), return Ok((groups, 0)));
    let configured: Vec<_> = trials.records().filter_map(|row| row.str("TrialRewardId"))
        .map(str::to_owned).collect();
    let claimed = |current: &mut PlayerState| current.get(&["storyreview", "groups", id, "trailRewards"])
        .map_or(0, |value| value.array_items().len());
    let before = claimed(state);
    trail_reward(state, Some(package), now, id, &configured)?;
    Ok((groups, claimed(state).saturating_sub(before)))
}

pub(crate) fn settle_open_archive_rewards(
    state: &mut PlayerState, package: &Package, now: i64,
) -> RuleResult<(usize, usize)> {
    let mut groups = 0;
    let mut trials = 0;
    for id in state.object_keys(&["storyreview", "groups"]).unwrap_or_default() {
        let (group_count, trial_count) = settle_archive_rewards(state, package, now, &id)?;
        groups += group_count;
        trials += trial_count;
    }
    Ok((groups, trials))
}

pub(crate) fn read_template_archive_once(
    state: &mut PlayerState, package: &Package, now: i64, group_id: &str, story_id: &str,
) -> RuleResult {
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
) -> RuleResult {
    let medals = crate::medal_progress::settle_story_group_medals(state, package, now, group)?;
    crate::system_push::enqueue_medals(state, medals.finished_ids)
}

pub(crate) fn unlock_collection_story(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    group_id: &str,
    story_id: &str,
) -> RuleResult<bool> {
    let definition = some_or!(package.record(STORY_REVIEW_TABLE, REVIEWS_CONTAINER, group_id), return Ok(false));
    if !is_story_collection(&definition, package) || story_in_group(&definition, story_id).is_none() {
        return Ok(false);
    }
    let mut review = review_value(state);
    if !seed_story(&mut review, group_id, story_id, now, 0) {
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
) -> RuleResult<bool> {
    if now <= 0 || stage.bool("IsStoryOnly") != Some(true) {
        return Ok(false);
    }
    // The prefix is only a fast lookup hint. The native group, exact stage condition
    // and scene definition below prove the association before any state is changed.
    let (group_id, _) = some_or!(stage_id.split_once('_'), return Ok(false));
    let code = some_or!(stage.nonempty_str("Code"), return Ok(false));
    let chapter = some_or!(package.record(STORY_REVIEW_TABLE, REVIEWS_CONTAINER, group_id), return Ok(false));
    if story_review_entry_type(&chapter, package) != Some("ACTIVITY")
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
            && story.i64("UnLockType").and_then(|kind| {
                package.enum_name(STORY_REVIEW_UNLOCK_ENUM, kind)
            }) == Some("BY_START_TIME")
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
    let authored = some_or!(package.record(STORY_TABLE, STORIES_CONTAINER, story_txt), return Ok(false));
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
    if !seed_story(&mut review, group_id, story_id, now, 0) {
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

fn trial_group<'a>(package: &'a Package, group_id: &str) -> Option<Record<'a>> {
    package.root_record(STORY_REVIEW_META_TABLE, STORY_REVIEW_META_ROOT_CLASS)?
        .table(MINI_ACT_TRIAL_DATA)?.dict_record(MINI_ACT_TRIAL_MAP, group_id)
}

pub fn mark_story_acce_known(state: &mut PlayerState) -> RuleResult<bool> {
    let mut review = review_value(state);
    let tags = dictionary(&mut review, "tags");
    let already = tags.field_i64("knownStoryAcceleration").unwrap_or(0);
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
) -> RuleResult<Option<i64>> {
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
    let groups = groups_mut(&mut review);
    let key = group_key_of(story_id, groups);
    if let Some(pkg) = package {
        if let Some(group) = pkg.record(STORY_REVIEW_TABLE, REVIEWS_CONTAINER, &key) {
            if !chapter_archive_available(&group, pkg, now)
                || (story_review_entry_type(&group, pkg) == Some("NONE")
                    && character_story_unlocked(state, pkg, &key, now) == Some(false))
                || (is_story_collection(&group, pkg) && !review_group_available(state, pkg, &key, &group, now))
            {
                return Ok(None);
            }
        }
    }
    let existing = groups.get_mut(&key)
        .and_then(|group| group.get_mut("stories")?.as_array_mut())
        .and_then(|stories| stories.iter_mut().find(|row| row.field_str("id") == Some(story_id)));
    if let Some(story) = existing {
        // 客户端 rc/readCount 是 int。
        let count = story["rc"].i64_or_zero().clamp(0, i32::MAX as i64 - 1) + 1;
        story["rc"] = json!(count);
        write_review(state, review)?;
        return Ok(Some(count));
    }
    let Some(package) = package else { return Ok(None) };
    let Some((id, group, story)) = package_story(package, story_id) else { return Ok(None) };
    if !story_can_seed(state, package, groups, now, &id, &group, story)
        || !seed_story(&mut review, &id, story_id, now, 1)
    {
        return Ok(None);
    }
    write_review(state, review)?;
    settle_story_medals(state, package, now, &id)?;
    Ok(Some(1))
}

pub const STORY_REVIEW_UNLOCK_ENUM: &str = "enum__Torappu_StoryReviewUnlockType";

fn coin_cost<'a>(package: &Package, entry: Record<'a>) -> Option<(&'a str, i64)> {
    if package.enum_name(STORY_REVIEW_UNLOCK_ENUM, entry.i64_or_zero("UnLockType")) != Some("USE_ITEM") {
        return None;
    }
    let item = entry.nonempty_str("CostItemId").unwrap_or(STORY_REVIEW_COIN);
    Some((item, entry.i64_or_zero("CostItemCount").max(1)))
}

// 仅 USE_ITEM 可扣碎片解锁，不能用碎片绕过关卡或时间门槛。
pub fn unlock_story_by_coin(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    story_id: &str,
) -> RuleResult<Option<i64>> {
    let package = package.or_internal("内容包未加载，无法校验剧情解锁条件")?;
    let mut review = review_value(state);
    let (group_key, group_def, story) = some_or!(package_story(package, story_id), return Ok(None));
    if !review_exchange_available(state, package, &group_key, &group_def, now) {
        return Ok(None);
    }
    let Some((item, count)) = coin_cost(package, story) else { return Ok(None) };
    if !seed_story(&mut review, &group_key, story_id, now, 0) {
        return Ok(None);
    }
    RuleError::reject_if(state.inventory_count(item) < count, "事相碎片不足")?;
    dtnext_rules_core::item::Resource::Inventory(item).debit(state, Some((package, now)), "事相碎片", count)?;
    write_review(state, review)?;
    settle_story_medals(state, package, now, &group_key)?;
    Ok(Some(now))
}

pub fn reward_group(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    group_id: &str,
) -> RuleResult<Vec<GrantedItem>> {
    let mut review = review_value(state);
    let groups = groups_mut(&mut review);
    let Some(Value::Object(group)) = groups.get_mut(group_id) else {
        return Ok(Vec::new());
    };
    let claimed = group.field_i64("rts").is_some_and(|value| value > 0);
    if claimed {
        return Ok(Vec::new());
    }
    let package = package.or_internal("内容包未加载，无法发放剧情回顾奖励")?;
    let definition = some_or!(package.record(STORY_REVIEW_TABLE, REVIEWS_CONTAINER, group_id), return Ok(Vec::new()));
    if is_story_collection(&definition, package)
        && !review_exchange_available(state, package, group_id, &definition, now)
    {
        return Ok(Vec::new());
    }
    let required = some_or!(definition.list("InfoUnlockDatas"), return Ok(Vec::new()));
    let unlocked: BTreeSet<&str> = group.field_array("stories")
        .into_iter()
        .flatten()
        .filter_map(|story| story.field_str("id"))
        .collect();
    for index in 0..required.len() {
        let story_id = some_or!(required.table(index).and_then(|story| story.str("StoryId")), return Ok(Vec::new()));
        if !unlocked.contains(story_id) {
            return Ok(Vec::new());
        }
    }
    let rewards = definition.list("Rewards")
        .map(|list| RewardBundle::from_list(package, list)).unwrap_or_default();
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
) -> RuleResult<RestoreRewardOutcome> {
    let package = some_or!(package, return Ok(RestoreRewardOutcome::default()));
    let trial = some_or!(trial_group(package, group_id), return Ok(RestoreRewardOutcome::default()));
    if trial.i64("RewardStartTime").unwrap_or(i64::MAX) > now {
        return Ok(RestoreRewardOutcome::default());
    }
    let reward_defs = some_or!(trial.list("RewardList"), return Ok(RestoreRewardOutcome::default()));
    let Some(definition) = package.record(STORY_REVIEW_TABLE, REVIEWS_CONTAINER, group_id) else {
        return Ok(RestoreRewardOutcome::default());
    };
    if !collection_archive_open(group_id, &definition, now) {
        return Ok(RestoreRewardOutcome::default());
    }
    let story_defs = some_or!(definition.list("InfoUnlockDatas"), return Ok(RestoreRewardOutcome::default()));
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
        let unlocked: BTreeSet<&str> = group.field_array("stories")
            .into_iter()
            .flatten()
            .filter_map(|story| story.field_str("id"))
            .filter(|id| configured.contains(id))
            .collect();
        let mut requested = BTreeSet::new();
        for reward in reward_defs.records() {
            let trial_id = some_or!(reward.str("TrialRewardId"), continue);
            if !reward_ids.iter().any(|id| id == trial_id)
                || claimed.contains(trial_id)
                || !requested.insert(trial_id)
            {
                continue;
            }
            let target = some_or!(reward.i64("TargetStoryCount").filter(|count| *count >= 0), continue);
            if unlocked.len() < target as usize {
                continue;
            }
            let item = some_or!(reward.table("Item"), continue);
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
    let progress = state.get_i64_or_zero(&["status", "progress"]);
    let min = condition.i64_or_zero("MinProgress");
    let max = condition.i64_or_zero("MaxProgress");
    if (min >= 0 && progress < min) || (max >= 0 && progress > max) {
        return false;
    }
    if state.get_i64_or_zero(&["status", "level"])
        < condition.i64_or_zero("MinPlayerLevel")
    {
        return false;
    }
    let has_flag = |flag: &str| flags.field_i64(flag).unwrap_or(0) > 0;
    for (field, required) in [("RequiredFlags", true), ("ExcludedFlags", false)] {
        if let Some(flags) = condition.list(field) {
            if (0..flags.len()).any(|i| flags.str(i).is_some_and(has_flag) != required) {
                return false;
            }
        }
    }
    condition.list("RequiredStages").is_none_or(|stages| {
        (0..stages.len()).all(|i| stages.table(i).is_some_and(|row| stage_matches(state, row)))
    })
}

fn announcement_open(package: &Package, story: Record<'_>, now: i64) -> bool {
    let trigger = some_or!(story.table("Trigger"), return true);
    let trigger_type = trigger
        .i64("Type")
        .and_then(|value| package.enum_name("enum__Torappu_StoryData_Trigger_TriggerType", value));
    if trigger_type != Some("ACTIVITY_ANNOUNCE") {
        return true;
    }
    let id = some_or!(trigger.str("Key"), return true);
    let row = some_or!(package.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, id), return true);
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
) -> RuleResult<Vec<GrantedItem>> {
    let package = package.or_internal("内容包未加载，无法校验剧情")?;
    let Some(story) = package.record(STORY_TABLE, STORIES_CONTAINER, story_id) else {
        return Err(RuleError::bad_request(format!("未知剧情：{story_id}")));
    };
    let mut flags = state
        .get(&["status", "flags"])
        .unwrap_or_else(|| Value::Object(Map::new()));
    let map = flags.as_object_mut().or_internal("剧情完成标记不是对象")?;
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
    for flag in dtnext_data::record::strings(story.list("SetFlags")).filter(|flag| !flag.is_empty()) {
        map.insert(flag.to_string(), json!(1));
    }
    let rewards = story
        .list("CompletedRewards")
        .map(|list| RewardBundle::from_list(package, list))
        .unwrap_or_default();
    let items = grant_rewards(state, Some(package), now, &rewards)?;
    let progress = state.get_i64_or_zero(&["status", "progress"]);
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
