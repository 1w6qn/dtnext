use std::collections::BTreeMap;

use dtnext_data::Package;
use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE};
use dtnext_rules_core::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE};
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::activity_checkin::year5;
use super::{fifth_anniv_archive, fifth_anniv_explore};
use crate::{GrantedItem, RuleError};

pub(crate) const EG6: &str = "spst_14-01";
const EG6_PATH: &[&str] = &["dungeon", "cowLevel", EG6];

pub enum Command {
    Archive { topic_id: String, claim: ArchiveClaim },
    Explore(ExploreCommand),
}

pub enum ArchiveClaim {
    Entry,
    Node(String),
}

pub enum ExploreCommand {
    ClaimMission(String),
    ClaimMissions(Vec<String>),
    SelectGroup { group_id: String, heritage: bool },
    SelectEvent { index: usize },
    SelectTarget { index: usize },
    ConfirmPassTarget,
    Settle,
    GiveUp,
}

pub enum Outcome {
    ArchiveEntered(Vec<Value>),
    ArchiveNodeClaimed(Vec<GrantedItem>),
    MissionClaimed(Vec<GrantedItem>),
    MissionsClaimed(Vec<GrantedItem>),
    GroupSelected,
    EventSelected {
        success: bool,
        abilities_delta: BTreeMap<String, i64>,
        choice_id: String,
    },
    TargetSelected,
    TargetPassed,
    Settled,
    GaveUp,
}

pub fn needs_refresh(state: &mut PlayerState, package: &Package, now: i64) -> bool {
    year5::chapter_ready(state, package, now)
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    if needs_refresh(state, package, now) {
        refresh_hidden_story(state, package, now, None)?;
        fifth_anniv_explore::refresh(state, package, now)?;
        fifth_anniv_archive::refresh(state, package, now)?;
    }
    Ok(())
}

pub fn handle(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    command: &Command,
    seed: u64,
) -> Result<Outcome, RuleError> {
    let chapter_ready = needs_refresh(state, package, now);
    if !chapter_ready && !late_claim(state, package, now, command) {
        return Err(RuleError::bad_request("慈悲灯塔尚未开放"));
    }
    match command {
        Command::Archive { topic_id, claim } => {
            fifth_anniv_archive::handle(state, package, now, topic_id, claim)
        }
        Command::Explore(command) => {
            let outcome =
                fifth_anniv_explore::handle(state, package, now, command, chapter_ready, seed)?;
            fifth_anniv_archive::refresh(state, package, now)?;
            Ok(outcome)
        }
    }
}

fn late_claim(state: &mut PlayerState, package: &Package, now: i64, command: &Command) -> bool {
    matches!(
        command,
        Command::Archive { .. }
            | Command::Explore(ExploreCommand::ClaimMission(_) | ExploreCommand::ClaimMissions(_))
    ) && package
        .record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, year5::ID)
        .is_some_and(|row| {
            row.i64("EndTime").is_some_and(|end| now > end)
                && row.i64("RewardEndTime").is_some_and(|end| now <= end)
        })
        && state
            .get_i64(&["dungeon", "stages", year5::LIMITED_ENTRY, "state"])
            .is_some_and(|rank| rank >= 2)
}

pub(crate) fn on_battle_clear(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
    rank: i64,
    squad: &Value,
) -> Result<bool, RuleError> {
    let before = state.version();
    refresh_hidden_story(state, package, now, Some((stage_id, rank, squad)))?;
    if needs_refresh(state, package, now) {
        fifth_anniv_explore::refresh(state, package, now)?;
        fifth_anniv_archive::refresh(state, package, now)?;
    }
    Ok(state.version() != before)
}

pub(crate) fn hidden_story_open(state: &mut PlayerState) -> bool {
    state
        .get_i64(&["dungeon", "cowLevel", EG6, "rts"])
        .is_some_and(|ts| ts > 0)
        || state
            .get_i64(&["dungeon", "stages", EG6, "state"])
            .is_some_and(|rank| rank >= 2)
}

fn base_char_id(id: &str) -> &str {
    match id {
        "char_1001_amiya2" | "char_1037_amiya3" => "char_002_amiya",
        _ => id,
    }
}

