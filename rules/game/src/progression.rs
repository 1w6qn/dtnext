pub(crate) use mission::progress::char_growth as account;
pub use gallery::cg_gallery;
pub mod earned;
pub mod equipment_mission;
pub(crate) use dtnext_rules_core::favor;
pub mod gallery;
pub mod mainline_bp;
pub mod medal;
pub mod mission;
pub use gallery::performance_story;
pub mod receipts;
pub mod retro;
pub use retro::retro_pass;
pub mod sp_char;
pub mod special_operator;
pub(super) mod story {
    pub mod collection;
    pub mod review;
}


fn highest_specialization(row: &dtnext_state::ObjectRow<'_>) -> Option<i64> {
    specialization_levels(*row).max()
}

fn specialization_levels(row: dtnext_state::ObjectRow<'_>) -> impl Iterator<Item = i64> {
    #[derive(serde::Deserialize)]
    struct Skill {
        #[serde(rename = "specializeLevel", default)]
        level: i64,
    }

    let skills = match row.array_json("skills") {
        None | Some(b"[]") => Vec::new(),
        Some(bytes) => serde_json::from_slice::<Vec<Skill>>(bytes).unwrap_or_else(|_| {
            // 导入档中格式异常的技能按 0 计，保留其它技能的专精等级。
            specialization_levels_value(&row.get_value("skills").unwrap_or_default())
                .map(|level| Skill { level })
                .collect()
        }),
    };
    skills.into_iter().map(|skill| skill.level)
}

fn specialization_levels_value(skills: &serde_json::Value) -> impl Iterator<Item = i64> + '_ {
    skills.as_array().into_iter().flatten()
        .map(|skill| skill.get("specializeLevel").and_then(serde_json::Value::as_i64).unwrap_or(0))
}
