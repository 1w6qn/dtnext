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

    /// 解锁任务只能下发 stageId 叶子，避免覆盖已有进度。
    pub fn set_dungeon_stage_id(&mut self, stage: &str) -> Result<bool> {
        self.set_leaf(
            &["dungeon", "stages", stage, "stageId"],
            Val::from_json(&Value::from(stage)),
        )
    }

    /// 保留已有行中缺失的计数器，避免提前填入结算默认值。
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

    /// 只修复缺失或非法的数值，保留额外字段。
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
