use dtnext_data::Package;
use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE, STAGE_VALID_INFO_CONTAINER};
use dtnext_rules_core::tables::{ACTIVITY_TABLE, RETRO_STAGE_LIST, RETRO_TABLE};
use dtnext_state::{DungeonStageEntry, DungeonStageField, PlayerState};
use serde_json::{json, Value};

use dtnext_rules_core::stage::COMPLETE_STATE;
use crate::{performance_story, story_review, RuleError};

pub(super) fn complete_stages(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    fill_stage_access(state, package, now, true)
}

pub(super) fn seed_stage_access(
    state: &mut PlayerState, package: &Package, now: i64,
) -> Result<(), RuleError> {
    fill_stage_access(state, package, now, false)
}

fn fill_stage_access(
    state: &mut PlayerState, package: &Package, now: i64, with_history: bool,
) -> Result<(), RuleError> {
    let main_stages = package
        .keys(STAGE_TABLE, STAGES_CONTAINER)
        .ok_or_else(|| RuleError::internal("测试账号缺少关卡表索引"))?;
    let mut latest_main = None;
    for (table, container, ids) in [
        (STAGE_TABLE, STAGES_CONTAINER, main_stages),
        (
            "retro_table",
            "StageList",
            package.keys(RETRO_TABLE, RETRO_STAGE_LIST).unwrap_or_default(),
        ),
    ] {
        for id in ids {
            let Some(stage) = package.record(table, container, &id) else {
                continue;
            };
            if stage.str("StageId") != Some(id.as_str())
                || package
                    .record(table, STAGE_VALID_INFO_CONTAINER, &id)
                    .and_then(|window| window.i64("StartTs"))
                    .is_some_and(|start| start > now)
            {
                continue;
            }
            let progress = stage.i64("SlProgress").unwrap_or(0);
            if table == STAGE_TABLE && progress > 0 {
                let candidate = (progress, id.clone());
                if latest_main
                    .as_ref()
                    .is_none_or(|latest| &candidate > latest)
                {
                    latest_main = Some(candidate);
                }
            }

            if state
                .dungeon_stage(&id, DungeonStageField::State)
                .unwrap_or(0)
                >= COMPLETE_STATE
            {
                continue;
            }
            let mut entry = state
                .dungeon_stage_entry(&id)?
                .unwrap_or_else(|| DungeonStageEntry::new(&id));
            entry.set(DungeonStageField::State, COMPLETE_STATE);
            if with_history && stage.bool("IsStoryOnly") != Some(true) {
                for field in [
                    DungeonStageField::CompleteTimes,
                    DungeonStageField::StartTimes,
                ] {
                    entry.set(field, entry.get(field).unwrap_or(0).max(1));
                }
            }
            entry.set(DungeonStageField::NoCostCount, 0);
            state.put_dungeon_stage_entry(entry)?;
        }
    }

    if let Some((progress, id)) = latest_main {
        let path = ["status", "mainStageProgress"];
        let current = state.get(&path);
        let current_progress = current
            .as_ref()
            .and_then(Value::as_str)
            .and_then(|current| package.record(STAGE_TABLE, STAGES_CONTAINER, current))
            .and_then(|stage| stage.i64("SlProgress"));
        if current_progress.is_none_or(|current| current < progress) {
            state.set_value(&path, Value::String(id))?;
        }
    }

    if !with_history {
        return Ok(());
    }

    for id in package
        .keys(ACTIVITY_TABLE, "HiddenStageData")
        .unwrap_or_default()
    {
        if state
            .dungeon_stage(&id, DungeonStageField::State)
            .unwrap_or(0)
            < COMPLETE_STATE
        {
            continue;
        }
        let Some(missions) = package
            .record(ACTIVITY_TABLE, "HiddenStageData", &id)
            .and_then(|definition| definition.list("Missions"))
        else {
            continue;
        };
        let path = ["dungeon", "hideStages", &id];
        let mut hidden = state.get(&path).unwrap_or_else(|| json!({}));
        if hidden["unlock"].as_i64().unwrap_or(0) > 0 {
            continue;
        }
        let mut completed = hidden["missions"].as_array().cloned().unwrap_or_default();
        completed.resize_with(completed.len().max(missions.len()), || json!({}));
        for mission in &mut completed[..missions.len()] {
            let target = mission["target"].as_i64().unwrap_or(1).max(1);
            let value = mission["value"].as_i64().unwrap_or(0).max(target);
            if !mission.is_object() {
                *mission = json!({});
            }
            mission["target"] = json!(target);
            mission["value"] = json!(value);
        }
        if !hidden.is_object() {
            hidden = json!({});
        }
        hidden["missions"] = Value::Array(completed);
        hidden["unlock"] = json!(1);
        state.set_value(&path, hidden)?;
    }
    Ok(())
}

pub(super) fn complete_stories(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    story_review::complete_test_stories(state, package, now)?;
    for id in performance_story::performance_story_ids(Some(package)) {
        if !state.contains(&["performanceStory", "unlock", &id]) {
            performance_story::replay_start_story(state, &id)?;
        }
    }
    Ok(())
}
