//! 视相博物馆的开战凭证、得分、珐琅与兑换台。

mod content;
mod report;

use std::collections::{hash_map::DefaultHasher, BTreeSet};
use std::hash::{Hash, Hasher};

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};

use crate::ext::{ext_get, ext_get_i64, ext_remove, ext_set, ext_set_i64};
use crate::grant::grant_rewards_with_chars;
use crate::RuleError;

use content::{Activity, BadgeGoal, TYPE};
use report::BattleStats;

pub const MAIN_ENTRY: &str = "main_01-10";
const EXT: &str = "arcade";
const IN_PROGRESS: i64 = 1;
const UNLOCKED: i64 = 2;

#[derive(Deserialize, Serialize)]
struct Battle {
    id: String,
    stage_id: String,
    login_time: i64,
    started_at: i64,
}

#[derive(Deserialize, Serialize)]
struct Receipt {
    battle: Battle,
    finish: Finish,
}

#[derive(Deserialize, Serialize)]
pub struct Finish {
    pub score: i64,
    pub prev_highest_score: i64,
    pub milestone_before: i64,
    pub milestone_add: i64,
    pub is_milestone_max: bool,
    pub unlock_badges: Vec<String>,
}

pub struct Claim {
    pub milestone_list: Vec<String>,
    pub items: Vec<Value>,
}

fn entry_unlocked(state: &mut PlayerState) -> bool {
    state
        .get_i64(&["dungeon", "stages", MAIN_ENTRY, "state"])
        .unwrap_or(0)
        >= 2
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    if !entry_unlocked(state) {
        return Ok(());
    }
    for (id, _) in content::details(package) {
        if content::schedule(package, id)
            .is_some_and(|schedule| (schedule.start..=schedule.reward_end).contains(&now))
            && state
                .get(&["activity", TYPE, id])
                .is_none_or(|value| value.is_null())
        {
            initialize(state, id)?;
        }
    }
    Ok(())
}

fn initialize(state: &mut PlayerState, id: &str) -> Result<(), RuleError> {
    let path = ["activity", TYPE, id];
    if state.get(&path).is_none_or(|value| value.is_null()) {
        state.set_value(
            &path,
            json!({"milestone":{"point":0,"got":[]},"badge":{},"score":{}}),
        )?;
    }
    Ok(())
}

pub fn start(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    uid: &str,
    activity_id: &str,
    stage_id: &str,
    squad: &Value,
    assist_friend: Option<&str>,
) -> Result<String, RuleError> {
    let activity = content::load(package, activity_id)?;
    if !(activity.schedule.start..=activity.schedule.end).contains(&now) || !entry_unlocked(state) {
        return Err(RuleError::bad_request("视相博物馆关卡未开放"));
    }
    let stage = activity
        .stages
        .get(stage_id)
        .ok_or_else(|| RuleError::bad_request("未知的视相博物馆关卡"))?;
    let zone = &activity.zones[&stage.zone_id];
    if !(zone.start..=zone.end).contains(&now) {
        return Err(RuleError::bad_request("视相博物馆项目未开放"));
    }
    if let Some(previous) = zone
        .stages
        .iter()
        .take_while(|id| id.as_str() != stage_id)
        .last()
    {
        let previous_score = high_score(state, activity_id, &stage.zone_id, previous);
        if activity.stages[previous].ranks_up_to(previous_score) < activity.unlock_rank {
            return Err(RuleError::bad_request("前一关尚未达到解锁评级"));
        }
    }
    validate_squad(state, squad, assist_friend, stage.max_slots)?;

    let sequence = ext_get_i64(state, &[EXT, "sequence"])
        .unwrap_or(0)
        .checked_add(1)
        .ok_or_else(|| RuleError::internal("视相博物馆战斗序号已耗尽"))?;
    let battle = Battle {
        id: battle_id(uid, now, sequence),
        stage_id: stage_id.to_owned(),
        login_time: crate::battle::report::login_time_of(state),
        started_at: now,
    };
    initialize(state, activity_id)?;
    ext_set(state, &[EXT, activity_id, "pending"], encode(&battle)?)?;
    ext_set_i64(state, &[EXT, "sequence"], sequence)?;
    Ok(battle.id)
}

fn validate_squad(
    state: &mut PlayerState,
    squad: &Value,
    assist: Option<&str>,
    max_slots: usize,
) -> Result<(), RuleError> {
    let slots = squad
        .get("slots")
        .ok_or_else(|| RuleError::bad_request("视相博物馆编队缺少槽位"))?;
    let mut instances = BTreeSet::new();
    let mut operators = BTreeSet::new();
    for slot in crate::quest::parse_slots(slots)?.into_iter().flatten() {
        let instance = slot.char_inst_id;
        let character = state
            .get(&["troop", "chars", &instance.to_string(), "charId"])
            .and_then(|value| value.as_str().map(str::to_owned))
            .ok_or_else(|| RuleError::bad_request("视相博物馆编队包含未拥有的干员"))?;
        if instance <= 0 || !instances.insert(instance) {
            return Err(RuleError::bad_request("视相博物馆编队包含重复槽位"));
        }
        operators.insert(character);
    }
    let assist_count = if let Some(assist) = assist {
        if assist.is_empty() || operators.contains(assist) {
            return Err(RuleError::bad_request("视相博物馆助战干员无效"));
        }
        1
    } else {
        0
    };
    let count = instances.len() + assist_count;
    if count == 0 || count > max_slots {
        return Err(RuleError::bad_request("视相博物馆编队人数超出关卡限制"));
    }
    Ok(())
}

