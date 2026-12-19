use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::{
    story_review::{self, REVIEWS_CONTAINER, STORIES_CONTAINER, STORY_REVIEW_TABLE, STORY_TABLE},
    RuleError,
};

/// Called only by the authored full-progress template. Closed chapters and
/// actual player-dependent or unproven paths are left for regular play.
pub(super) fn seed(
    state: &mut PlayerState, package: &Package, now: i64,
) -> Result<(), RuleError> {
    seed_home_tutorial(state, package, now)?;
    super::feature_guides::seed(state, package, now)?;
    let mut groups = package.keys(STORY_REVIEW_TABLE, REVIEWS_CONTAINER).unwrap_or_default();
    groups.sort_unstable();
    let mut pending = Vec::new();
    for group_id in &groups {
        if let Some(entries) = package.record(STORY_REVIEW_TABLE, REVIEWS_CONTAINER, group_id)
            .and_then(|record| record.list("InfoUnlockDatas"))
        {
            for i in 0..entries.len() {
                if let Some(id) = entries.table(i).and_then(|row| row.str("StoryId")) {
                    pending.push((group_id.as_str(), id));
                }
            }
        }
    }
    let mut seeded_groups = std::collections::BTreeSet::new();
    loop {
        let mut progress = false;
        let mut next = Vec::new();
        for (group, id) in pending {
            if story_review::seed_authored_template_plot(state, package, now, group, id)? {
                progress = true;
                story_review::read_template_archive_once(state, package, now, group, id)?;
                seeded_groups.insert(group);
            } else {
                next.push((group, id));
            }
        }
        if !progress || next.is_empty() { break; }
        pending = next;
    }
    for group in seeded_groups {
        // The normal handler requires the complete native set and de-duplicates
        // the claim. Unread archive flags are not rewritten as viewing records.
        story_review::reward_group(state, Some(package), now, group)?;
    }
    settle_mainline_archives(state, package, now, &groups)?;
    story_review::settle_template_collection_archives(state, package, now)?;
    Ok(())
}

/// Mainline archive entries are enterable, not display-only mini-activity
/// entries. Only read those whose authored prerequisites and actual saved
/// stage clears allow the normal archive command to unlock them.
fn settle_mainline_archives(
    state: &mut PlayerState, package: &Package, now: i64, groups: &[String],
) -> Result<(), RuleError> {
    for group in groups {
        let Some(row) = package.record(STORY_REVIEW_TABLE, REVIEWS_CONTAINER, group) else { continue; };
        if package.enum_name("enum__Torappu_StoryReviewEntryType", row.i64("EntryType").unwrap_or_default()) != Some("MAINLINE") {
            continue;
        }
        let Some(stories) = row.list("InfoUnlockDatas") else { continue; };
        for story in stories.records() {
            let Some(id) = story.str("StoryId") else { continue; };
            if story.i64("StoryCanEnter") != Some(1) { continue; }
            let needed = story.i64("StageCount").unwrap_or(0);
            let eligible = if needed > 0 {
                story.list("RequiredStages").is_some_and(|stages| {
                    let count = stages.records().filter(|stage| {
                        let Some(id) = stage.str("StageId") else { return false; };
                        let clear = state.get_i64(&["dungeon", "stages", id, "state"]).unwrap_or(0);
                        clear >= 2 && clear >= stage.i64("MinState").unwrap_or(0)
                            && clear <= stage.i64("MaxState").unwrap_or(0)
                    }).count();
                    usize::try_from(needed).is_ok_and(|needed| count >= needed)
                })
            } else {
                story.str("StoryTxt").is_some_and(|script| script.starts_with("obt/guide/beg/"))
                    && state.get_i64(&["dungeon", "stages", "main_00-01", "state"])
                        .is_some_and(|clear| clear >= 2)
            };
            if eligible {
                story_review::read_template_archive_once(state, package, now, group, id)?;
            }
        }
        story_review::reward_group(state, Some(package), now, group)?;
    }
    Ok(())
}

/// The ordinary main-progress tutorial has an explicit monotonic checkpoint
/// chain. Start the full template at the reachable end through its native
/// story command, not through client runtime suppression or viewing records.
fn seed_home_tutorial(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    let mut chain = Vec::new();
    let mut target = 0;
    for id in package.keys(STORY_TABLE, STORIES_CONTAINER).unwrap_or_default() {
        if !id.starts_with("obt/guide/l") { continue; }
        let Some(row) = package.record(STORY_TABLE, STORIES_CONTAINER, &id) else { continue; };
        let Some(progress) = row.i64("SetProgress").filter(|n| *n > 0) else { continue; };
        if row.bool("Disabled") == Some(true) || row.bool("NeedCommit") != Some(true) {
            continue;
        }
        let excluded = row.table("Condition").and_then(|c| c.list("ExcludedFlags"))
            .is_some_and(|flags| !flags.is_empty());
        if excluded {
            // The alternative beginner skill-upgrade guide is mutually
            // exclusive. Choose the advanced guide only if its feature
            // truly exists in the standard prebuilt base.
            let already_built = state.get(&["building","roomSlots"]).and_then(|rooms|
                rooms.as_object().map(|rooms| rooms.values()
                    .any(|room|room["roomId"]=="TRAINING"&&room["state"]==2))).unwrap_or(false);
            if !already_built || row.table("Trigger").and_then(|t|t.str("Key")) != Some("training_sys_intro") {
                continue;
            }
        }
        target = target.max(progress);
        chain.push((progress, id));
    }
    chain.sort_unstable();
    loop {
        let prior=state.get_i64(&["status","progress"]).unwrap_or(0);
        for (_, id) in &chain {
            story_review::finish_story(state, Some(package), now, id)?;
        }
        let progress=state.get_i64(&["status","progress"]).unwrap_or(0);
        if progress>=target { return Ok(()); }
        if progress<=prior {
            return Err(RuleError::internal(format!(
                "Maxed tutorial checkpoint is not reachable: {progress}/{target}"
            )));
        }
    }
}
