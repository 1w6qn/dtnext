use dtnext_rules_core::prelude::*;
use dtnext_rules_core::stage::{
    mainline_open_time, COMPLETE_STATE, STAGE_TABLE, STAGE_VALID_INFO_CONTAINER, STAGES_CONTAINER,
};
use dtnext_rules_core::tables::{RETRO_STAGE_LIST, RETRO_TABLE};
use dtnext_state::{DungeonStageEntry, DungeonStageField};
use std::collections::BTreeSet;

pub(super) fn seed_stage_access(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> RuleResult {
    let main_stages = package
        .keys(STAGE_TABLE, STAGES_CONTAINER)
        .or_internal("测试账号缺少关卡表索引")?;
    let mut latest_main = None;
    let mut stages = BTreeSet::new();
    for (table, container, ids) in [
        (STAGE_TABLE, STAGES_CONTAINER, main_stages),
        (
            RETRO_TABLE,
            RETRO_STAGE_LIST,
            package
                .keys(RETRO_TABLE, RETRO_STAGE_LIST)
                .unwrap_or_default(),
        ),
    ] {
        for id in ids {
            let Some(stage) = package.record(table, container, &id) else {
                continue;
            };
            if stage.str("StageId") != Some(id.as_str())
                || mainline_open_time(package, stage).is_some_and(|start| start > now)
                || package
                    .record(table, STAGE_VALID_INFO_CONTAINER, &id)
                    .is_some_and(|window| window.i64("StartTs").is_none_or(|start| start > now))
            {
                continue;
            }
            let progress = stage.require_i64("SlProgress")?;
            if table == STAGE_TABLE && progress > 0 {
                let candidate = (progress, id.clone());
                if latest_main
                    .as_ref()
                    .is_none_or(|latest| &candidate > latest)
                {
                    latest_main = Some(candidate);
                }
            }
            stages.insert(id);
        }
    }

    // 首次行动前剧情可要求本关（或对应难度关）尚未通关，行动后剧情则要求已通关。
    let scenes = super::story_completion::BattleScenes::released(package, &stages, now);
    scenes.before(state, package, now)?;
    for id in stages {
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
        state.put_dungeon_stage_entry(entry)?;
    }
    scenes.after(state, package, now)?;

    if let Some((progress, id)) = latest_main {
        let path = ["status", "mainStageProgress"];
        let current = state.get(&path);
        let current_progress = current
            .as_ref()
            .and_then(Value::as_str)
            .and_then(|current| package.stage(current))
            .and_then(|stage| stage.i64("SlProgress"));
        if current_progress.is_none_or(|current| current < progress) {
            state.set_value(&path, Value::String(id))?;
        }
    }
    Ok(())
}
