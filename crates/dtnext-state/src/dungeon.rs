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
            self.fields.entry(field.wire()).or_insert_with(|| Value::from(field.default_value(self.stage)));
        }
    }

    pub fn get(&self, field: DungeonStageField) -> i64 {
        match self.fields.get(field.wire()) {
            Some(value) => value.as_i64().expect("validated stage counter"),
            None => field.default_value(self.stage),
        }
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
            Val::Int(value),
        )
    }

    /// 解锁任务只能下发 stageId 叶子，避免覆盖已有进度。
    pub fn set_dungeon_stage_id(&mut self, stage: &str) -> Result<bool> {
        self.set_leaf(
            &["dungeon", "stages", stage, "stageId"],
            Val::Raw(serde_json::to_vec(stage)?.into()),
        )
    }

    /// 保留已有行中缺失的计数器，避免提前填入结算默认值。
    pub fn dungeon_stage_entry<'stage>(
        &mut self,
        stage: &'stage str,
    ) -> Result<Option<DungeonStageEntry<'stage>>> {
        let Some(&idx) = self.index.get("dungeon") else { return Ok(None) };
        let tree = self.parts[idx].tree_ref()?;
        let stages = match tree.get("stages") {
            Some(Val::Obj(stages)) => stages,
            Some(_) => bail!("dungeon.stages must be an object"),
            None => return Ok(None),
        };
        let row = match stages.get(stage) {
            Some(Val::Obj(row)) => row,
            Some(_) => bail!("dungeon stage {stage} must be an object"),
            None => return Ok(None),
        };
        let fields = row.to_map();
        for field in DungeonStageField::FIELDS {
            if fields.get(field.wire()).is_some_and(|value| !value.is_i64()) {
                bail!("invalid dungeon counter {stage}.{}", field.wire());
            }
        }
        Ok(Some(DungeonStageEntry { stage, fields }))
    }

    pub fn dungeon_stage_entry_with_defaults<'stage>(
        &mut self,
        stage: &'stage str,
    ) -> Result<DungeonStageEntry<'stage>> {
        let Some(mut entry) = self.dungeon_stage_entry(stage)? else {
            return Ok(DungeonStageEntry::new(stage));
        };
        entry.fill_defaults();
        Ok(entry)
    }

    pub fn put_dungeon_stage_entry(&mut self, entry: DungeonStageEntry<'_>) -> Result<bool> {
        self.set_leaf(
            &["dungeon", "stages", entry.stage],
            Val::from_json(&entry.into_wire())?,
        )
    }

    pub fn seed_dungeon_stage(&mut self, stage: &str) -> Result<bool> {
        self.put_dungeon_stage_entry(DungeonStageEntry::new(stage))
    }
}
