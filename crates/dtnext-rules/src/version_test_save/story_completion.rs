use std::collections::{BTreeMap, BTreeSet};

use crate::{
    RuleError,
    story_review::{self, REVIEWS_CONTAINER, STORIES_CONTAINER, STORY_REVIEW_TABLE, STORY_TABLE},
};
use dtnext_rules_core::activity::{stage_cleared, window::ActivityPeriod};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE};

fn entry_kind<'a>(package: &'a Package, group: Record<'_>) -> Option<&'a str> {
    package.enum_name(
        "enum__Torappu_StoryReviewEntryType",
        group.i64_or_zero("EntryType"),
    )
}

fn activity_playable(package: &Package, id: &str, now: i64) -> bool {
    package
        .record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, id)
        .is_some_and(|row| ActivityPeriod::Play.contains_with_positive_start(row, now))
}

pub(super) struct BattleScenes {
    before: Vec<String>,
    after: Vec<String>,
}

impl BattleScenes {
    pub(super) fn released(package: &Package, stages: &BTreeSet<String>, now: i64) -> Self {
        let mut availability = BTreeMap::new();
        for id in package
            .keys(STORY_REVIEW_TABLE, REVIEWS_CONTAINER)
            .unwrap_or_default()
        {
            let Some(group) = package.record(STORY_REVIEW_TABLE, REVIEWS_CONTAINER, &id) else {
                continue;
            };
            let open = match entry_kind(package, group) {
                Some("MAINLINE") => story_review::chapter_archive_available(&group, package, now),
                Some("ACTIVITY") => {
                    story_review::chapter_archive_available(&group, package, now)
                        || activity_playable(package, &id, now)
                }
                _ => false,
            };
            for row in group.records("InfoUnlockDatas") {
                if let Some(script) = row.nonempty_str("StoryTxt") {
                    *availability.entry(script).or_insert(false) |= open;
                }
            }
        }
        let mut result = Self {
            before: Vec::new(),
            after: Vec::new(),
        };
        let mut scripts = package
            .keys(STORY_TABLE, STORIES_CONTAINER)
            .unwrap_or_default();
        scripts.sort_unstable();
        for script in scripts {
            let Some(row) = package.record(STORY_TABLE, STORIES_CONTAINER, &script) else {
                continue;
            };
            if availability.get(script.as_str()) == Some(&false)
                || row.bool("NeedCommit") != Some(true)
                || row.bool("Disabled") == Some(true)
                || row.bool("Repeatable") == Some(true)
                || row
                    .table("Condition")
                    .and_then(|c| c.list("ExcludedFlags"))
                    .is_some_and(|f| !f.is_empty())
            {
                continue;
            }
            let Some(trigger) = row.table("Trigger") else {
                continue;
            };
            if !trigger
                .nonempty_str("Key")
                .is_some_and(|stage| stages.contains(stage))
            {
                continue;
            }
            match package.enum_name(
                "enum__Torappu_StoryData_Trigger_TriggerType",
                trigger.i64_or_zero("Type"),
            ) {
                Some("BEFORE_BATTLE") => result.before.push(script),
                Some("AFTER_BATTLE") => result.after.push(script),
                _ => {}
            }
        }
        result
    }
    pub(super) fn before(
        &self,
        state: &mut PlayerState,
        package: &Package,
        now: i64,
    ) -> RuleResult {
        finish_scenes(state, package, now, &self.before)
    }
    pub(super) fn after(&self, state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
        finish_scenes(state, package, now, &self.after)
    }
}

fn finish_scenes(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    scenes: &[String],
) -> RuleResult {
    for script in scenes {
        story_review::finish_story(state, Some(package), now, script)?;
    }
    Ok(())
}

