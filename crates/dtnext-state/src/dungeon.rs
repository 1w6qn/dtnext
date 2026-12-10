//! Typed writes for scalar mainline stage progress; native keys remain unchanged.

use anyhow::Result;
use serde_json::Value;

use crate::{PlayerState, slots::Val};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DungeonStageField {
    State,
    StartTimes,
    PracticeTimes,
    CompleteTimes,
    HasBattleReplay,
    NoCostCount,
}

impl DungeonStageField {
    const fn wire(self) -> &'static str {
        match self {
            Self::State => "state",
            Self::StartTimes => "startTimes",
            Self::PracticeTimes => "practiceTimes",
            Self::CompleteTimes => "completeTimes",
            Self::HasBattleReplay => "hasBattleReplay",
            Self::NoCostCount => "noCostCnt",
        }
    }
}

impl PlayerState {
    pub fn set_dungeon_stage(
        &mut self, stage: &str, field: DungeonStageField, value: i64,
    ) -> Result<bool> {
        self.set_leaf(&["dungeon", "stages", stage, field.wire()], Val::from_json(&Value::from(value)))
    }
}
