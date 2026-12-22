use std::collections::BTreeMap;
use std::sync::Arc;
use dtnext_data::Package;
use dtnext_rules_core::activity::{tables::verified_basic, window::validated_times};

use dtnext_rules_core::activity::stage_cleared;
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};

pub const ID: &str = "act17d1";
pub(crate) const FAMILY: &str = "MULTIPLAY";

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Floor {
    Upper,
    Lower,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub(crate) enum Difficulty {
    Easy,
    Normal,
    Hard,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Stage {
    pub(crate) id: String,
    pub(crate) group_id: String,
    pub(crate) difficulty: Difficulty,
    pub(crate) unlock_stages: Vec<String>,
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
    pub(crate) fn count(&self, units: &str, event: &str) -> i64 {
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

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct KillScope {
    group: Option<String>,
    stage: Option<String>,
    floor: Option<Floor>,
    requires_win: bool,
}

impl KillScope {
    pub(crate) fn matches(&self, stage: &Stage, floor: Floor, won: bool) -> bool {
        (won || !self.requires_win)
            && self
                .group
                .as_ref()
                .is_none_or(|group| group == &stage.group_id)
            && self.stage.as_ref().is_none_or(|id| id == &stage.id)
            && self.floor.is_none_or(|required| required == floor)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Catalog {
    content_hash: String,
    pub(crate) battle_start: i64,
    pub(crate) end: i64,
    reward_end: i64,
    entry_stages: Vec<String>,
    pub(crate) linked_activity: String,
    pub(crate) stages: Vec<Stage>,
    pub(crate) kill_scopes: BTreeMap<String, KillScope>,
}

impl Catalog {
    pub(crate) fn stage(&self, id: &str) -> Option<&Stage> {
        self.stages.iter().find(|stage| stage.id == id)
    }

    pub(crate) fn battle_open(&self, now: i64) -> bool {
        (self.battle_start..=self.end).contains(&now)
    }

    pub(crate) fn rewards_open(&self, now: i64) -> bool {
        (self.battle_start..=self.reward_end).contains(&now)
    }

    pub(crate) fn entry_unlocked(&self, state: &mut PlayerState) -> bool {
        self.entry_stages.iter().all(|stage| stage_cleared(state, stage))
    }
}

pub(crate) fn catalog(package: &Package) -> Option<Arc<Catalog>> {
    struct Current(Option<Arc<Catalog>>);
    let result = package.cached_projection(|| {
        let load = || {
            let archive = package.release.as_ref()?;
            if (archive.client_version.as_deref(), archive.res_version.as_deref())
                != (Some("1.4.01"), Some("21-03-05-09-35-05-0ed8ea"))
            {
                return None;
            }
            let (start, end, reward_end) = validated_times(verified_basic(package, ID, FAMILY)?)?;
            let data: Catalog = dtnext_json::from_slice(package.rule_data("multiplay-act17d1")?).ok()?;
            (data.content_hash == package.content_hash && data.end == end && data.reward_end == reward_end
                && (start..=end).contains(&data.battle_start)
                && !data.linked_activity.is_empty()
                && !data.entry_stages.is_empty() && data.entry_stages.iter().all(|stage| !stage.is_empty())
                && !data.stages.is_empty() && data.stages.iter().all(|stage| !stage.id.is_empty() && !stage.group_id.is_empty()
                    && stage.unlock_stages.iter().all(|id| data.stage(id).is_some())))
                .then(|| Arc::new(data))
        };
        Current(load())
    });
    result.0.clone()
}
