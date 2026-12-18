use std::collections::BTreeSet;

use dtnext_data::Package;
use dtnext_rules_core::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE};
use dtnext_rules_core::reward::{merge_items, RewardBundle};
use dtnext_rules_core::mission::{
    activity_missions, write_mission_node, MISSION_STATE_ACTIVE, MISSION_STATE_CLAIMED, MissionDef,
};
use dtnext_state::PlayerState;
use serde_json::{Value, json};

use super::{AutoChessData, season::state_path};
use crate::grant::grant_rewards_with_chars;
use dtnext_rules_core::mission::complete_rewardless_activity_group;
use crate::mission::{ActivityClaim, MissionOutcome};
use crate::{GrantedItem, RuleError};

const SHARED: &str = "autochessSeason";
const BUCKET: &str = "ACTIVITY";
const DAILY_REWARD: i64 = 300;
// 2025-11-18 18:00（UTC+8）闪断调整了盟约上半的独立模拟倍率。
const ACT1_SINGLE_FACTOR_UPDATE: i64 = 1_763_460_000;

pub(super) struct LegacyOutcome<'a> {
    pub mode_id: &'a str,
    pub band_id: &'a str,
    pub pass_round: u8,
    pub cleared: bool,
    pub eligible: bool,
    pub cooperative: bool,
    pub hidden_boss_defeated: bool,
    pub active_bonds: &'a [(&'a str, i64)],
    pub deployed_bonds: &'a [&'a str],
    pub specialist_acquisitions: Option<i64>,
}

#[derive(Default)]
pub(super) struct LegacyProgress {
    pub trophy: i64,
    pub trophy_gain: i64,
    pub normal_milestone: i64,
    pub daily_milestone: i64,
    pub daily_process_add: i64,
}

