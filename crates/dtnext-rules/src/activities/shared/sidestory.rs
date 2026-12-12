//! Side Story 共用关卡与战斗处理；期次选择、玩家资格与发奖策略仍由活动持有。

pub(in crate::activities) mod battle;
mod stages;
mod window;

pub(in crate::activities) use stages::{
    Archive, SideStoryStages, archive_open, edition_suffix, edition_zone_open, seed_open_entries,
    seed_player_entries, seed_resolved_stage, seed_stage_entries, seed_static_entries, stage_cleared,
    stage_state, stage_valid, valid_at,
};
pub(in crate::activities) use window::{
    ActivityPeriod, ActivityWindow, edition_at, in_window, latest_edition_at, row_in_window,
    validated_times,
};

use crate::grant::RewardBundle;
use dtnext_data::Package;

pub(in crate::activities) fn lucky_furniture(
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
