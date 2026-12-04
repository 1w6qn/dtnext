use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;

use crate::{RuleError, battle, grant::RewardBundle};

pub(super) fn validated_times(row: Record<'_>) -> Option<(i64, i64, i64)> {
    let start = row.i64("StartTime")?;
    let end = row.i64("EndTime")?;
    let reward_end = row.i64("RewardEndTime")?;
    (start > 0 && start <= end && end <= reward_end).then_some((start, end, reward_end))
}

pub(super) fn edition_at<'a>(
    package: &Package,
    now: i64,
    rewards: bool,
    editions: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
    let end_field = if rewards { "RewardEndTime" } else { "EndTime" };
    editions
        .into_iter()
        .find(|id| in_window(package, id, now, end_field))
}

pub(super) fn in_window(package: &Package, id: &str, now: i64, end_field: &str) -> bool {
    package.record("activity_table", "BasicInfo", id).is_some_and(|row| {
        matches!((row.i64("StartTime"), row.i64(end_field)),
            (Some(start), Some(end)) if start > 0 && (start..=end).contains(&now))
    })
}

pub(super) fn stage_state(state: &mut PlayerState, stage: &str) -> i64 {
    state.get_i64(&["dungeon", "stages", stage, "state"]).unwrap_or_default()
}

pub(super) fn stage_cleared(state: &mut PlayerState, stage: &str) -> bool {
    stage_state(state, stage) >= 2
}

pub(super) fn seed_stage_entries<'a>(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stages: impl IntoIterator<Item = &'a str>,
    mut can_open: impl FnMut(&mut PlayerState, &str) -> bool,
) -> Result<(), RuleError> {
    for id in stages {
        let path = ["dungeon", "stages", id];
        if !state.contains(&path)
            && can_open(state, id)
            && battle::resolve_stage_at(package, id, now).is_some_and(|stage| {
                battle::stage_conditions_satisfied(state, &stage.unlock_conditions)
            })
        {
            state.set_value(&path, battle::default_stage_state(id))?;
        }
    }
    Ok(())
}

pub(super) fn lucky_furniture(
    package: &Package,
    sample: u64,
    theme_ids: &[&str],
) -> Option<RewardBundle> {
    let themes = package
        .root_record("building_data", "clz_Torappu_BuildingData")?
        .table("CustomData")?
        .list("Themes")?;
    // Retain table order, including repeated furniture entries, for replay stability.
    let mut pool = Vec::new();
    for theme in (0..themes.len()).filter_map(|index| themes.table(index)) {
        if !theme.str("Key").is_some_and(|id| theme_ids.contains(&id)) {
            continue;
        }
        if let Some(items) = theme.table("Value").and_then(|row| row.list("Furnitures")) {
            pool.extend((0..items.len()).filter_map(|index| items.str(index)));
        }
    }
    let index = sample.checked_rem(pool.len() as u64)? as usize;
    Some(RewardBundle::new(pool[index], 1, "FURN"))
}