enum BandUnlock {
    Round(&'static str, i64),
    Clear(Option<&'static str>, i64),
    MultiClear,
    Deployed(&'static str),
    Bond(&'static str),
    Specialist,
}

impl BandUnlock {
    fn target(&self) -> i64 {
        match self {
            Self::Round(_, target) | Self::Clear(_, target) => *target,
            Self::MultiClear => 3,
            Self::Deployed(_) | Self::Specialist => 6,
            Self::Bond(_) => 200,
        }
    }

    fn advance(&self, current: i64, difficulty: &str, facts: &LegacyOutcome<'_>) -> i64 {
        match self {
            Self::Round(mode, _) if difficulty == *mode => current.max(facts.pass_round.into()),
            Self::Clear(mode, _) if facts.cleared && mode.is_none_or(|mode| mode == difficulty) => {
                current + 1
            }
            Self::MultiClear if facts.cleared && facts.cooperative => current + 1,
            Self::Deployed(bond) if facts.cleared => {
                current.max(facts.deployed_bonds.iter().filter(|id| *id == bond).count() as i64)
            }
            Self::Bond(bond) => {
                current
                    + facts
                        .active_bonds
                        .iter()
                        .find_map(|(id, layer)| (id == bond).then_some(*layer))
                        .unwrap_or(0)
            }
            Self::Specialist if facts.cleared => {
                current.max(facts.specialist_acquisitions.unwrap_or(0))
            }
            _ => current,
        }
    }
}

// 历史共享策略表只提供解锁文案，具体条件按两期盟约规则执行。
fn band_unlock(id: &str) -> Option<BandUnlock> {
    use BandUnlock::*;
    Some(match id {
        "band_orchid" | "band_yu" => Round("FUNNY", 9),
        "band_justin" => Clear(Some("FUNNY"), 1),
        "band_ermengard" => Round("NORMAL", 9),
        "band_kirara" => Round("NORMAL", 13),
        "band_lmlee" => Clear(None, 2),
        "band_humus" | "band_quintus" | "band_fang" | "band_amedic" => Clear(None, 3),
        "band_mberry" => Clear(None, 4),
        "band_doberm" | "band_malkie" | "band_qalaisa" | "band_damaztic" | "band_dusk"
        | "band_ducklord" | "band_jesica" | "band_mlyss" => Clear(None, 1),
        "band_zumama" => MultiClear,
        "band_pepe" | "band_narant" => Deployed("sargonShip"),
        "band_harold" => Deployed("victoriaShip"),
        "band_sciurus" => Deployed("kjeragShip"),
        "band_mlynar" => Deployed("kazimierzShip"),
        "band_chiave" => Deployed("siracusaShip"),
        "band_paganini" => Bond("lateranoShip"),
        "band_clementia" => Bond("egirShip"),
        "band_emperor" => Specialist,
        _ => return None,
    })
}

fn defaults(state: &mut PlayerState, path: &[&str], value: Value) -> Result<(), RuleError> {
    if !state.contains(path) {
        state.set_value(path, value)?;
    }
    Ok(())
}

pub(super) fn refresh(
    state: &mut PlayerState,
    season: &Value,
    activity: &str,
    now: i64,
) -> Result<(), RuleError> {
    defaults(state, &["invite", "ACTIVITY", activity], json!({
        "closeAccept":false, "newInvite":false, "inviteList":[],
    }))?;
    for (field, value) in [
        ("chessSquad", json!({})),
        ("protectTs", json!(0)),
        ("trophyNum", json!(0)),
        ("globalBan", json!(false)),
    ] {
        defaults(state, &state_path(activity, &[field]), value)?;
    }
    for (parent, field, value) in [
        ("milestone", "point", json!(0)),
        ("milestone", "got", json!([])),
        ("match", "bannedUntilTs", json!(0)),
        ("scene", "lastMate", json!([])),
        ("dailyMission", "process", json!(0)),
        ("dailyMission", "state", json!(0)),
    ] {
        defaults(state, &state_path(activity, &[parent, field]), value)?;
    }
    defaults(state, &[SHARED, "trainingModeFin"], json!({}))?;
    defaults(state, &[SHARED, "band"], json!({}))?;

    let day = crate::reset::latest_game_day_start(now);
    let daily_day = ["dnExt", SHARED, activity, "dailyDay"];
    let saved_day = state.get_i64(&daily_day);
    if saved_day.is_none_or(|saved| saved < day) {
        if saved_day.is_some() {
            state.set_value(
                &state_path(activity, &["dailyMission"]),
                json!({"process": 0, "state": 0}),
            )?;
        }
        state.set_i64(&daily_day, day)?;
    }
    refresh_modes(state, season, activity)?;
    refresh_bands(state, season, activity, now)
}

fn refresh_modes(state: &mut PlayerState, season: &Value, activity: &str) -> Result<(), RuleError> {
    let rows = season["modeDataDict"]
        .as_object()
        .ok_or_else(|| RuleError::internal("卫戍协议缺少历史模式配置"))?;
    let training_id = season["constData"]["trainingModeId"]
        .as_str()
        .ok_or_else(|| RuleError::internal("卫戍协议缺少历史教程配置"))?;
    let training_cleared = state
        .get_i64(&[SHARED, "trainingModeFin", training_id])
        .unwrap_or(0)
        > 0;
    if training_cleared {
        let path = state_path(activity, &["mode", training_id, "completeCnt"]);
        if state.get_i64(&path).unwrap_or(0) == 0 {
            state.set_i64(&path, 1)?;
        }
    }
    let saved = state
        .get(&state_path(activity, &["mode"]))
        .unwrap_or_default();
    for (id, row) in rows {
        let current = &saved[id];
        let prerequisite = row["preposedMode"].as_str().filter(|mode| !mode.is_empty());
        let required = match (activity, row["modeDifficulty"].as_str()) {
            ("act1autochess", Some("HARD")) => 3,
            ("act2autochess", Some("ABYSS")) => 2,
            _ => 1,
        };
        let unlocked = current["unlock"] == true
            || prerequisite.is_none_or(|modes| {
                modes
                    .split(';')
                    .map(|mode| {
                        saved[mode]["completeCnt"]
                            .as_i64()
                            .unwrap_or(0)
                            .clamp(0, required)
                    })
                    .sum::<i64>()
                    >= required
            });
        let path = state_path(activity, &["mode", id, "unlock"]);
        state.set_value(&path, json!(unlocked))?;
        if unlocked && current["unlock"] != true && prerequisite.is_some() {
            crate::system_push::enqueue(state, "autoChessSeasonUnlockMode",
                json!({"actId":activity,"modeId":id}))?;
        }
        defaults(
            state,
            &state_path(activity, &["mode", id, "completeCnt"]),
            json!(0),
        )?;
    }
    Ok(())
}

fn refresh_bands(
    state: &mut PlayerState,
    season: &Value,
    activity: &str,
    now: i64,
) -> Result<(), RuleError> {
    let rows = season["bandDataListDict"]
        .as_object()
        .ok_or_else(|| RuleError::internal("卫戍协议缺少历史策略配置"))?;
    for (id, row) in rows {
        if row["updateTime"].as_i64().is_some_and(|start| now < start) {
            continue;
        }
        let unlock = band_unlock(id);
        let target = unlock.as_ref().map_or(0, BandUnlock::target);
        let path = state_path(activity, &["band", id]);
        let saved = state.get(&path);
        let inherited = if activity == "act2autochess" && saved.is_none() {
            state.get(&state_path("act1autochess", &["band", id]))
        } else {
            None
        };
        let current = saved.as_ref().or(inherited.as_ref());
        let amount = current
            .and_then(|row| row["progress"]["value"].as_i64())
            .unwrap_or(0);
        let unlocked =
            unlock.is_none() || current.is_some_and(|row| row["state"] == 1) || amount >= target;
        let pass_count = current
            .and_then(|row| row["passCnt"].as_i64())
            .unwrap_or(0)
            .max(state.get_i64(&[SHARED, "band", id]).unwrap_or(0));
        let mut value = current
            .cloned()
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        value["state"] = json!(i64::from(unlocked));
        value["progress"] = json!({"value": amount, "target": target});
        value["passCnt"] = json!(pass_count);
        state.set_value(&path, value)?;
    }
    Ok(())
}

pub(super) fn settle(
    state: &mut PlayerState,
    package: &Package,
    season: &Value,
    activity: &str,
    now: i64,
    facts: &LegacyOutcome<'_>,
) -> Result<LegacyProgress, RuleError> {
    refresh(state, season, activity, now)?;
    let trophy_path = state_path(activity, &["trophyNum"]);
    let trophy = state.get_i64(&trophy_path).unwrap_or(0);
    let mut result = LegacyProgress {
        trophy,
        ..LegacyProgress::default()
    };
    if !facts.eligible {
        return Ok(result);
    }
    let mode = &season["modeDataDict"][facts.mode_id];
    let difficulty = mode["modeDifficulty"]
        .as_str()
        .ok_or_else(|| RuleError::internal("无效的卫戍协议历史模式难度"))?;
    if difficulty == "TRAINING" {
        return Ok(result);
    }
    let (normal, daily) = score(season, mode, activity, now, facts)?;
    if facts.cleared {
        add_counter(
            state,
            &state_path(activity, &["mode", facts.mode_id, "completeCnt"]),
            1,
        )?;
        refresh_modes(state, season, activity)?;
    }
    update_bands(state, season, activity, difficulty, facts)?;

    let (daily_add, bonus) = advance_daily(state, season, activity, now, daily)?;
    let milestone = state_path(activity, &["milestone", "point"]);
    result.normal_milestone = add_counter(state, &milestone, normal)?;
    result.daily_milestone = add_counter(state, &milestone, bonus)?;
    result.daily_process_add = daily_add;
    if facts.cooperative {
        let score = trophy_score(difficulty, facts.pass_round, facts.hidden_boss_defeated);
        result.trophy_gain = add_counter(state, &trophy_path, score)?;
        result.trophy += result.trophy_gain;
    }
    update_missions(state, package, activity, now, Some(MissionFacts {
        mode_id: facts.mode_id,
        pass_round: facts.pass_round,
        cleared: facts.cleared,
        active_bonds: facts.active_bonds,
    }))?;
    if facts.cleared {
        record_medal_facts(state, package, season, activity, now, facts)?;
    }
    Ok(result)
}

fn update_bands(
    state: &mut PlayerState,
    season: &Value,
    activity: &str,
    difficulty: &str,
    facts: &LegacyOutcome<'_>,
) -> Result<(), RuleError> {
    if facts.cleared && !facts.band_id.is_empty() {
        let path = state_path(activity, &["band", facts.band_id, "passCnt"]);
        if state.contains(&path) {
            add_counter(state, &path, 1)?;
            if let Some(pass_count) = state.get_i64(&path) {
                state.set_i64(&[SHARED, "band", facts.band_id], pass_count)?;
            }
        }
    }
    if let Some(bands) = season["bandDataListDict"].as_object() {
        for id in bands.keys() {
            let Some(unlock) = band_unlock(id) else {
                continue;
            };
            let path = state_path(activity, &["band", id]);
            let Some(mut band) = state.get(&path) else {
                continue;
            };
            if band["state"] != 0 {
                continue;
            }
            let target = unlock.target();
            let previous = band["progress"]["value"]
                .as_i64()
                .unwrap_or(0)
                .clamp(0, target);
            let value = unlock
                .advance(previous, difficulty, facts)
                .clamp(previous, target);
            if value > previous {
                band["state"] = json!(i64::from(value == target));
                band["progress"]["value"] = json!(value);
                state.set_value(&path, band)?;
            }
        }
    }
    Ok(())
}

fn score(
    season: &Value,
    mode: &Value,
    activity: &str,
    now: i64,
    facts: &LegacyOutcome<'_>,
) -> Result<(i64, i64), RuleError> {
    if facts.pass_round == 0 {
        return Ok((0, 0));
    }
    let round = i64::from(facts.pass_round.min(14));
    let reward = season["baseRewardDataList"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|row| row["round"] == round)
        .ok_or_else(|| RuleError::internal("卫戍协议缺少历史回合奖励"))?;
    let mode_type = mode["modeType"].as_str().unwrap_or_default();
    let difficulty = mode["modeDifficulty"].as_str().unwrap_or_default();
    let mode_factor = if activity == "act1autochess"
        && mode_type == "SINGLE"
        && now < ACT1_SINGLE_FACTOR_UPDATE
    {
        100
    } else {
        percent(&season["modeFactorInfo"][mode_type])?
    };
    let difficulty_factor = percent(&season["difficultyFactorInfo"][difficulty])?;
    let band_factor = if facts.band_id.is_empty() {
        100
    } else {
        percent(&season["bandDataListDict"][facts.band_id]["bandRewardModulus"])?
    };
    let scale = |value: &Value| -> Result<i64, RuleError> {
        let base = value
            .as_i64()
            .filter(|base| (0..=i64::from(i32::MAX)).contains(base))
            .ok_or_else(|| RuleError::internal("无效的卫戍协议历史回合奖励"))?;
        Ok(base * mode_factor * difficulty_factor * band_factor / 1_000_000)
    };
    Ok((
        scale(&reward["item"]["count"])?,
        scale(&reward["dailyMissionPoint"])?,
    ))
}

fn percent(value: &Value) -> Result<i64, RuleError> {
    value
        .as_f64()
        .filter(|factor| (0.0..=10.0).contains(factor))
        .map(|factor| (factor * 100.0).round() as i64)
        .ok_or_else(|| RuleError::internal("无效的卫戍协议历史奖励倍率"))
}

fn advance_daily(
    state: &mut PlayerState,
    season: &Value,
    activity: &str,
    now: i64,
    amount: i64,
) -> Result<(i64, i64), RuleError> {
    if amount == 0
        || state.get_i64(&["dnExt", SHARED, activity, "dailyDay"])
            != Some(crate::reset::latest_game_day_start(now))
    {
        return Ok((0, 0));
    }
    let path = state_path(activity, &["dailyMission"]);
    let mut mission = state.get(&path).unwrap_or_default();
    if mission["state"] == 1 {
        return Ok((0, 0));
    }
    let target = season["constData"]["dailyMissionParam"]
        .as_i64()
        .filter(|target| *target > 0)
        .ok_or_else(|| RuleError::internal("卫戍协议缺少历史每日防卫目标"))?;
    let previous = mission["process"].as_i64().unwrap_or(0).clamp(0, target);
    let process = previous.saturating_add(amount).min(target);
    let claimed = process >= target;
    mission["process"] = json!(process);
    mission["state"] = json!(i64::from(claimed));
    state.set_value(&path, mission)?;
    Ok((process - previous, if claimed { DAILY_REWARD } else { 0 }))
}

// PRTS《卫戍协议：盟约》《卫戍协议：盟约 下半》的同盟奖杯分表。
fn trophy_score(difficulty: &str, round: u8, hidden_boss: bool) -> i64 {
    match round {
        0..=4 => 0,
        5..=8 => 1,
        9..=11 => 2,
        12..=13 => 3,
        _ => match (difficulty, hidden_boss) {
            ("NORMAL", true) => 5,
            ("HARD", true) => 7,
            ("ABYSS", true) => 8,
            ("NORMAL", false) => 4,
            ("HARD", false) => 5,
            ("ABYSS", false) => 6,
            _ => 3,
        },
    }
}

fn add_counter(state: &mut PlayerState, path: &[&str], amount: i64) -> Result<i64, RuleError> {
    let previous = state
        .get_i64(path)
        .unwrap_or(0)
        .clamp(0, i64::from(i32::MAX));
    let value = previous.saturating_add(amount).min(i64::from(i32::MAX));
    if value != previous {
        state.set_i64(path, value)?;
    }
    Ok(value - previous)
}

#[derive(Default)]
pub struct LegacyMilestoneClaim {
    pub milestones: Vec<String>,
    pub items: Vec<Value>,
    pub medals: Vec<String>,
}

pub fn claim_milestones(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    activity: &str,
    now: i64,
    milestone_id: Option<&str>,
) -> Result<LegacyMilestoneClaim, RuleError> {
    let (active, version) = data
        .reward_version(now)
        .filter(|_| data.is_legacy())
        .filter(|(active, _)| *active == activity)
        .ok_or_else(|| RuleError::bad_request("卫戍协议功勋兑换处未开放"))?;
    super::season::check_entry(state, active)?;
    let season = data
        .season(active, version)
        .ok_or_else(|| RuleError::internal("卫戍协议缺少历史赛季配置"))?;
    let rows = season["milestoneList"]
        .as_array()
        .ok_or_else(|| RuleError::internal("卫戍协议缺少历史功勋奖励"))?;
    let point = state
        .get_i64(&state_path(activity, &["milestone", "point"]))
        .unwrap_or(0);
    let got_path = state_path(activity, &["milestone", "got"]);
    let mut got = state
        .get(&got_path)
        .and_then(|got| got.as_array().cloned())
        .unwrap_or_default();
    let mut outcome = LegacyMilestoneClaim::default();
    let mut rewards = Vec::new();
    let mut matched = milestone_id.is_none();
    for row in rows {
        let id = row["milestoneId"]
            .as_str()
            .ok_or_else(|| RuleError::internal("卫戍协议缺少历史功勋奖励档位编号"))?;
        if milestone_id.is_some_and(|wanted| id != wanted)
            || row["availableTime"]
                .as_i64()
                .is_none_or(|start| now < start)
            || row["tokenNum"].as_i64().is_none_or(|target| point < target)
        {
            continue;
        }
        matched = true;
        if got.iter().any(|claimed| claimed == id) {
            continue;
        }
        let reward =
            serde_json::from_value::<RewardBundle>(row["rewardItem"].clone()).map_err(|err| {
                RuleError::internal(format!("无效的卫戍协议历史功勋奖励 {id}: {err}"))
            })?;
        rewards.push(reward);
        got.push(json!(id));
        outcome.milestones.push(id.to_owned());
    }
    if !matched {
        return Err(RuleError::bad_request(
            "卫戍协议功勋奖励档位未开放或认证不足",
        ));
    }
    if !outcome.milestones.is_empty() {
        let mut next = state.fork();
        outcome.items = grant_rewards_with_chars(&mut next, package, now, &rewards)?.reward_items;
        next.set_value(&got_path, Value::Array(got))?;
        outcome.medals = crate::medal_progress::settle_ungrouped_activity_medals(
            &mut next, package, now, activity,
        )?;
        *state = next;
    }
    Ok(outcome)
}

pub(super) fn refresh_missions(
    state: &mut PlayerState,
    package: &Package,
    activity: &str,
    now: i64,
) -> Result<(), RuleError> {
    update_missions(state, package, activity, now, None)
}

pub(super) struct MissionFacts<'a> {
    pub mode_id: &'a str,
    pub pass_round: u8,
    pub cleared: bool,
    pub active_bonds: &'a [(&'a str, i64)],
}

struct RegulationMissions(Vec<MissionDef>);

pub(super) fn update_missions(
    state: &mut PlayerState,
    package: &Package,
    activity: &str,
    now: i64,
    facts: Option<MissionFacts<'_>>,
) -> Result<(), RuleError> {
    let load = || activity_missions(package, activity).map(|(_, rows)| rows).unwrap_or_default();
    let cached;
    let missions = if activity == super::data::ACTIVITY_ID {
        cached = package.cached_projection(|| RegulationMissions(load()));
        &cached.0
    } else {
        &load()
    };
    for mission in missions {
        let Some(target) = mission_target(mission, activity) else {
            continue;
        };
        let path = mission_path(&mission.id);
        let saved = state.get(&path).unwrap_or_default();
        if saved["state"] == MISSION_STATE_CLAIMED {
            continue;
        }
        let previous = saved["progress"][0]["value"].as_i64().unwrap_or(0);
        let updated = facts.as_ref()
            .filter(|facts| {
                (mission.count_end_ts < 0 || now <= mission.count_end_ts)
                    && mission.param[2]
                        .split(';')
                        .any(|mode| mode == facts.mode_id)
            })
            .map_or(previous, |facts| mission_progress(mission, facts, previous));
        let value = updated.min(target).max(previous);
        if saved["state"] != MISSION_STATE_ACTIVE
            || saved["progress"][0]["target"] != target
            || value != previous
        {
            write_mission_node(
                state,
                BUCKET,
                &mission.id,
                MISSION_STATE_ACTIVE,
                target,
                value,
            )?;
        }
    }
    Ok(())
}

pub(super) fn mission_path(id: &str) -> [&str; 4] {
    ["mission", "missions", BUCKET, id]
}

fn mission_target(mission: &MissionDef, activity: &str) -> Option<i64> {
    if mission.template_type != "0"
        || mission.param.first()?.as_str() != "0"
        || mission.param.get(1)?.as_str() != activity
    {
        return None;
    }
    let index = match mission.template.as_str() {
        "ActAutoChessSeasonPassGame" => 3,
        "ActAutoChessSeasonPassRound"
        | "ActAutoChessSeasonBondEffectCnt"
        | "ActAutoChessSeasonBondEffectCntWithoutPassGame" => 4,
        _ => return None,
    };
    mission
        .param
        .get(index)?
        .parse::<i64>()
        .ok()
        .filter(|target| *target > 0)
}

fn mission_progress(mission: &MissionDef, facts: &MissionFacts<'_>, previous: i64) -> i64 {
    match mission.template.as_str() {
        "ActAutoChessSeasonPassGame" => previous.saturating_add(i64::from(facts.cleared)),
        "ActAutoChessSeasonPassRound" => {
            let required = mission.param[3].parse::<u8>().unwrap_or(u8::MAX);
            previous.saturating_add(i64::from(facts.pass_round >= required))
        }
        "ActAutoChessSeasonBondEffectCnt" if !facts.cleared => previous,
        _ => facts
            .active_bonds
            .iter()
            .filter(|(id, _)| mission.param[3].split(';').any(|bond| bond == *id))
            .map(|(_, layer)| *layer)
            .fold(previous, i64::max),
    }
}

pub(super) fn claimable_node(
    state: &mut PlayerState,
    activity: &str,
    mission: &MissionDef,
    claim: &ActivityClaim<'_>,
) -> Option<Value> {
    let selected = match *claim {
        ActivityClaim::Single(id) => mission.id == id,
        ActivityClaim::List(ids) => ids.contains(&mission.id),
        ActivityClaim::Group(id) => activity == id,
    };
    if !selected {
        return None;
    }
    let target = mission_target(mission, activity)?;
    let node = state.get(&mission_path(&mission.id))?;
    (node["state"] == MISSION_STATE_ACTIVE && node["progress"][0]["value"].as_i64()? >= target)
        .then_some(node)
}

pub(crate) fn confirm_missions(
    state: &mut PlayerState,
    package: &Package,
    activity: &str,
    now: i64,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    let rewarding = package
        .record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, activity)
        .is_some_and(|row| {
            matches!((row.i64("StartTime"), row.i64("RewardEndTime")),
            (Some(start), Some(end)) if start <= now && now <= end)
        });
    if !rewarding || !state.contains(&state_path(activity, &[])) {
        return Ok(out);
    }
    let Some((group, missions)) = activity_missions(package, activity) else {
        return Ok(out);
    };
    let mut next = state.fork();
    for mission in &missions {
        let Some(mut node) = claimable_node(&mut next, activity, mission, &claim) else {
            continue;
        };
        let path = mission_path(&mission.id);
        for reward in &mission.rewards {
            if reward.item_type == "ACTIVITY_ITEM" && reward.id == format!("{activity}_token_chess")
            {
                let count = add_counter(
                    &mut next,
                    &state_path(activity, &["milestone", "point"]),
                    reward.count,
                )?;
                if count > 0 {
                    merge_items(
                        &mut out.items,
                        vec![GrantedItem {
                            id: reward.id.clone(),
                            ty: reward.item_type.clone(),
                            count,
                        }],
                    );
                    out.reward_items.push(json!({"id": reward.id, "type": reward.item_type, "count": count, "charGet": null}));
                }
            } else {
                let granted = grant_rewards_with_chars(
                    &mut next,
                    package,
                    now,
                    std::slice::from_ref(reward),
                )?;
                merge_items(&mut out.items, granted.items);
                out.reward_items.extend(granted.reward_items);
            }
        }
        node["state"] = json!(MISSION_STATE_CLAIMED);
        next.set_value(&path, node)?;
        out.changed = true;
    }
    if out.changed {
        complete_rewardless_activity_group(&mut next, activity, &group)?;
        crate::system_push::settle_activity_medals(&mut next, package, now, activity)?;
        *state = next;
    }
    Ok(out)
}

