use std::sync::Arc;

use dtnext_rules_core::prelude::*;

use super::{v1, v2};
use crate::ConfigBlobs;

#[derive(Debug, Clone, Default)]
pub struct CrisisTables {
    pub v1: Option<Value>,
    pub v2: Option<Value>,
    pub v1_season: String,
    pub v2_season: String,
    pub v2_schedule: v2::Schedule,
    pub(super) v1_rules: v1::Rules,
    pub(super) v1_level_three_cost: Option<i64>,
    pub(super) v2_professions: Arc<v2::ProfessionMasks>,
    pub(super) v2_history: v2::History,
}

impl CrisisTables {
    pub fn from_source(
        v1_src: &ConfigBlobs,
        v2_src: &ConfigBlobs,
        v1_season: &str,
        v2_season: &str,
    ) -> Self {
        let (v1, v1_rules) = load_v1(v1_src, v1_season).unwrap_or_else(|error| {
            tracing::error!(%error, season = v1_season, "invalid crisis V1 catalog");
            Default::default()
        });
        let (v2, v2_schedule) = load_v2(v2_src, v2_season).unwrap_or_else(|error| {
            tracing::error!(%error, season = v2_season, "invalid crisis V2 schedule");
            Default::default()
        });
        let v2_history = v2::History::load(v2_src, v2_season, v2.as_ref());
        Self {
            v1,
            v2,
            v1_season: v1_season.to_owned(),
            v2_season: v2_season.to_owned(),
            v1_rules,
            v2_schedule,
            v2_history,
            ..Self::default()
        }
    }

    pub fn with_v2_start(mut self, start: Option<i64>) -> Self {
        if let Some(start) = start {
            if let Err(error) = self.v2_schedule.reschedule(start) {
                tracing::error!(%error, "invalid crisis V2 start time");
                self.v2 = None;
                self.v2_schedule = v2::Schedule::default();
            }
        }
        self
    }

    pub fn with_package(mut self, package: Option<&Package>) -> Self {
        self.v2_professions = package.map(v2::ProfessionMasks::load).unwrap_or_default();
        self.v1_level_three_cost = package
            .and_then(|package| package.root("crisis_table"))
            .and_then(|record| record.i64("UnlockCoinLv3"))
            .filter(|cost| (0..=i64::from(i32::MAX)).contains(cost));
        self
    }

    pub fn v1_data(&self) -> Option<&Value> {
        self.v1.as_ref()?.get("data")
    }

    pub fn v2_info(&self) -> Option<&Value> {
        self.v2.as_ref()?.get("info")
    }

    pub fn v1_season_id(&self) -> String {
        self.v1_data()
            .map_or("", |data| data["seasonInfo"][0]["seasonId"].str_or_empty())
            .to_owned()
    }

    pub fn v2_season_id(&self) -> String {
        self.v2_info()
            .map_or("", |info| info["seasonId"].str_or_empty())
            .to_owned()
    }
}

fn load_v1(src: &ConfigBlobs, season: &str) -> anyhow::Result<(Option<Value>, v1::Rules)> {
    let Some(mut doc) = read_season(src, season) else {
        return Ok(Default::default());
    };
    if doc["data"]["seasonInfo"].get(0).is_some() {
        if let Some(bytes) = src.get("training.json") {
            let training = dtnext_json::from_slice(bytes)?;
            v1::Rules::attach_training(&mut doc, &training)?;
        }
    }
    let rules = v1::Rules::load(&mut doc)?;
    Ok((Some(doc), rules))
}

fn load_v2(src: &ConfigBlobs, season: &str) -> anyhow::Result<(Option<Value>, v2::Schedule)> {
    let Some(doc) = read_season(src, season) else {
        return Ok(Default::default());
    };
    let schedule = v2::Schedule::load(&doc)?;
    Ok((Some(doc), schedule))
}

pub(super) fn read_season(src: &ConfigBlobs, season: &str) -> Option<Value> {
    let bytes = src.get(&format!("{season}.json"))?;
    dtnext_json::from_slice(bytes).ok()
}
