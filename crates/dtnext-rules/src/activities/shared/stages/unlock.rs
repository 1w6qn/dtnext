//! 活动开放与解锁链补建。开战准入和自动补建有各自的例外，不能直接互换。

use dtnext_rules_core::stage::rank_passed;
use dtnext_rules_core::activity::stage_state;
use dtnext_rules_core::stage::{UnlockIndex, DUNGEON};
use dtnext_state::{DungeonStageEntry, DungeonStageField};
use super::*;
use crate::activities::shared::sidestory::SideStoryStages;

// 先收集再写入，避免一次通关递归解锁下一层。额外免理智次数由活动单独维护。
pub(crate) fn scan_unlock_chain(
    state: &mut PlayerState,
    package: &Package,
    anchor_stage: &str,
    anchor_state: i64,
    now: i64,
) -> RuleResult<Vec<String>> {
    let index = UnlockIndex::load(package);
    let mut unlocked = Vec::new();
    if rank_passed(anchor_state) && matches!(anchor_stage, year5::LIMITED_ENTRY | year5::PERMANENT_ENTRY) {
        unlocked.extend(year5::open_chapter(state, package, now)?.map(str::to_owned));
    }
    let mut writes = Vec::new();
    for (stage_id, conditions) in index.dependents(anchor_stage) {
        let in_year5_chapter = year5::chapter_stage(package, stage_id);
        if !can_unlock(state, package, stage_id, now, in_year5_chapter) {
            continue;
        }
        let passed = conditions.iter().all(|(prerequisite, need)| {
            (in_year5_chapter && year5::lift_prerequisite(package, now, prerequisite))
                || (prerequisite == anchor_stage && anchor_state >= *need)
                || stage_state(state, prerequisite) >= *need
        });
        if !passed {
            continue;
        }
        let mut entry = DungeonStageEntry::new(stage_id);
        entry.set(DungeonStageField::NoCostCount, 0);
        writes.push(entry);
        unlocked.push(stage_id.to_owned());
    }
    for entry in writes {
        state.put_dungeon_stage_entry(entry)?;
    }
    Ok(unlocked)
}

fn can_unlock(
    state: &mut PlayerState,
    package: &Package,
    stage_id: &str,
    now: i64,
    in_year5_chapter: bool,
) -> bool {
    if stage_id == year5::EG6 && !year5::hidden_story_open(state) {
        return false;
    }
    if in_year5_chapter
        && (stage_not_open_yet(package, stage_id, now) || !year5::chapter_ready(state, package, now))
    {
        return false;
    }
    if requires_separate_entry(package, stage_id) {
        return false;
    }
    if crate::mainss::stage_open(package, stage_id, now)
        .is_some_and(|open| !open || !crate::mainss::player_stage_open(state, package, stage_id, now))
    {
        return false;
    }
    if !crate::act9d0::player_stage_open(state, package, stage_id, now) {
        return false;
    }
    if crate::act13d5::stage_open(package, stage_id, now)
        .is_some_and(|open| !open || !crate::act13d5::player_stage_open(state, package, stage_id, now))
    {
        return false;
    }
    if crate::multiplayer::interlock::stage_belongs(stage_id) && stage_not_open_yet(package, stage_id, now) {
        return false;
    }
    if let Some(open) = story_collection::stage_gate(package, stage_id, now) {
        if !open || !story_collection::entered(state) {
            return false;
        }
    }
    if crate::act36side::is_stage(stage_id)
        && (stage_not_open_yet(package, stage_id, now) || !crate::act36side::entered(state))
    {
        return false;
    }
    if crate::act45side::stage_belongs(stage_id) && stage_not_open_yet(package, stage_id, now) {
        return false;
    }
    if crate::act12side::manual_fog_stage(package, now, stage_id)
        || (crate::act11d0::stage_belongs(stage_id)
            && (stage_not_open_yet(package, stage_id, now)
                || !crate::act11d0::player_stage_open(state, package, stage_id, now)))
    {
        return false;
    }
    if let Some(open) = ACT5D0.open(package, stage_id, now) {
        if !open || !ACT5D0.player_open(state, package, stage_id, now) {
            return false;
        }
    }
    let blocked = |state: &mut PlayerState, story: &SideStoryStages| {
        story.belongs(stage_id)
            && (stage_not_open_yet(package, stage_id, now)
                || !story.player_open(state, package, stage_id, now))
    };
    if [&ACT20, &ACT19, &ACT21, &ACT25].into_iter().any(|story| blocked(state, story)) {
        return false;
    }
    if stage_id.starts_with("act50side_")
        && (stage_not_open_yet(package, stage_id, now)
            || !crate::act24side::stage_item_unlocked(state, package, stage_id))
    {
        return false;
    }
    if blocked(state, &ACT27) {
        return false;
    }
    if crate::act35side::stage_open(package, stage_id, now)
        .is_some_and(|open| !open || !crate::act35side::player_stage_open(state, package, stage_id, now))
    {
        return false;
    }
    if blocked(state, &ACT29) {
        return false;
    }
    if act32side::stage_belongs(stage_id)
        && (!crystal_arrow::stage_open(package, stage_id, now) || !act32side::unlocked(state))
    {
        return false;
    }
    if [&ACT38, &ACT42, &ACT44].into_iter().any(|story| blocked(state, story)) {
        return false;
    }
    if snow_mountain::stage_belongs(stage_id)
        && (stage_not_open_yet(package, stage_id, now)
            || !ACT46.player_open(state, package, stage_id, now))
    {
        return false;
    }
    if crate::act54side::stage_belongs(stage_id)
        && (stage_not_open_yet(package, stage_id, now) || !crate::act54side::entered(state))
    {
        return false;
    }
    if crate::arkodc::stage_belongs(stage_id)
        && (!crate::arkodc::standard_stage(stage_id) || !crate::arkodc::stage_open(package, stage_id, now))
    {
        return false;
    }
    if state.get(&[DUNGEON, "stages", stage_id]).is_some() {
        return false;
    }
    if let Some(edition) = obsidian::edition_at(package, now, stage_id) {
        if !obsidian::available(state, package, now, stage_id, edition) {
            return false;
        }
    }
    true
}