fn battle_id(uid: &str, now: i64, sequence: i64) -> String {
    let mut hash = DefaultHasher::new();
    (uid, now, sequence).hash(&mut hash);
    let suffix = hash.finish();
    let sequence = sequence as u64;
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        sequence >> 28 & 0xffff_ffff,
        (sequence >> 12) & 0xffff,
        (sequence & 0x0fff) | 0x4000,
        ((suffix >> 48) & 0x3fff) | 0x8000,
        suffix & 0xffff_ffff_ffff,
    )
}

pub fn finish(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    data: &str,
    battle_data: &Value,
) -> Result<Finish, RuleError> {
    if battle_data
        .get("isCheat")
        .and_then(Value::as_str)
        .is_some_and(|value| !value.is_empty() && value != "0")
    {
        return Err(RuleError::bad_request("视相博物馆战报校验失败"));
    }
    let pending: Option<Battle> = ext_get(state, &[EXT, activity_id, "pending"])
        .map(decode)
        .transpose()?;
    let receipt: Option<Receipt> = ext_get(state, &[EXT, activity_id, "receipt"])
        .map(decode)
        .transpose()?;
    let active_report = pending
        .as_ref()
        .and_then(|battle| match_report(battle, data));
    let (battle, report) = match (pending, active_report) {
        (Some(battle), Some(report)) => (battle, report),
        _ => {
            if let Some(receipt) = receipt {
                if match_report(&receipt.battle, data).is_some() {
                    return Ok(receipt.finish);
                }
            }
            return Err(RuleError::bad_request("视相博物馆战报与待结算对局不匹配"));
        }
    };
    let activity = content::load(package, activity_id)?;
    if now < battle.started_at || now > activity.schedule.reward_end {
        return Err(RuleError::bad_request("视相博物馆结算已结束"));
    }
    let stage = activity
        .stages
        .get(&battle.stage_id)
        .ok_or_else(|| RuleError::internal("视相博物馆对局关卡缺少配置"))?;
    let stats = BattleStats::read(&report)?;
    let score = stats.score.min(activity.score_limit);
    let score_path = [
        "activity",
        TYPE,
        activity_id,
        "score",
        &stage.zone_id,
        &battle.stage_id,
    ];
    let saved_score = state.get_i64(&score_path);
    let prev_highest_score = saved_score.unwrap_or(0);
    let milestone_before = state
        .get_i64(&["activity", TYPE, activity_id, "milestone", "point"])
        .unwrap_or(0);
    let milestone_add = stage.points_between(prev_highest_score, score).min(
        activity
            .max_points()
            .saturating_sub(milestone_before)
            .max(0),
    );
    let points = milestone_before + milestone_add;

    if saved_score.is_none_or(|previous| score > previous) {
        state.set_i64(&score_path, score)?;
    }
    if milestone_add > 0 {
        state.set_i64(
            &["activity", TYPE, activity_id, "milestone", "point"],
            points,
        )?;
    }
    let unlock_badges = settle_badges(state, activity_id, &activity, &stats)?;
    if !unlock_badges.is_empty() {
        crate::medal_progress::settle_ungrouped_activity_medals(state, package, now, activity_id)?;
    }
    let receipt = Receipt {
        battle,
        finish: Finish {
            score,
            prev_highest_score,
            milestone_before,
            milestone_add,
            is_milestone_max: points >= activity.max_points(),
            unlock_badges,
        },
    };
    ext_set(state, &[EXT, activity_id, "receipt"], encode(&receipt)?)?;
    ext_remove(state, &[EXT, activity_id, "pending"])?;
    Ok(receipt.finish)
}

fn match_report(battle: &Battle, data: &str) -> Option<Value> {
    let value = crate::battle::report::decrypt_battle_data(data, battle.login_time).ok()?;
    let same_battle = value.get("battleId").and_then(Value::as_str) == Some(&battle.id);
    let same_stage = value
        .get("stageId")
        .and_then(Value::as_str)
        .is_none_or(|id| id == battle.stage_id);
    (same_battle && same_stage).then_some(value)
}

fn high_score(state: &mut PlayerState, activity: &str, zone: &str, stage: &str) -> i64 {
    state
        .get_i64(&["activity", TYPE, activity, "score", zone, stage])
        .unwrap_or(0)
}