pub(super) fn seed(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    seed_home_tutorial(state, package, now)?;
    super::feature_guides::seed(state, package, now)?;
    let mut groups = package
        .keys(STORY_REVIEW_TABLE, REVIEWS_CONTAINER)
        .unwrap_or_default();
    groups.sort_unstable();
    let unlocked_operator_sets: BTreeSet<String> = state
        .get(&["troop", "addon"])
        .iter()
        .flat_map(|addons| addons.object_values())
        .flat_map(|addon| addon["story"].object_entries())
        .filter(|(_, receipt)| receipt["fts"].as_i64().is_some_and(|ts| ts > 0))
        .map(|(id, _)| id.clone())
        .collect();

    for id in &groups {
        let Some(group) = package.record(STORY_REVIEW_TABLE, REVIEWS_CONTAINER, id) else {
            continue;
        };
        let kind = entry_kind(package, group);
        let live = kind == Some("ACTIVITY") && activity_playable(package, id, now);
        let open = story_review::chapter_archive_available(&group, package, now);
        if !match kind {
            Some("NONE") => unlocked_operator_sets.contains(id),
            Some("MAINLINE") => open,
            Some("ACTIVITY") => open || live,
            _ => false,
        } {
            continue;
        }
        for plot in group.records("InfoUnlockDatas") {
            let Some(story_id) = plot.nonempty_str("StoryId") else {
                continue;
            };
            if live && !open {
                story_review::seed_authored_template_plot(state, package, now, id, story_id)?;
                continue;
            }
            let eligible = match kind {
                Some("NONE") => true,
                Some("ACTIVITY") => {
                    plot.i64("StoryCanShow") == Some(1) && plot.i64("StoryCanEnter") == Some(1)
                }
                Some("MAINLINE") => {
                    plot.i64("StoryCanEnter") == Some(1)
                        && (plot.i64_or_zero("StageCount") > 0
                            && plot.records("RequiredStages").any(|stage| {
                                stage
                                    .nonempty_str("StageId")
                                    .is_some_and(|id| stage_cleared(state, id))
                            })
                            || plot
                                .nonempty_str("StoryTxt")
                                .is_some_and(|script| script.starts_with("obt/guide/beg/"))
                                && stage_cleared(state, "main_00-01"))
                }
                _ => false,
            };
            if eligible {
                story_review::read_template_archive_once(state, package, now, id, story_id)?;
            }
        }
        story_review::reward_group(state, Some(package), now, id)?;
    }
    story_review::settle_template_collection_archives(state, package, now)?;
    Ok(())
}

fn seed_home_tutorial(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    let mut chain = Vec::new();
    let mut target = 0;
    for id in package
        .keys(STORY_TABLE, STORIES_CONTAINER)
        .unwrap_or_default()
    {
        if !id.starts_with("obt/guide/l") {
            continue;
        }
        let Some(row) = package.record(STORY_TABLE, STORIES_CONTAINER, &id) else {
            continue;
        };
        let Some(progress) = row.i64("SetProgress").filter(|n| *n > 0) else {
            continue;
        };
        if row.bool("Disabled") == Some(true) || row.bool("NeedCommit") != Some(true) {
            continue;
        }
        let excluded = row
            .table("Condition")
            .and_then(|c| c.list("ExcludedFlags"))
            .is_some_and(|flags| !flags.is_empty());
        if excluded {
            // 两种技能引导互斥，仅在预建基建已支持时选择高级引导。
            let already_built = state
                .get(&["building", "roomSlots"])
                .and_then(|rooms| {
                    rooms.as_object().map(|rooms| {
                        rooms
                            .values()
                            .any(|room| room["roomId"] == "TRAINING" && room["state"] == 2)
                    })
                })
                .unwrap_or(false);
            if !already_built
                || row.table("Trigger").and_then(|t| t.str("Key")) != Some("training_sys_intro")
            {
                continue;
            }
        }
        target = target.max(progress);
        chain.push((progress, id));
    }
    chain.sort_unstable();
    loop {
        let prior = state.get_i64_or_zero(&["status", "progress"]);
        for (_, id) in &chain {
            story_review::finish_story(state, Some(package), now, id)?;
        }
        let progress = state.get_i64_or_zero(&["status", "progress"]);
        if progress >= target {
            return Ok(());
        }
        if progress <= prior {
            return Err(RuleError::internal(format!(
                "Maxed tutorial checkpoint is not reachable: {progress}/{target}"
            )));
        }
    }
}
