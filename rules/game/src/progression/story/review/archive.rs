use super::rewards::collect_trail_rewards;
use super::*;

// 回顾组键可含下划线，须用内容表确认剧情归属，不能只截取 storyId 前缀。
pub(super) fn package_story<'a>(
    package: &'a Package,
    story_id: &str,
) -> Option<(String, Record<'a>, Record<'a>)> {
    package.records(STORY_REVIEW_TABLE, REVIEWS_CONTAINER).find_map(|(id, group)| {
        let story = story_in_group(&group, story_id)?;
        Some((id.to_owned(), group, story))
    })
}

pub(super) fn story_in_group<'a>(group: &Record<'a>, story_id: &str) -> Option<Record<'a>> {
    group.list("InfoUnlockDatas")?.find_by_str("StoryId", story_id)
}

pub(crate) fn story_review_entry_type<'a>(group: &Record<'a>) -> Option<&'a str> {
    group.enum_name("EntryType", "enum__Torappu_StoryReviewEntryType")
}

pub(super) fn is_story_collection(group: &Record<'_>) -> bool {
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

pub(super) fn collection_archive_open(group_id: &str, group: &Record<'_>, now: i64) -> bool {
    // 联动公告明确说明「好久不见」不收录，内容表以 2099 年时间占位。
    group_id != "act13mini"
        && group
            .i64("StartShowTime")
            .is_some_and(|start| start > 0 && start <= now)
        && group
            .i64("EndShowTime")
            .is_some_and(|end| end < 0 || now <= end)
}

pub(super) fn review_group_available(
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

pub(super) fn review_exchange_available(
    state: &mut PlayerState,
    package: &Package,
    group_id: &str,
    group: &Record<'_>,
    now: i64,
) -> bool {
    if LEGACY_IDS.contains(&group_id) {
        // 原活动的解锁入口是累计进度奖励。战地秘闻的归档日期与原活动余下的领取期重叠。
        return collection_archive_open(group_id, group, now)
            && !crate::story_collection::reward_open(package, group_id, now);
    }
    review_group_available(state, package, group_id, group, now)
}

// 新档模板完成剧情后，回顾条目仍须保持未读。
pub(crate) fn seed_authored_template_plot(
    state: &mut PlayerState, package: &Package, now: i64, group_id: &str, story_id: &str,
) -> RuleResult<bool> {
    let group = some_or!(package.story_review(group_id), return Ok(false));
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
        let row = some_or!(package.activity_info(group_id), return Ok(false));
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
    let authored = some_or!(package.story(script), return Ok(false));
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
        let group = some_or!(package.story_review(&group_id), continue);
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
) -> RuleResult<(usize, usize, Vec<Value>)> {
    let groups = usize::from(!reward_group(state, Some(package), now, id)?.is_empty());
    let (trials, outcome) = collect_trail_rewards(state, Some(package), now, id, Selection::All)?;
    Ok((groups, trials, outcome.push_messages))
}

pub(crate) fn settle_open_archive_rewards(
    state: &mut PlayerState, package: &Package, now: i64,
) -> RuleResult<(usize, usize)> {
    let mut groups = 0;
    let mut trials = 0;
    for id in state.object_keys(&["storyreview", "groups"]).unwrap_or_default() {
        let (group_count, trial_count, messages) = settle_archive_rewards(state, package, now, &id)?;
        crate::system_push::enqueue_messages(state, messages)?;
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

pub(super) fn settle_story_medals(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    group: &str,
) -> RuleResult {
    let medals = crate::medal_progress::settle_story_group_medals(state, package, now, group)?;
    medals.enqueue(state)
}

pub(crate) fn unlock_collection_story(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    group_id: &str,
    story_id: &str,
) -> RuleResult<bool> {
    let definition = some_or!(package.story_review(group_id), return Ok(false));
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
