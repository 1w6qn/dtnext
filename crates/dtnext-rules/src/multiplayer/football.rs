//! 阵地足球锦标的对局凭证、净胜球纪录和奖杯进度。

mod content;
pub(crate) mod training;

use std::collections::BTreeSet;

use dtnext_data::Package;
use dtnext_state::{DungeonStageField, PlayerState};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::battle::{self, COMPLETE_STATE, FAIL_STATE};
use crate::ext::{ext_get, ext_remove, ext_set};
use crate::grant::{grant_rewards_with_chars, RewardBundle};
use crate::medal_progress::{self, BattleMedalStats};
use crate::battle::report::{decrypt_battle_data, login_time_of};
use crate::RuleError;

use content::{cups, rows, stage_open, Cup, TYPE};

pub const MAIN_ENTRY: &str = "main_01-10";
pub(crate) const TRAP_DOMAIN: &str = "template_trap_1football";
pub(crate) const MEDAL_TEMPLATE: &str = "Act1FootballScores";
const EXT: &str = "football";

#[derive(Serialize, Deserialize)]
struct Battle {
    id: String,
    stage: String,
    started_at: i64,
    login_time: i64,
    predefined: bool,
}

#[derive(Serialize, Deserialize)]
struct Receipt {
    battle: Battle,
    finish: Finish,
}

#[derive(Serialize, Deserialize)]
pub struct Finish {
    pub self_score: i64,
    pub enemy_score: i64,
    pub is_new_record: bool,
    pub milestone_before: i64,
    pub milestone_add: i64,
    pub unlock_stages: Vec<String>,
    pub rewards: Vec<Value>,
    pub first_rewards: Vec<Value>,
    pub medals: Vec<String>,
    pub trap_unlocks: Vec<TrapUnlock>,
}

#[derive(Serialize, Deserialize)]
pub struct TrapUnlock {
    pub domain_id: String,
    pub id: String,
    pub is_first: bool,
}

pub struct Claim {
    pub milestones: Vec<String>,
    pub items: Vec<Value>,
    pub medals: Vec<String>,
}

pub fn is_activity(package: &Package, id: &str) -> bool {
    content::is_activity(package, id)
}

pub(crate) fn stage_belongs(package: &Package, stage_id: &str) -> bool {
    stage_id
        .split_once('_')
        .is_some_and(|(id, _)| id.ends_with("football") && is_activity(package, id))
}

fn entry_open(state: &mut PlayerState) -> bool {
    state
        .get_i64(&["dungeon", "stages", MAIN_ENTRY, "state"])
        .unwrap_or(0)
        >= 2
}

fn initialize(state: &mut PlayerState, cup: &Cup<'_>) -> Result<(), RuleError> {
    let path = ["activity", TYPE, cup.id];
    if state.get(&path).is_none_or(|value| value.is_null()) {
        state.set_value(
            &path,
            json!({
                "stage": {},
                "milestone": {"point": 0, "got": []},
                "isBuffUnlocked": false,
            }),
        )?;
    }
    Ok(())
}

fn unlock_stages(
    state: &mut PlayerState,
    package: &Package,
    cup: &Cup<'_>,
    now: i64,
) -> Result<Vec<String>, RuleError> {
    let mut unlocked = Vec::new();
    if cup.playing(now) {
        for (id, _) in cup.stages() {
            let path = ["dungeon", "stages", id];
            if state.get(&path).is_none_or(|value| value.is_null())
                && stage_open(state, package, id, now)
            {
                state.seed_dungeon_stage(id)?;
                unlocked.push(id.to_owned());
            }
        }
    }
    Ok(unlocked)
}

