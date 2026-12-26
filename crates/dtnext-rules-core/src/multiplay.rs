use std::collections::BTreeMap;
use serde::{Deserialize, Serialize};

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

impl BattleCounters {
    pub fn count(&self, units: &str, event: &str) -> i64 {
        let recorded: Vec<_> = units
            .split('^')
            .filter_map(|unit| self.recorded_events.get(unit)?.get(event))
            .collect();
        if !recorded.is_empty() {
            return recorded.into_iter().copied().fold(0, i64::saturating_add);
        }
        if !matches!(event, "born" | "killed") {
            return self
                .skill_triggers
                .iter()
                .filter(|(skill, _)| {
                    *skill == event
                        || skill
                            .strip_prefix(event)
                            .is_some_and(|suffix| suffix.starts_with('_'))
                })
                .map(|(_, count)| (*count).max(0))
                .fold(0, i64::saturating_add);
        }
        units
            .split('^')
            .filter_map(|unit| self.events.get(unit)?.get(event))
            .map(|count| (*count).max(0))
            .fold(0, i64::saturating_add)
    }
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
