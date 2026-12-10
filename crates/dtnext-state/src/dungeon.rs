//! Typed ownership of native dungeon stage rows and their scalar counters.

use anyhow::{bail, Result};
use serde_json::{Map, Value};

use crate::{slots::Val, PlayerState};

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
    // Match the native row order when creating or repairing fields.
    const FIELDS: [Self; 6] = [
        Self::PracticeTimes,
        Self::CompleteTimes,
        Self::StartTimes,
        Self::State,
        Self::HasBattleReplay,
        Self::NoCostCount,
    ];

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

    fn default_value(self, stage: &str) -> i64 {
        i64::from(self == Self::NoCostCount && stage.contains("guide"))
    }
}

/// Whole-row update. The private ordered wire map preserves unowned fields
/// and field order when a battle changes several counters in one delta.
pub struct DungeonStageEntry<'stage> {
    stage: &'stage str,
    fields: Map<String, Value>,
}

impl<'stage> DungeonStageEntry<'stage> {
    pub fn new(stage: &'stage str) -> Self {
        let mut entry = Self {
            stage,
            fields: Map::new(),
        };
        entry
            .fields
            .insert("stageId".into(), Value::String(stage.into()));
        entry.fill_defaults();
        entry
    }

    fn fill_defaults(&mut self) {
        for field in DungeonStageField::FIELDS {
            if self.get(field).is_none() {
                self.set(field, field.default_value(self.stage));
            }
        }
    }

    pub fn get(&self, field: DungeonStageField) -> Option<i64> {
        self.field_value(field)?.as_i64()
    }

    /// Read the wire value for a rule that historically coerces its number.
    pub fn field_value(&self, field: DungeonStageField) -> Option<&Value> {
        self.fields.get(field.wire())
    }

    pub fn set(&mut self, field: DungeonStageField, value: i64) {
        self.fields.insert(field.wire().into(), Value::from(value));
    }

    /// Export a row when constructing a new save snapshot.
    pub fn into_wire(self) -> Value {
        Value::Object(self.fields)
    }
}

pub(crate) fn ensure_unowned_write(path: &[&str]) -> Result<()> {
    if matches!(path, ["dungeon"] | ["dungeon", "stages", ..]) {
        bail!("dungeon stage progress requires typed commands or explicit snapshot restoration");
    }
    Ok(())
}

impl PlayerState {
    pub fn dungeon_stage(&mut self, stage: &str, field: DungeonStageField) -> Option<i64> {
        self.get_i64(&["dungeon", "stages", stage, field.wire()])
    }

    pub fn set_dungeon_stage(
        &mut self,
        stage: &str,
        field: DungeonStageField,
        value: i64,
    ) -> Result<bool> {
        self.set_leaf(
            &["dungeon", "stages", stage, field.wire()],
            Val::from_json(&Value::from(value)),
        )
    }

    /// Preserve the old scalar stageId write used by quest unlock without
    /// changing which leaves the client receives in the delta.
    pub fn set_dungeon_stage_id(&mut self, stage: &str) -> Result<bool> {
        self.set_leaf(
            &["dungeon", "stages", stage, "stageId"],
            Val::from_json(&Value::from(stage)),
        )
    }

    /// Use this when the rule historically retains missing counters in
    /// existing rows rather than filling them in before settlement.
    pub fn dungeon_stage_entry<'stage>(
        &mut self,
        stage: &'stage str,
    ) -> Result<Option<DungeonStageEntry<'stage>>> {
        match self.get(&["dungeon", "stages", stage]) {
            Some(Value::Object(fields)) => Ok(Some(DungeonStageEntry { stage, fields })),
            Some(_) => bail!("dungeon stage row must be an object"),
            None => Ok(None),
        }
    }

    /// Load a row for battle, filling the same missing/invalid numeric
    /// fields as the native default without dropping additional fields.
    pub fn dungeon_stage_entry_with_defaults<'stage>(
        &mut self,
        stage: &'stage str,
    ) -> DungeonStageEntry<'stage> {
        let Some(mut entry) = self.dungeon_stage_entry(stage).ok().flatten() else {
            return DungeonStageEntry::new(stage);
        };
        entry.fill_defaults();
        entry
    }

    pub fn put_dungeon_stage_entry(&mut self, entry: DungeonStageEntry<'_>) -> Result<bool> {
        self.set_leaf(
            &["dungeon", "stages", entry.stage],
            Val::from_json(&entry.into_wire()),
        )
    }

    pub fn seed_dungeon_stage(&mut self, stage: &str) -> Result<bool> {
        self.put_dungeon_stage_entry(DungeonStageEntry::new(stage))
    }
}