pub fn refresh(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<Vec<String>, RuleError> {
    let mut stages = Vec::new();
    if entry_open(state) {
        for cup in cups(package).filter(|cup| cup.rewarding(now)) {
            initialize(state, &cup)?;
            stages.extend(unlock_stages(state, package, &cup, now)?);
            training::refresh(state, package, &cup)?;
        }
    }
    Ok(stages)
}

pub fn start(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    battle_id: &str,
    activity_id: &str,
    stage_id: &str,
    squad: &Value,
    assist_friend: Option<&str>,
) -> Result<(), RuleError> {
    let cup = cups(package)
        .find(|cup| cup.id == activity_id && cup.playing(now))
        .filter(|cup| cup.stage(stage_id).is_some())
        .filter(|_| entry_open(state) && stage_open(state, package, stage_id, now))
        .ok_or_else(|| RuleError::bad_request("阵地足球关卡未开放"))?;
    let predefined = package
        .record(battle::STAGE_TABLE, battle::STAGES_CONTAINER, stage_id)
        .and_then(|row| row.bool("IsPredefined"))
        .unwrap_or(false);
    if !predefined {
        validate_squad(state, &cup, squad, assist_friend)?;
    }
    let battle = Battle {
        id: battle_id.to_owned(),
        stage: stage_id.to_owned(),
        started_at: now,
        login_time: login_time_of(state),
        predefined,
    };
    initialize(state, &cup)?;
    unlock_stages(state, package, &cup, now)?;
    training::refresh(state, package, &cup)?;
    let mut stage = state.dungeon_stage_entry_with_defaults(stage_id);
    let count = stage.get(DungeonStageField::StartTimes).unwrap_or(0);
    stage.set(DungeonStageField::StartTimes, count.saturating_add(1));
    state.put_dungeon_stage_entry(stage)?;
    ext_set(state, &[EXT, activity_id, "pending"], encode(&battle)?)?;
    Ok(())
}

fn validate_squad(
    state: &mut PlayerState,
    cup: &Cup<'_>,
    squad: &Value,
    assist_friend: Option<&str>,
) -> Result<(), RuleError> {
    let slots = crate::quest::parse_slots(&squad["slots"])?;
    let mut operators = BTreeSet::new();
    for slot in slots.into_iter().flatten() {
        let instance = slot.char_inst_id;
        let character = state
            .get(&["troop", "chars", &instance.to_string(), "charId"])
            .and_then(|value| value.as_str().map(str::to_owned))
            .or_else(|| {
                rows(cup.detail.list("NpcCharDataDict"))
                    .find(|row| row.i64("Key") == Some(instance))?
                    .table("Value")?
                    .str("CharId")
                    .map(str::to_owned)
            })
            .filter(|id| instance > 0 && !id.is_empty())
            .ok_or_else(|| RuleError::bad_request("阵地足球编队干员不存在"))?;
        if !operators.insert(character) {
            return Err(RuleError::bad_request("阵地足球编队包含重复干员"));
        }
    }
    if operators.is_empty()
        || assist_friend.is_some_and(|id| id.is_empty() || operators.contains(id))
    {
        return Err(RuleError::bad_request("阵地足球编队或助战不合法"));
    }
    Ok(())
}

pub fn finish(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    data: &str,
    battle_data: &Value,
) -> Result<Finish, RuleError> {
    let pending = ext_get(state, &[EXT, activity_id, "pending"])
        .map(serde_json::from_value::<Battle>)
        .transpose()
        .map_err(json_error)?;
    let matched = pending
        .as_ref()
        .and_then(|battle| match_report(battle, data));
    let (battle, report) = match (pending, matched) {
        (Some(battle), Some(report)) => (battle, report),
        _ => {
            if let Some(mut receipt) = ext_get(state, &[EXT, activity_id, "receipt"])
                .map(serde_json::from_value::<Receipt>)
                .transpose()
                .map_err(json_error)?
                .filter(|receipt| match_report(&receipt.battle, data).is_some())
            {
                receipt.finish.medals.clear();
                receipt.finish.trap_unlocks.clear();
                return Ok(receipt.finish);
            }
            return Err(RuleError::bad_request("阵地足球战报与待结算对局不匹配"));
        }
    };
    let cup = cups(package)
        .find(|cup| cup.id == activity_id && cup.playing(battle.started_at) && cup.rewarding(now))
        .filter(|_| now >= battle.started_at)
        .ok_or_else(|| RuleError::bad_request("阵地足球结算未开放"))?;
    let stage = cup
        .stage(&battle.stage)
        .ok_or_else(|| RuleError::internal("阵地足球对局缺少关卡配置"))?;
    let (_, rank, _) = battle::report::report_fields(&report);
    let aborted = ["interrupt", "giveUp"].into_iter().any(|key| {
        report[key].as_bool() == Some(true) || integer(&report[key]).is_some_and(|flag| flag != 0)
    });
    if (!aborted && !(FAIL_STATE..=COMPLETE_STATE).contains(&rank))
        || marked_cheat(battle_data)
        || marked_cheat(&report["battleData"])
    {
        return Err(RuleError::bad_request("阵地足球战报校验失败"));
    }
    let stats = &report["battleData"]["stats"];
    let score = score_from_report(&stats["extraBattleInfo"], battle.predefined || aborted)?;
    let clear = !aborted
        && if battle.predefined {
            rank > FAIL_STATE
        } else {
            score.net() > 0
        };

    let mut entry = state.dungeon_stage_entry_with_defaults(&battle.stage);
    let score_path = ["activity", TYPE, activity_id, "stage", &battle.stage];
    let previous = state
        .get(&score_path)
        .and_then(|value| serde_json::from_value::<Score>(value).ok());
    let previous_state = entry.get(DungeonStageField::State).unwrap_or(0);
    let first =
        clear && previous_state < 2 && previous.as_ref().is_none_or(|score| score.net() <= 0);
    let new_record = !aborted
        && previous
            .as_ref()
            .is_none_or(|previous| score.net() > previous.net());
    let point_path = ["activity", TYPE, activity_id, "milestone", "point"];
    let milestone_before = state.get_i64(&point_path).unwrap_or(0).max(0);
    let cap = cup
        .milestones(now)
        .filter_map(|row| row.i64("TokenNum"))
        .max()
        .unwrap_or(0);
    let mut headroom = cap.saturating_sub(milestone_before).max(0);
    let repeat_points = if clear {
        stage.i64("CompletePoint").unwrap_or(0).clamp(0, headroom)
    } else {
        0
    };
    headroom -= repeat_points;
    let first_points = if first {
        stage
            .i64("FirstCompletePoint")
            .unwrap_or(0)
            .clamp(0, headroom)
    } else {
        0
    };
    let points_id = cup
        .points_id()
        .filter(|id| !id.is_empty())
        .ok_or_else(|| RuleError::internal("阵地足球缺少锦标积分券"))?;
    let point_reward = |count| {
        (count > 0)
            .then(|| json!({"id": points_id, "count": count, "type": "ACTIVITY_ITEM"}))
            .into_iter()
            .collect()
    };

    if new_record {
        state.set_value(&score_path, encode(&score)?)?;
    }
    let milestone_add = repeat_points + first_points;
    if milestone_add > 0 {
        state.set_i64(&point_path, milestone_before + milestone_add)?;
    }
    if clear {
        let count = entry.get(DungeonStageField::CompleteTimes).unwrap_or(0);
        entry.set(DungeonStageField::CompleteTimes, count.saturating_add(1));
    }
    let stage_state = if clear { COMPLETE_STATE } else { FAIL_STATE };
    entry.set(DungeonStageField::State, previous_state.max(stage_state));
    state.put_dungeon_stage_entry(entry)?;
    let unlock_stages = unlock_stages(state, package, &cup, now)?;
    let trap_unlocks = training::refresh(state, package, &cup)?;
    let mut medals = medal_progress::record_battle_stats(
        state,
        package,
        now,
        battle.started_at,
        &BattleMedalStats {
            stage_id: &battle.stage,
            complete_state: stage_state,
            enemy_stats: &stats["enemyStats"],
            char_stats: &stats["charStats"],
            extra_info: &stats["extraBattleInfo"],
            total_heal: integer(&stats["totalHeal"]).unwrap_or(0),
            deepsea_tech: None,
        },
    )?
    .achieved;
    if new_record {
        medals.extend(medal_progress::settle_ungrouped_activity_medals(
            state,
            package,
            now,
            activity_id,
        )?);
    }
    let receipt = Receipt {
        battle,
        finish: Finish {
            self_score: score.own,
            enemy_score: score.enemy,
            is_new_record: new_record,
            milestone_before,
            milestone_add,
            unlock_stages,
            rewards: point_reward(repeat_points),
            first_rewards: point_reward(first_points),
            medals,
            trap_unlocks,
        },
    };
    ext_set(state, &[EXT, activity_id, "receipt"], encode(&receipt)?)?;
    ext_remove(state, &[EXT, activity_id, "pending"])?;
    Ok(receipt.finish)
}

fn match_report(battle: &Battle, data: &str) -> Option<Value> {
    let report = decrypt_battle_data(data, battle.login_time).ok()?;
    let matches = report["battleId"].as_str() == Some(battle.id.as_str())
        && report
            .get("stageId")
            .is_none_or(|id| id.as_str() == Some(battle.stage.as_str()));
    matches.then_some(report)
}

#[derive(Serialize, Deserialize)]
struct Score {
    #[serde(rename = "self")]
    own: i64,
    enemy: i64,
}

impl Score {
    fn net(&self) -> i64 {
        self.own.saturating_sub(self.enemy)
    }
}

fn score_from_report(extra: &Value, predefined: bool) -> Result<Score, RuleError> {
    let read = |key, limit, optional| match extra.get(key) {
        None if optional => Some(0),
        Some(value) => integer(value).filter(|score| (0..=limit).contains(score)),
        None => None,
    };
    let goals = read(
        "football_cup_score_ally",
        i64::from(i32::MAX) - 3,
        predefined,
    )
    .zip(read(
        "football_cup_score_enemy",
        i64::from(i32::MAX) - 3,
        predefined,
    ));
    let penalties = read("football_cup_penalty_score_ally", 3, true).zip(read(
        "football_cup_penalty_score_enemy",
        3,
        true,
    ));
    goals
        .zip(penalties)
        .filter(|((own, enemy), (own_penalty, enemy_penalty))| {
            own == enemy || *own_penalty + *enemy_penalty == 0
        })
        .map(|((own, enemy), (own_penalty, enemy_penalty))| Score {
            own: own + own_penalty,
            enemy: enemy + enemy_penalty,
        })
        .ok_or_else(|| RuleError::bad_request("阵地足球战报缺少有效比分"))
}

pub(crate) fn medal_progress(
    state: &mut PlayerState,
    package: &Package,
    activity_id: &str,
    min_net: i64,
    excluded: &str,
) -> Option<i64> {
    let cup = cups(package).find(|cup| cup.id == activity_id)?;
    let scores = state.get(&["activity", TYPE, activity_id, "stage"])?;
    Some(
        cup.stages()
            .filter(|(id, _)| {
                *id != excluded
                    && scores
                        .get(*id)
                        .and_then(|value| serde_json::from_value::<Score>(value.clone()).ok())
                        .is_some_and(|score| score.net() >= min_net)
            })
            .count() as i64,
    )
}

pub fn claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    milestone_id: Option<&str>,
) -> Result<Claim, RuleError> {
    let cup = cups(package)
        .find(|cup| cup.id == activity_id && cup.rewarding(now))
        .filter(|_| entry_open(state))
        .ok_or_else(|| RuleError::bad_request("阵地足球锦标奖杯未开放"))?;
    let got_path = ["activity", TYPE, activity_id, "milestone", "got"];
    let mut got = match state.get(&got_path) {
        None | Some(Value::Null) => Vec::new(),
        Some(value) => serde_json::from_value::<Vec<String>>(value).map_err(json_error)?,
    };
    let points = state
        .get_i64(&["activity", TYPE, activity_id, "milestone", "point"])
        .unwrap_or(0);
    let mut available: Vec<_> = cup
        .milestones(now)
        .filter(|row| row.i64("TokenNum").is_some_and(|need| need <= points))
        .filter_map(|row| {
            Some((
                row.i64("OrderId")?,
                row.str("MilestoneId")?,
                row.table("Reward")?,
            ))
        })
        .filter(|(_, id, _)| milestone_id.is_none_or(|selected| selected == *id))
        .collect();
    if milestone_id.is_some() && available.is_empty() {
        return Err(RuleError::bad_request("阵地足球奖杯档位未开放或积分不足"));
    }
    available.sort_by_key(|(order, id, _)| (*order, *id));
    let mut milestones = Vec::new();
    let mut rewards = Vec::new();
    for (_, id, reward) in available {
        if !got.iter().any(|claimed| claimed == id) {
            milestones.push(id.to_owned());
            got.push(id.to_owned());
            rewards.push(RewardBundle::from_record(package, reward));
        }
    }
    let items = grant_rewards_with_chars(state, package, now, &rewards)?.reward_items;
    let medals = if milestones.is_empty() {
        Vec::new()
    } else {
        initialize(state, &cup)?;
        state.set_value(&got_path, json!(got))?;
        medal_progress::settle_ungrouped_activity_medals(state, package, now, activity_id)?
    };
    Ok(Claim {
        milestones,
        items,
        medals,
    })
}

fn integer(value: &Value) -> Option<i64> {
    value.as_i64().or_else(|| value.as_str()?.parse().ok())
}

fn marked_cheat(value: &Value) -> bool {
    value.get("isCheat").is_some_and(|flag| match flag {
        Value::Null | Value::Bool(false) => false,
        Value::String(text) => !text.is_empty() && text != "0",
        _ => flag.as_i64() != Some(0),
    })
}

fn encode(value: &impl Serialize) -> Result<Value, RuleError> {
    serde_json::to_value(value).map_err(json_error)
}

fn json_error(error: serde_json::Error) -> RuleError {
    RuleError::internal(error.to_string())
}
