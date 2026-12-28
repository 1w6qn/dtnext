use dtnext_rules_core::stage::rank_passed;
use dtnext_rules_core::activity::stage_state;
use dtnext_rules_core::stage::{UnlockIndex, DUNGEON};
use dtnext_state::DungeonStageEntry;
use super::*;

// 先收集再写入，避免一次通关递归解锁下一层。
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
        let passed = conditions.iter().all(|(prerequisite, need)| {
            (in_year5_chapter && year5::lift_prerequisite(package, now, prerequisite))
                || (prerequisite == anchor_stage && anchor_state >= *need)
                || stage_state(state, prerequisite) >= *need
        });
        let archive_entry = anchor_stage == dtnext_rules_core::activity::MAIN_ENTRY
            && retro::stage_archive(package, stage_id, now).is_some()
            && !crate::mainss::is_stage(package, stage_id);
        if !passed
            || state.contains(&[DUNGEON, "stages", stage_id])
            || crate::act12side::manual_fog_stage(package, now, stage_id)
            || (!archive_entry && resolve_player_stage_at(state, package, stage_id, now).is_none())
        {
            continue;
        }
        writes.push(DungeonStageEntry::new(stage_id));
        unlocked.push(stage_id.to_owned());
    }
    for entry in writes {
        state.put_dungeon_stage_entry(entry)?;
    }
    Ok(unlocked)
}