fn refresh_hidden_story(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    battle: Option<(&str, i64, &Value)>,
) -> Result<(), RuleError> {
    let Some(conditions) = package
        .record(STAGE_TABLE, STAGES_CONTAINER, EG6)
        .and_then(|row| row.list("S_extraCondition"))
        .filter(|list| !list.is_empty())
    else {
        return Ok(());
    };
    let mut progress = match state.get(EG6_PATH) {
        Some(Value::Object(progress)) => progress,
        _ if battle.is_none()
            && !state.contains(&["dungeon", "stages", "st_14-01"])
            && !state.contains(&["dungeon", "stages", "st_14-03"]) =>
        {
            return Ok(())
        }
        _ => Map::new(),
    };
    let stored = progress.get("val").and_then(Value::as_array);
    let mut values = vec![Value::Null; conditions.len()];
    let mut ready = true;
    let mut own_chars = None;
    for offset in 0..conditions.len() {
        let row = conditions
            .table(offset)
            .ok_or_else(|| RuleError::internal("慈悲遗愿的解锁配置无效"))?;
        let index = row.i64("Index").unwrap_or(0) as usize;
        let slot = values
            .get_mut(index)
            .filter(|slot| slot.is_null())
            .ok_or_else(|| RuleError::internal("慈悲遗愿的解锁条件编号无效"))?;
        let prev = stored.and_then(|values| values.get(index));
        let args = row
            .list("UnlockParam")
            .ok_or_else(|| RuleError::internal("慈悲遗愿的解锁条件参数缺失"))?;
        match row.str("Template") {
            Some("PassStageWithChar") => {
                let rank = args.str(0).and_then(|rank| rank.parse::<i64>().ok());
                let stages = args.str(1);
                let character = args.str(2);
                let (Some(rank), Some(stages), Some(character)) = (rank, stages, character) else {
                    return Err(RuleError::internal("慈悲遗愿的编队通关条件无效"));
                };
                let complete = prev.and_then(Value::as_bool) == Some(true)
                    || battle.is_some_and(|(id, actual_rank, squad)| {
                        actual_rank >= rank
                            && stages.split(',').any(|stage| stage == id)
                            && own_chars
                                .get_or_insert_with(|| {
                                    crate::battle::squad_char_stats(state, squad)
                                })
                                .iter()
                                .any(|(own, _, _)| base_char_id(own) == character)
                    });
                *slot = json!(complete);
                ready &= complete;
            }
            Some("ReadStorySome") => {
                let stage = args.str(0).filter(|id| !id.is_empty());
                let target = args
                    .str(1)
                    .and_then(|value| value.parse::<i64>().ok())
                    .filter(|value| *value == 1);
                let (Some(stage), Some(target)) = (stage, target) else {
                    return Err(RuleError::internal("慈悲遗愿的剧情条件无效"));
                };
                let read = i64::from(
                    state
                        .get_i64(&["dungeon", "stages", stage, "state"])
                        .is_some_and(|rank| rank >= 2)
                        || prev.and_then(|pair| pair.get(0)).and_then(Value::as_i64) == Some(1),
                );
                *slot = json!([read, target]);
                ready &= read >= target;
            }
            _ => return Err(RuleError::internal("慈悲遗愿的解锁条件模板无效")),
        }
    }
    progress.insert("id".into(), json!(EG6));
    progress.insert("type".into(), json!("STAGE"));
    progress.insert("val".into(), Value::Array(values));
    let stage_path = ["dungeon", "stages", EG6];
    let watched = state
        .get_i64(&["dungeon", "stages", EG6, "state"])
        .is_some_and(|rank| rank >= 2);
    let unlocked = progress.get("fts").and_then(Value::as_i64).unwrap_or(-1);
    if (ready || watched) && unlocked <= 0 {
        progress.insert("fts".into(), json!(now));
    } else {
        progress.entry("fts").or_insert(json!(-1));
    }
    progress.entry("rts").or_insert(json!(-1));
    state.set_value(EG6_PATH, Value::Object(progress))?;
    if (ready || unlocked > 0) && !state.contains(&stage_path) {
        state.seed_dungeon_stage(EG6)?;
    }
    Ok(())
}
