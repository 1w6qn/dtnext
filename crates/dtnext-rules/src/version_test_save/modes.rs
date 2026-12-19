use std::collections::BTreeMap;

use dtnext_data::Package;
use dtnext_rules_core::stage::{MILESTONE_CONTAINER, STAGES_CONTAINER, STAGE_TABLE};
use dtnext_rules_core::tables::RETRO_TABLE;
use dtnext_state::{DungeonStageField, PlayerState};
use serde_json::{json, Value};

use crate::training_ground::{TrainingGroundTables, CLEARED_STATE, PARTITION};
use crate::activities::shared::stages;
use crate::{autochess, campaign, mainss, six_star, tower, RuleError};

pub(super) fn complete_modes(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    open_retro_blocks(state, package, now)?;
    complete_mainss(state, package, now)?;
    complete_training_ground(state, package, now)?;
    complete_campaigns(state, package, now)?;
    tower::seed_maxed_unlocks(state, package, now)?;
    complete_stronghold(state, package, now)?;
    seed_managed_stronghold_progress(state, package, now)?;
    seed_owned_base_operators(state, package, now)
}

fn seed_owned_base_operators(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};

    let Some(roster) = state.get(&["troop", "chars"]) else {
        return Ok(());
    };
    let existing = state.get(&["building", "chars"]);
    let missing: Vec<_> = roster.as_object().into_iter().flatten().filter_map(|(key, operator)| {
        let instance = key.parse::<i64>().ok().filter(|id| *id > 0)?;
        let char_id = operator["charId"].as_str()?;
        if existing.as_ref().is_some_and(|rows| rows.get(key).is_some())
            || package.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id).is_none()
        {
            return None;
        }
        Some((key.as_str(), instance, char_id))
    }).collect();
    if missing.is_empty() {
        return Ok(());
    }

    // 房间槽位是派驻的主记录；只给缺失记录恢复反向索引，不调整任何席位。
    let slots = state.get(&["building", "roomSlots"]);
    let mut assignments = BTreeMap::new();
    for (slot_id, slot) in slots.as_ref().and_then(Value::as_object).into_iter().flatten() {
        for (index, value) in slot["charInstIds"].as_array().into_iter().flatten().enumerate() {
            if let Some(instance) = value.as_i64().filter(|id| *id > 0) {
                assignments.entry(instance)
                    .and_modify(|seat| *seat = None)
                    .or_insert(Some((slot_id.as_str(), index as i64)));
            }
        }
    }
    for (key, instance, char_id) in missing {
        let (room, index) = assignments.get(&instance).copied().flatten().unwrap_or(("", -1));
        state.set_value(&["building", "chars", key, "charId"], json!(char_id))?;
        state.set_i64(&["building", "chars", key, "lastApAddTime"], now)?;
        state.set_i64(&["building", "chars", key, "ap"], crate::MAX_AP)?;
        state.set_value(&["building", "chars", key, "roomSlotId"], json!(room))?;
        state.set_i64(&["building", "chars", key, "index"], index)?;
        state.set_i64(&["building", "chars", key, "changeScale"], 0)?;
        state.set_i64(&["building", "chars", key, "workTime"], 0)?;
        state.set_value(&["building", "chars", key, "privateRooms"], json!([]))?;
        for kind in ["normal", "assist", "private"] {
            state.set_i64(&["building", "chars", key, "bubble", kind, "add"], -1)?;
            state.set_i64(&["building", "chars", key, "bubble", kind, "ts"], 0)?;
        }
    }
    Ok(())
}

