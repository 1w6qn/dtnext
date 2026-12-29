use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const ID: &str = "act17d1";

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Floor {
    Upper,
    Lower,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct BattleCounters {
    pub events: BTreeMap<String, BTreeMap<String, i64>>,
    #[serde(default)]
    pub recorded_events: BTreeMap<String, BTreeMap<String, i64>>,
    #[serde(default)]
    pub skill_triggers: BTreeMap<String, i64>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Squad {
    pub name: String,
    pub squad: Vec<SquadItem>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct SquadItem {
    pub inst_id: i32,
    pub char_id: String,
    pub level: i32,
    pub phase: i32,
    pub favor_point: i32,
    pub potential_rank: i32,
    pub skill_index: i32,
    pub spec_skill_level: i32,
    pub skill_level: i32,
    pub skin_id: String,
    pub tmpl_id: String,
}
