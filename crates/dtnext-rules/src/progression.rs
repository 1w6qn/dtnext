//! 任务、勋章、档案与成长奖励。

pub mod cg_gallery;
pub mod equipment_mission;
pub(crate) mod favor;
pub mod gallery;
pub mod mainline_bp;
pub mod medal;
pub mod medal_progress;
pub mod mission;
pub mod performance_story;
pub mod retro;
pub mod retro_pass;
pub mod retro_refresh;
pub mod sp_char;
pub mod special_operator;
pub mod story_collection;
pub mod story_review;

/// Read an ordered content string vector; missing fields and non-string entries are skipped.
fn str_list(record: &dtnext_data::Record<'_>, name: &str) -> Vec<String> {
    let Some(list) = record.list(name) else {
        return Vec::new();
    };
    (0..list.len())
        .filter_map(|i| list.str(i))
        .map(str::to_string)
        .collect()
}