fn complete_stronghold(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let Some(data) = autochess::AutoChessData::load(package) else {
        return Ok(());
    };
    let root = if data.is_legacy() {
        "autochessSeason"
    } else {
        "autochessPerm"
    };
    for (version, info) in data.versions.as_object().into_iter().flatten() {
        if info["startTime"].as_i64().is_none_or(|start| start > now) {
            continue;
        }
        let Some(activity) = info["activityId"].as_str() else {
            continue;
        };
        let Some(season) = data.season(activity, version) else {
            continue;
        };
        let constants = if data.is_legacy() {
            season.get("constData")
        } else {
            season.pointer("/trainingData/trainingConstData")
        };
        if let Some(id) = constants.and_then(|row| row["trainingModeId"].as_str()) {
            let path = [root, "trainingModeFin", id];
            if state.get_i64(&path).unwrap_or(0) < 1 {
                state.set_i64(&path, 1)?;
            }
        }
        if data.is_legacy() {
            continue;
        }
        for id in season["modeDataDict"]
            .as_object()
            .into_iter()
            .flat_map(|modes| modes.keys())
        {
            state.set_value(
                &[root, "seasons", activity, "mode", id, "unlock"],
                json!(true),
            )?;
        }
        for id in season["bandDataListDict"]
            .as_object()
            .into_iter()
            .flat_map(|bands| bands.keys())
        {
            let path = [root, "band", id];
            if state.get_i64(&path).unwrap_or(0) < 1 {
                state.set_i64(&path, 1)?;
            }
        }
    }
    if !data.is_legacy() {
        for (id, skin) in data.shared["skinDataDict"]
            .as_object()
            .into_iter()
            .flatten()
        {
            let path = [root, "skins", id];
            if skin["skinStartTime"]
                .as_i64()
                .is_some_and(|start| start <= now)
                && !state.contains(&path)
            {
                state.set_value(&path, json!({"unlockTs":now,"voiceLan":0}))?;
            }
        }
    }
    Ok(())
}

