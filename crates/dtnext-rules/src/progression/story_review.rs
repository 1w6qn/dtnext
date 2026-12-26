pub use dtnext_data::tables::{STORY_REVIEW_TABLE, STORY_TABLE};
use std::collections::BTreeSet;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::{april_fool, stage_state, window::ActivityPeriod};
use dtnext_rules_core::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_ENUM, ACTIVITY_TABLE, HANDBOOK_TABLE};
use dtnext_rules_core::reward::merge_items;
use crate::grant::grant_rewards;
use crate::retro::{RestoreRewardOutcome, grant_restore_reward, restore_already_owned};

pub const REVIEWS_CONTAINER: &str = "StoryReviews";
pub const STORIES_CONTAINER: &str = "Stories";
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

// 回顾组键可含下划线，须用内容表确认剧情归属，不能只截取 storyId 前缀。
fn package_story<'a>(
    package: &'a Package,
    story_id: &str,
) -> Option<(String, Record<'a>, Record<'a>)> {
    package.records(STORY_REVIEW_TABLE, REVIEWS_CONTAINER).find_map(|(id, group)| {
        let story = story_in_group(&group, story_id)?;
        Some((id.to_owned(), group, story))
    })
}

fn story_in_group<'a>(group: &Record<'a>, story_id: &str) -> Option<Record<'a>> {
    group.list("InfoUnlockDatas")?.find_by_str("StoryId", story_id)
}

pub(crate) fn story_review_entry_type<'a>(group: &Record<'a>) -> Option<&'a str> {
    group.enum_name("EntryType", "enum__Torappu_StoryReviewEntryType")
}

fn is_story_collection(group: &Record<'_>) -> bool {
    story_review_entry_type(group) == Some("MINI_ACTIVITY")
}

// 活动关卡可先于回顾窗口开放，回顾时间不能限制关卡和剧情结算。
pub(crate) fn chapter_archive_available(group: &Record<'_>, now: i64) -> bool {
    match story_review_entry_type(group) {
        Some("ACTIVITY" | "MAINLINE") => {}
        Some(_) => return true,
        None => return false,
    }
    let Some(show) = group.i64("StartShowTime") else { return false };
    let started = if show > 0 {
        show <= now
    } else {
        group.i64("StartTime").is_some_and(|start| start <= now)
    };
    started && group.i64("EndShowTime").is_some_and(|end| end < 0 || now <= end)
}

fn collection_archive_open(group_id: &str, group: &Record<'_>, now: i64) -> bool {
    // 联动公告明确说明「好久不见」不收录，内容表以 2099 年时间占位。
    group_id != "act13mini"
        && group
            .i64("StartShowTime")
            .is_some_and(|start| start > 0 && start <= now)
        && group
            .i64("EndShowTime")
            .is_some_and(|end| end < 0 || now <= end)
}