fn settle_badges(
    state: &mut PlayerState,
    activity_id: &str,
    activity: &Activity,
    stats: &BattleStats,
) -> Result<Vec<String>, RuleError> {
    let total = activity
        .stages
        .iter()
        .map(|(id, stage)| {
            high_score(state, activity_id, &stage.zone_id, id).clamp(0, activity.score_limit)
        })
        .sum::<i64>();
    let mut unlocked = Vec::new();
    for badge in &activity.badges {
        for tier in &badge.tiers {
            let path = ["activity", TYPE, activity_id, "badge", &tier.id];
            let previous = state.get(&path);
            if previous.as_ref().is_some_and(badge_unlocked) {
                continue;
            }
            let before = previous
                .as_ref()
                .and_then(|value| value.pointer("/missionProgress/0"))
                .and_then(Value::as_i64)
                .unwrap_or_default();
            let (progress, target) = match tier.goal {
                BadgeGoal::Token(target) => {
                    (before.saturating_add(stats.badge_events(&badge.id)), target)
                }
                BadgeGoal::TotalScore(target) => (total, target),
                BadgeGoal::FirstStage(rank) | BadgeGoal::AllStages(rank) => {
                    let zone_id = badge
                        .zone_id
                        .as_deref()
                        .ok_or_else(|| RuleError::internal("单项荣誉珐琅缺少项目"))?;
                    let zone = activity
                        .zones
                        .get(zone_id)
                        .ok_or_else(|| RuleError::internal("单项荣誉珐琅的项目不存在"))?;
                    let target = if matches!(tier.goal, BadgeGoal::FirstStage(_)) {
                        1
                    } else {
                        zone.stages.len()
                    };
                    let progress = zone
                        .stages
                        .iter()
                        .take(target)
                        .filter(|id| {
                            let score = high_score(state, activity_id, zone_id, id);
                            activity.stages[*id].ranks_up_to(score) >= rank
                        })
                        .count();
                    (progress as i64, target as i64)
                }
            };
            let progress = progress.max(before).clamp(0, target);
            let status = if progress >= target {
                unlocked.push(tier.id.clone());
                UNLOCKED
            } else {
                IN_PROGRESS
            };
            state.set_value(
                &path,
                json!({"status":status,"missionProgress":[progress,target]}),
            )?;
        }
    }
    Ok(unlocked)
}

fn badge_unlocked(value: &Value) -> bool {
    value.get("status").is_some_and(|status| {
        status.as_i64() == Some(UNLOCKED) || status.as_str() == Some("Unlocked")
    })
}

pub(crate) fn has_all_badges(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
) -> Option<bool> {
    let schedule = content::schedule(package, activity_id)?;
    if !(schedule.start..=schedule.reward_end).contains(&now) {
        return None;
    }
    let activity = content::load(package, activity_id).ok()?;
    Some(
        activity
            .badges
            .iter()
            .flat_map(|badge| &badge.tiers)
            .all(|tier| {
                state
                    .get(&["activity", TYPE, activity_id, "badge", &tier.id])
                    .is_some_and(|value| badge_unlocked(&value))
            }),
    )
}

pub fn claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    milestones: Option<&[String]>,
) -> Result<Claim, RuleError> {
    let activity = content::load(package, activity_id)?;
    if !(activity.schedule.start..=activity.schedule.reward_end).contains(&now)
        || !entry_unlocked(state)
    {
        return Err(RuleError::bad_request("博物馆兑换台未开放"));
    }
    let got_path = ["activity", TYPE, activity_id, "milestone", "got"];
    let mut got = match state.get(&got_path) {
        None | Some(Value::Null) => Vec::new(),
        Some(value) => decode::<Vec<String>>(value)?,
    };
    let points = state
        .get_i64(&["activity", TYPE, activity_id, "milestone", "point"])
        .unwrap_or(0);
    if let Some(ids) = milestones {
        for id in ids {
            if !activity
                .milestones
                .iter()
                .any(|row| row.id == *id && row.points <= points)
            {
                return Err(RuleError::bad_request("博物馆兑换台奖励不存在或积分不足"));
            }
        }
    }
    let mut milestone_list = Vec::new();
    let mut rewards = Vec::new();
    for row in activity.milestones {
        if row.points <= points
            && !got.contains(&row.id)
            && milestones.is_none_or(|ids| ids.contains(&row.id))
        {
            milestone_list.push(row.id);
            rewards.push(row.reward);
        }
    }
    let items = grant_rewards_with_chars(state, package, now, &rewards)?.reward_items;
    if !milestone_list.is_empty() {
        got.extend(milestone_list.iter().cloned());
        state.set_value(&got_path, json!(got))?;
        crate::medal_progress::settle_ungrouped_activity_medals(state, package, now, activity_id)?;
    }
    Ok(Claim {
        milestone_list,
        items,
    })
}

fn encode(value: &impl Serialize) -> Result<Value, RuleError> {
    serde_json::to_value(value).map_err(|error| RuleError::internal(error.to_string()))
}

fn decode<T: DeserializeOwned>(value: Value) -> Result<T, RuleError> {
    serde_json::from_value(value).map_err(|error| RuleError::internal(error.to_string()))
}