fn record_medal_facts(
    state: &mut PlayerState,
    package: &Package,
    season: &Value,
    activity: &str,
    now: i64,
    facts: &LegacyOutcome<'_>,
) -> Result<(), RuleError> {
    let mut bands = BTreeSet::new();
    let mut bonds = BTreeSet::new();
    for (name, values, add) in [
        ("clearedBands", &mut bands, vec![facts.band_id]),
        (
            "clearedBonds",
            &mut bonds,
            facts
                .active_bonds
                .iter()
                .filter_map(|(id, _)| {
                    (!matches!(*id, "emptyShip" | "cooperateShip")).then_some(*id)
                })
                .collect(),
        ),
    ] {
        let path = ["dnExt", SHARED, activity, name];
        if let Some(saved) = state.get(&path).and_then(|row| row.as_array().cloned()) {
            values.extend(saved.iter().filter_map(Value::as_str).map(str::to_owned));
        }
        values.extend(
            add.into_iter()
                .filter(|id| !id.is_empty())
                .map(str::to_owned),
        );
        state.set_value(&path, json!(values))?;
    }
    let bands_with_badge = state
        .get(&state_path(activity, &["band"]))
        .and_then(|band| {
            Some(
                band.as_object()?
                    .iter()
                    .filter(|(id, row)| {
                        season["bandDataListDict"][*id]["victorCount"]
                            .as_i64()
                            .is_some_and(|target| {
                                target > 0 && row["passCnt"].as_i64().unwrap_or(0) >= target
                            })
                    })
                    .count(),
            )
        })
        .unwrap_or(0);
    crate::medal_progress::record_autochess_season_medals(
        state,
        package,
        now,
        activity,
        facts.mode_id,
        bands.len(),
        bonds.len(),
        bands_with_badge,
    )
}
