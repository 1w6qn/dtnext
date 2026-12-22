pub(crate) use mission_progress::char_growth as account;
pub use gallery::cg_gallery;
pub mod equipment_mission;
pub(crate) use dtnext_rules_core::favor;
pub mod gallery;
pub mod mainline_bp;
pub mod medal;
pub mod medal_progress;
pub mod mission;
pub(crate) mod mission_progress;
pub use gallery::performance_story;
pub mod retro;
pub use retro::retro_pass;
pub mod retro_refresh;
pub mod sp_char;
pub mod special_operator;
pub mod story_collection;
pub mod story_review;

use dtnext_rules_core::str_list;

fn highest_specialization(row: &dtnext_state::ObjectRow<'_>) -> Option<i64> {
    #[derive(serde::Deserialize)]
    struct Skill {
        #[serde(rename = "specializeLevel", default)]
        level: i64,
    }

    let bytes = row.array_json("skills")?;
    if bytes == b"[]" {
        return None;
    }
    match serde_json::from_slice::<Vec<Skill>>(bytes) {
        Ok(skills) => skills.into_iter().map(|skill| skill.level).max(),
        // 导入档中非对象技能或非整型专精等级按 0 计，其余技能仍参与取最大值。
        Err(_) => highest_specialization_value(&row.get_value("skills")?),
    }
}

fn highest_specialization_value(skills: &serde_json::Value) -> Option<i64> {
    skills.as_array()?.iter()
        .map(|skill| skill.get("specializeLevel").and_then(serde_json::Value::as_i64).unwrap_or(0))
        .max()
}