/// Stage an independent visible-progress baseline for already unlocked
/// Regulation strategies. Normal completion / rewards must never consume it.
pub(super) fn seed_managed_stronghold_progress(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<usize, RuleError> {
    if !crate::is_managed_maxed_sandbox(state) {
        return Ok(0);
    }
    let Some(data) = autochess::AutoChessData::load(package).filter(|data| !data.is_legacy()) else {
        return Ok(0);
    };
    let Some((activity, version)) = data.active_version(now) else {
        return Ok(0);
    };
    // Do not change any view of a resumable or actively played session.
    if state.contains(&["dnExt", "autochess", "runs", activity]) {
        return Ok(0);
    }
    let Some(season) = data.season(activity, version) else { return Ok(0) };
    let mut changed = 0;
    for id in season["bandDataListDict"].as_object().into_iter().flatten().map(|(id, _)| id) {
        if state.get_i64(&["autochessPerm", "band", id]).unwrap_or(0) < 1
            || data.shared["bandDataDict"].get(id).is_none()
        {
            continue;
        }
        let Some(target) = autochess::season::regulation_band_progress_target(id).filter(|&n| n > 0) else {
            continue;
        };
        let ordinary = ["autochessPerm", "seasons", activity, "band", id, "progress", "value"];
        if state.get_i64(&ordinary).unwrap_or(0) >= target {
            continue;
        }
        let path = ["dnExt", "versionTest", "advanced", "stronghold", &package.content_hash, activity, version, id];
        changed += usize::from(state.set_value(&path, json!({
            "kind":"managedPreviewFloor", "target":target,
        }))?);
    }
    Ok(changed)
}

fn open_retro_blocks(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let mut ids = package
        .keys(RETRO_TABLE, "RetroActList")
        .unwrap_or_default();
    ids.sort_unstable();
    for id in ids {
        let Some(row) = package.record(RETRO_TABLE, "RetroActList", &id) else {
            continue;
        };
        let kind = package.enum_name("enum__Torappu_RetroType", row.i64("Type").unwrap_or(0));
        if !matches!(kind, Some("SIDESTORY" | "BRANCHLINE"))
            || !row
                .i64("StartTime")
                .is_some_and(|start| start > 0 && start <= now)
            || mainss::is_permanent_block(package, &id)
        {
            continue;
        }
        state.set_value(&["retro", "block", &id, "locked"], Value::Bool(false))?;
        state.set_value(&["retro", "block", &id, "open"], Value::Bool(true))?;
    }
    Ok(())
}

fn complete_mainss(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    let mut groups = package
        .keys(STAGE_TABLE, MILESTONE_CONTAINER)
        .unwrap_or_default();
    groups.sort_unstable();
    for group in groups {
        let Some(stages) = package
            .record(STAGE_TABLE, MILESTONE_CONTAINER, &group)
            .and_then(|row| row.list("StageIdList"))
        else {
            continue;
        };
        for stage in (0..stages.len()).filter_map(|index| stages.str(index)) {
            if state
                .dungeon_stage(stage, DungeonStageField::State)
                .unwrap_or(0)
                < 3
                || stages::stage_not_open_yet(package, stage, now)
            {
                continue;
            }
            let Some(row) = package.record(STAGE_TABLE, STAGES_CONTAINER, stage) else {
                continue;
            };
            let rune = ["AdvancedRuneIdList2", "AdvancedRuneIdList1"]
                .into_iter()
                .find_map(|field| {
                    let runes = row.list(field)?;
                    (0..runes.len())
                        .filter_map(|index| runes.str(index))
                        .find(|id| !id.is_empty())
                });
            if let Some(rune) = rune {
                six_star::accrue_six_star_point(
                    state,
                    package,
                    stage,
                    3,
                    false,
                    &[rune.to_owned()],
                )?;
            }
        }
    }

    let mut ids = package
        .keys(STAGE_TABLE, STAGES_CONTAINER)
        .unwrap_or_default();
    ids.retain(|id| id.starts_with("spst_") && mainss::is_special_story(package, id));
    ids.sort_unstable();
    for id in ids {
        if mainss::stage_open(package, &id, now) != Some(true) {
            continue;
        }
        if let Some(key) = stages::stage_record_at(package, &id, now)
            .and_then(|row| row.list("S_extraInfo"))
            .and_then(|list| list.table(0))
            .and_then(|info| info.str("KeyItemId"))
            .filter(|key| !key.is_empty())
        {
            // 初建时发放，旧测试档保留既有行为；托管档更新不能补回已用的钥匙。
            if !state.contains(super::MANAGED_ROSTER) && state.inventory_count(key) < 1 {
                state.inventory_set(key, 1)?;
            }
        }
        if mainss::player_stage_open(state, package, &id, now) {
            mainss::record_special_story(state, package, &id, now)?;
        }
    }
    mainss::refresh(state, package, now)
}

fn complete_training_ground(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let tables = TrainingGroundTables::load(package);
    let gate = tables.unlock_stage_id();
    if !gate.is_empty()
        && state
            .dungeon_stage(gate, DungeonStageField::State)
            .unwrap_or(0)
            < 2
    {
        return Ok(());
    }
    for id in tables.stage_ids() {
        let rank = [PARTITION, "stages", id, "state"];
        if state.get_i64(&rank).unwrap_or(0) < CLEARED_STATE {
            state.set_value(&[PARTITION, "stages", id, "stageId"], json!(id))?;
            state.set_i64(&rank, CLEARED_STATE)?;
            let time = [PARTITION, "stages", id, "rts"];
            if state.get_i64(&time).unwrap_or(0) <= 0 {
                state.set_i64(&time, now)?;
            }
        }
    }
    Ok(())
}

fn complete_campaigns(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let Some(table) = package.root_record("campaign_table", "clz_Torappu_CampaignTable") else {
        return Ok(());
    };
    let mut stages = BTreeMap::new();
    // 扫荡只能由常驻或轮换纪录解锁。归档最高歼灭数与开放时间独立。
    for (schedule, field, sweep) in [
        ("CampaignTrainingStageOpenTimes", "Stages", false),
        ("CampaignRotateStageOpenTimes", "StageId", true),
        ("CampaignGroups", "ActiveCamps", true),
    ] {
        let Some(rows) = table.list(schedule) else {
            continue;
        };
        for index in 0..rows.len() {
            let Some(entry) = rows.table(index) else {
                continue;
            };
            let row = entry.table("Value").unwrap_or(entry);
            if row.i64("StartTs").unwrap_or(0) > now {
                continue;
            }
            if let Some(ids) = row.list(field) {
                for stage in (0..ids.len()).filter_map(|index| ids.str(index)) {
                    stages.insert(stage, sweep);
                }
            } else if let Some(stage) = row.str(field) {
                stages.insert(stage, sweep);
            }
        }
    }
    for (stage, sweep) in stages {
        if state
            .dungeon_stage(stage, DungeonStageField::State)
            .unwrap_or(0)
            < 3
        {
            continue;
        }
        let Ok(kills) = campaign::campaign_max_kills(package, stage) else {
            continue;
        };
        let rank = ["campaignsV2", "instances", stage, "maxKills"];
        if state.get_i64(&rank).unwrap_or(0) < kills {
            state.set_i64(&rank, kills)?;
        }
        let rewards = ["campaignsV2", "instances", stage, "rewardStatus"];
        if !state.contains(&rewards) {
            state.set_value(&rewards, json!([]))?;
        }
        let best_sweep = ["campaignsV2", "sweepMaxKills", stage];
        if sweep && state.get_i64(&best_sweep).unwrap_or(0) < kills {
            state.set_i64(&best_sweep, kills)?;
        }
    }
    campaign::refresh(state, package, now)?;
    Ok(())
}