fn review_group_available(
    state: &mut PlayerState,
    package: &Package,
    group_id: &str,
    group: &Record<'_>,
    now: i64,
) -> bool {
    match story_review_entry_type(group) {
        Some("MINI_ACTIVITY") => {}
        Some(_) => return group.i64("StartTime").is_some_and(|start| start <= now),
        None => return false,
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

// 新档模板完成剧情后，回顾条目仍须保持未读。
pub(crate) fn seed_authored_template_plot(
    state: &mut PlayerState, package: &Package, now: i64, group_id: &str, story_id: &str,
) -> RuleResult<bool> {
    let group = some_or!(package.record(STORY_REVIEW_TABLE, REVIEWS_CONTAINER, group_id), return Ok(false));
    let kind = story_review_entry_type(&group);
    if !matches!(kind, Some("MAINLINE" | "ACTIVITY"))
        || !review_group_available(state, package, group_id, &group, now)
    {
        return Ok(false);
    }
    if kind == Some("MAINLINE") && !chapter_archive_available(&group, now) {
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
    if authored.require_bool("Disabled")?
        || authored.table("Condition").and_then(|condition| condition.list("ExcludedFlags"))
            .is_some_and(|flags| !flags.is_empty())
    {
        // A template must not select a mutually exclusive player branch.
        return Ok(false);
    }
    let saved = ReviewGroup::load(state, group_id);
    if saved.unlocked(story_id)
        || plot.str("StoryDependence").filter(|id| !id.is_empty() && *id != story_id)
            .is_some_and(|prior| !saved.unlocked(prior))
    {
        return Ok(false);
    }
    let mut candidate = state.fork();
    if authored.require_bool("NeedCommit")? {
        finish_story(&mut candidate, Some(package), now, script)?;
        if candidate.get_i64(&["status", "flags", script]).unwrap_or(0) <= 0 {
            return Ok(false);
        }
    }
    let added = if kind == Some("ACTIVITY") {
        record_completed_activity_plot(&mut candidate, package, now, stage_id, &stage)?
            && ReviewGroup::load(&mut candidate, group_id).unlocked(story_id)
    } else if story_can_seed(&mut candidate, package, &saved, now, &group, plot) {
        let mut updated = ReviewGroup::load(&mut candidate, group_id);
        updated.seed(story_id, now, 0) && updated.store(&mut candidate)?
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
        if !is_story_collection(&group)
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
                match row.enum_name("UnLockType", STORY_REVIEW_UNLOCK_ENUM) {
                    Some("USE_ITEM") => {
                        let (item, count) = coin_cost(row)?;
                        if state.inventory_count(item) >= count {
                            unlock_story_by_coin(state, Some(package), now, id)?;
                        }
                        if !ReviewGroup::load(state, &group_id).unlocked(id) {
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
    if !is_story_collection(&definition) || story_in_group(&definition, story_id).is_none() {
        return Ok(false);
    }
    let mut saved = ReviewGroup::load(state, group_id);
    if !saved.seed(story_id, now, 0) {
        return Ok(false);
    }
    let mut prepared = state.fork();
    saved.store(&mut prepared)?;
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
    let authored = some_or!(package.record(STORY_TABLE, STORIES_CONTAINER, story_txt), return Ok(false));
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
            .and_then(|pkg| pkg.record(STORY_REVIEW_TABLE, REVIEWS_CONTAINER, id))
            .and_then(|row| row.i64("StartShowTime"))
            .is_none()
        {
            return Ok(None);
        }
    }
    let key = group_key_of(state, story_id);
    if let Some(pkg) = package {
        if let Some(group) = pkg.record(STORY_REVIEW_TABLE, REVIEWS_CONTAINER, &key) {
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

pub fn reward_group(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    group_id: &str,
) -> RuleResult<Vec<GrantedItem>> {
    let Some(Value::Object(group)) = state.get(&[REVIEW, "groups", group_id]) else {
        return Ok(Vec::new());
    };
    let claimed = group.field_i64("rts").is_some_and(|value| value > 0);
    if claimed {
        return Ok(Vec::new());
    }
    let package = package.or_internal("内容包未加载，无法发放剧情回顾奖励")?;
    let definition = some_or!(package.record(STORY_REVIEW_TABLE, REVIEWS_CONTAINER, group_id), return Ok(Vec::new()));
    if is_story_collection(&definition)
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
    let list = definition.table_list_or_empty("Rewards").or_internal("剧情组奖励列表无效")?;
    let rewards = RewardBundle::from_list(package, list)?;
    if rewards.is_empty() {
        return Ok(Vec::new());
    }
    let items = grant_rewards(state, Some(package), now, &rewards)?;
    state.set_value_with_delta_root(&[REVIEW], &["groups", group_id, "rts"], json!(now))?;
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
    if trial.require_i64("RewardStartTime")? > now {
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
    let Some(Value::Object(mut group)) = state.get(&[REVIEW, "groups", group_id]) else {
        return Ok(RestoreRewardOutcome::default());
    };
    let mut pending = Vec::new();
    {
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
            let trial_id = reward.require_str("TrialRewardId")?;
            if !reward_ids.iter().any(|id| id == trial_id)
                || claimed.contains(trial_id)
                || !requested.insert(trial_id)
            {
                continue;
            }
            let target = reward.i64("TargetStoryCount").filter(|count| *count >= 0)
                .or_internal("故事集记录修复目标无效")?;
            if unlocked.len() < target as usize {
                continue;
            }
            let item = reward.table("Item").or_internal("故事集记录修复缺少奖励")?;
            pending.push((trial_id, RewardBundle::from_record(package, item)?));
        }
        if pending.is_empty() {
            return Ok(RestoreRewardOutcome::default());
        }
    }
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
        prepared.set_value_with_delta_root(
            &[REVIEW], &["groups", group_id, "trailRewards"], Value::Array(std::mem::take(claimed)),
        )?;
        *state = prepared;
    }
    Ok(outcome)
}

fn story_condition_met(
    state: &mut PlayerState,
    condition: &Record<'_>,
    flags: &Map<String, Value>,
) -> RuleResult<bool> {
    let progress = state.get_i64_or_zero(&["status", "progress"]);
    let min = condition.require_i64("MinProgress")?;
    let max = condition.require_i64("MaxProgress")?;
    if (min >= 0 && progress < min) || (max >= 0 && progress > max) {
        return Ok(false);
    }
    if state.get_i64_or_zero(&["status", "level"])
        < condition.require_i64("MinPlayerLevel")?
    {
        return Ok(false);
    }
    let has_flag = |flag: &str| flags.field_i64(flag).unwrap_or(0) > 0;
    for (field, required) in [("RequiredFlags", true), ("ExcludedFlags", false)] {
        if let Some(flags) = condition.list(field) {
            for index in 0..flags.len() {
                let flag = flags.str(index).or_internal("剧情标记条件无效")?;
                if has_flag(flag) != required {
                    return Ok(false);
                }
            }
        }
    }
    Ok(condition.list("RequiredStages").is_none_or(|stages| {
        (0..stages.len()).all(|i| stages.table(i).is_some_and(|row| stage_matches(state, row)))
    }))
}

fn announcement_open(package: &Package, story: Record<'_>, now: i64) -> RuleResult<bool> {
    let trigger = story.table("Trigger").or_internal("剧情缺少触发配置")?;
    let trigger_type = trigger.require_enum("Type", "enum__Torappu_StoryData_Trigger_TriggerType")?;
    if trigger_type != "ACTIVITY_ANNOUNCE" {
        return Ok(true);
    }
    let id = trigger.require_str("Key")?;
    let row = package.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, id).or_internal("剧情公告缺少活动配置")?;
    Ok(match row.require_enum("Type", ACTIVITY_ENUM)? {
        "AVG_ONLY" => {
            ActivityPeriod::Play.contains_with_positive_start(row, now)
                || (id == "act8d2" && april_fool::archive_open_since_2021(package, now))
        }
        "TYPE_ACT17D7" if id == april_fool::RAP_ACTIVITY => {
            april_fool::archive_open_since_2021(package, now)
        }
        "APRIL_FOOL" if april_fool::FAMILIES.contains(&id) => {
            april_fool::family_open(package, id, now, ActivityPeriod::Play)
        }
        _ => true,
    })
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
