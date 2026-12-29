use std::collections::BTreeMap;
use std::sync::Arc;

use dtnext_data::Package;
use dtnext_rules_core::activity::{stage_cleared, tables::verified_basic, window::validated_times};
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};

use super::{Floor, ID};

pub(crate) const FAMILY: &str = "MULTIPLAY";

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
    package
        .cached_projection(|| {
            let (start, end, reward_end) = validated_times(verified_basic(package, ID, FAMILY)?)?;
            let data: Catalog = serde_json::from_str(include_str!(
                "../../../../../data/multiplay/act17d1.json"
            ))
            .expect("invalid act17d1 catalog");
            // 国服原表的 StartTime 早于实际开战日，按 2021 年 3 月 9 日的活动公告开放。
            (start <= data.battle_start && end == data.end && reward_end == data.reward_end)
                .then(|| Arc::new(data))
        })
        .as_ref()
        .clone()
}
