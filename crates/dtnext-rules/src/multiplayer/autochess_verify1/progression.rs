use std::collections::BTreeMap;

use dtnext_data::Package;
use dtnext_rules_core::reward::{merge_items, RewardBundle};
use dtnext_rules_core::mission::{
    write_mission_node, MISSION_STATE_ACTIVE, MISSION_STATE_CLAIMED,
};
use dtnext_state::PlayerState;
use serde_json::{Map, Value, json};

use super::{Catalog, EXT, ID, PATH, TRAINING};
use crate::grant::grant_rewards_with_chars;
use crate::mission::{ActivityClaim, MissionOutcome};
use crate::{GrantedItem, RuleError};

const FUNNY: &str = "mode_funny";
const NORMAL: &str = "mode_normal";
const TOKEN: &str = "act1vautochess_token_chess";
const MILESTONE_POINT: [&str; 5] = [PATH[0], PATH[1], PATH[2], "milestone", "point"];
const MILESTONE_GOT: [&str; 5] = [PATH[0], PATH[1], PATH[2], "milestone", "got"];
const DAILY: [&str; 4] = [PATH[0], PATH[1], PATH[2], "dailyMission"];
const DAILY_DAY: [&str; 3] = [EXT[0], EXT[1], "dailyDay"];
const MISSION_TYPE: &str = "ACTIVITY";

pub(crate) struct Outcome<'a> {
    pub mode: &'a str,
    pub round: i64,
    pub damage: i64,
    pub defeated: i64,
    pub cleared: bool,
    pub acquired: &'a BTreeMap<String, i64>,
    pub deployed: &'a BTreeMap<String, i64>,
    pub promotions: i64,
}

#[derive(Default)]
pub(crate) struct ProgressDelta {
    pub points: i64,
    pub damage_bonus: i64,
    pub defeated_bonus: i64,
    pub daily_process_add: i64,
    pub daily_bonus: i64,
    pub unlocked_bands: Vec<String>,
    pub medals: Vec<String>,
}

enum BandUnlock {
    Clear(&'static str),
    Round(&'static str, i64),
    Deployed(&'static str, i64),
    Acquired(&'static str, i64),
}

impl BandUnlock {
    fn target(&self) -> i64 {
        match self {
            Self::Clear(_) => 1,
            Self::Round(_, target) | Self::Deployed(_, target) | Self::Acquired(_, target) => {
                *target
            }
        }
    }

    fn progress(&self, result: &Outcome<'_>) -> i64 {
        match self {
            Self::Clear(mode) if *mode == result.mode => i64::from(result.cleared),
            Self::Round(mode, _) if *mode == result.mode => result.round,
            Self::Deployed(kind, _) if result.cleared && result.mode != TRAINING => {
                result.deployed.get(*kind).copied().unwrap_or(0)
            }
            Self::Acquired(kind, _) if result.cleared && result.mode != TRAINING => {
                result.acquired.get(*kind).copied().unwrap_or(0)
            }
            _ => 0,
        }
    }
}

// 2024 内容包仅提供解锁说明，条件按该期 PRTS「开局策略」表执行。
const BAND_UNLOCKS: &[(&str, BandUnlock)] = &[
    ("band_kirara", BandUnlock::Clear(TRAINING)),
    ("band_humus", BandUnlock::Clear(TRAINING)),
    ("band_heyak", BandUnlock::Clear(FUNNY)),
    ("band_acast", BandUnlock::Round(FUNNY, 7)),
    ("band_doberm", BandUnlock::Round(NORMAL, 7)),
    ("band_aguard", BandUnlock::Clear(NORMAL)),
    ("band_logos", BandUnlock::Deployed("CASTER", 4)),
    ("band_fartth", BandUnlock::Deployed("SNIPER", 4)),
    ("band_asnipe", BandUnlock::Acquired("SNIPER", 7)),
    ("band_amiya", BandUnlock::Clear(NORMAL)),
    ("band_acfend", BandUnlock::Deployed("TANK", 4)),
    ("band_nearl2", BandUnlock::Deployed("kazimierz", 4)),
    ("band_sophia", BandUnlock::Acquired("kazimierz", 7)),
    ("band_glady", BandUnlock::Deployed("abyssal", 4)),
    ("band_ulpia", BandUnlock::Acquired("abyssal", 7)),
    ("band_svrash", BandUnlock::Deployed("karlan", 4)),
    ("band_gnosis", BandUnlock::Acquired("karlan", 7)),
];

pub(crate) fn initial(catalog: &Catalog, _now: i64) -> Result<Value, RuleError> {
    let modes = catalog.activity["modeDataList"]
        .as_array()
        .ok_or_else(|| RuleError::internal("卫戍协议缺少模式配置"))?
        .iter()
        .filter_map(|row| {
            let id = row["modeId"].as_str()?;
            let unlocked = row["preposedMode"].is_null();
            Some((id.to_owned(), json!({"unlock": unlocked, "completeCnt": 0})))
        })
        .collect::<Map<_, _>>();
    let mut bands = Map::new();
    for (id, row) in catalog.activity["bandDataListDict"]
        .as_object()
        .ok_or_else(|| RuleError::internal("卫戍协议缺少开局策略配置"))?
    {
        let band = if row["unlockDesc"].is_null() {
            json!({"state": 1, "progress": {"value": 0, "target": 0}})
        } else {
            let target = BAND_UNLOCKS
                .iter()
                .find(|(band, _)| *band == id)
                .ok_or_else(|| RuleError::internal(format!("卫戍协议缺少策略解锁条件 {id}")))?
                .1
                .target();
            json!({"state": 0, "progress": {"value": 0, "target": target}})
        };
        bands.insert(id.clone(), band);
    }
    Ok(json!({
        "dailyMission": {"process": 0, "state": 0},
        "protectTs": 0,
        "milestone": {"point": 0, "got": []},
        "band": bands,
        "mode": modes,
    }))
}

pub(crate) fn refresh(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    let day = crate::reset::latest_game_day_start(now);
    let previous = state.get_i64(&DAILY_DAY);
    if previous.is_none_or(|previous| previous < day) {
        if previous.is_some() {
            state.set_value(&DAILY, json!({"process": 0, "state": 0}))?;
        }
        state.set_i64(&DAILY_DAY, day)?;
    }
    let catalog = Catalog::get()?;
    for row in &catalog.missions {
        let (id, target) = mission_id_target(row)?;
        let path = mission_path(id);
        if !state.contains(&path) {
            write_mission(state, id, target, 0)?;
        }
    }
    Ok(())
}

pub(crate) fn check_mode(state: &mut PlayerState, mode: &str) -> Result<(), RuleError> {
    if state
        .get(&[PATH[0], PATH[1], PATH[2], "mode", mode, "unlock"])
        .as_ref()
        .and_then(Value::as_bool)
        != Some(true)
    {
        return Err(RuleError::bad_request("卫戍协议模式未解锁"));
    }
    Ok(())
}

pub(crate) fn check_band(state: &mut PlayerState, band: &str) -> Result<(), RuleError> {
    if state.get_i64(&[PATH[0], PATH[1], PATH[2], "band", band, "state"]) != Some(1) {
        return Err(RuleError::bad_request("卫戍协议开局策略未解锁"));
    }
    Ok(())
}

pub(crate) fn settle(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    outcome: &Outcome<'_>,
) -> Result<ProgressDelta, RuleError> {
    let catalog = Catalog::get()?;
    refresh(state, now)?;
    advance_missions(state, catalog, outcome)?;

    let mut progress = ProgressDelta {
        unlocked_bands: advance_unlocks(state, catalog, outcome)?,
        ..ProgressDelta::default()
    };
    if outcome.mode != TRAINING {
        let constants = &catalog.activity["constData"];
        let damage = outcome.damage.clamp(0, 90);
        let damage_row = catalog.activity["baseRewardDataDict"][outcome.mode]
            .as_array()
            .and_then(|rows| {
                rows.iter().find(|row| {
                    row["damageMin"].as_i64().is_some_and(|min| damage >= min)
                        && row["damageMax"].as_i64().is_some_and(|max| damage <= max)
                })
            });
        progress.damage_bonus = damage_row
            .and_then(|row| row["item"]["count"].as_i64())
            .unwrap_or(0);
        progress.defeated_bonus = match outcome.defeated {
            1 => constant(constants, "additionalAwardCount1")?,
            2.. => constant(constants, "additionalAwardCount2")?,
            _ => 0,
        };
        let daily_points = damage_row
            .and_then(|row| row["dailyMissionPoint"].as_i64())
            .unwrap_or(0)
            + progress.defeated_bonus;
        (progress.daily_process_add, progress.daily_bonus) =
            advance_daily(state, constants, daily_points)?;
        let total = progress.damage_bonus + progress.defeated_bonus + progress.daily_bonus;
        progress.points = add_points(state, catalog, total)?;
    }
    progress.medals = crate::medal_progress::record_autochess_verify1_medals(
        state,
        package,
        now,
        outcome.promotions,
        outcome.cleared.then_some(outcome.mode),
    )?;
    Ok(progress)
}

fn advance_unlocks(
    state: &mut PlayerState,
    catalog: &Catalog,
    result: &Outcome<'_>,
) -> Result<Vec<String>, RuleError> {
    if result.cleared {
        let complete = [
            PATH[0],
            PATH[1],
            PATH[2],
            "mode",
            result.mode,
            "completeCnt",
        ];
        let count = state.get_i64(&complete).unwrap_or(0).saturating_add(1);
        state.set_i64(&complete, count)?;
        if let Some(modes) = catalog.activity["modeDataList"].as_array() {
            for row in modes
                .iter()
                .filter(|row| row["preposedMode"] == result.mode)
            {
                if let Some(id) = row["modeId"].as_str() {
                    state.set_value(
                        &[PATH[0], PATH[1], PATH[2], "mode", id, "unlock"],
                        json!(true),
                    )?;
                }
            }
        }
    }
    let mut unlocked = Vec::new();
    for &(id, ref unlock) in BAND_UNLOCKS {
        let path = [PATH[0], PATH[1], PATH[2], "band", id];
        let current = state.get(&path).unwrap_or(Value::Null);
        let target = unlock.target();
        let value = unlock.progress(result).clamp(0, target);
        if current["state"] != 1 && value > current["progress"]["value"].as_i64().unwrap_or(0) {
            let unlocked_now = value >= target;
            state.set_value(
                &path,
                json!({
                    "state": i64::from(unlocked_now),
                    "progress": {"value": value, "target": target},
                }),
            )?;
            if unlocked_now {
                unlocked.push(id.to_owned());
            }
        }
    }
    Ok(unlocked)
}

fn constant(constants: &Value, key: &str) -> Result<i64, RuleError> {
    constants[key]
        .as_i64()
        .ok_or_else(|| RuleError::internal(format!("卫戍协议缺少常量 {key}")))
}

fn advance_daily(
    state: &mut PlayerState,
    constants: &Value,
    earned: i64,
) -> Result<(i64, i64), RuleError> {
    let mut mission = state
        .get(&DAILY)
        .unwrap_or_else(|| json!({"process": 0, "state": 0}));
    if earned <= 0 || mission["state"] == 1 {
        return Ok((0, 0));
    }
    let target = constant(constants, "dailyMissionParam")?;
    let previous = mission["process"]
        .as_i64()
        .unwrap_or_default()
        .clamp(0, target);
    let count = previous.saturating_add(earned).min(target);
    let reached = count >= target;
    let bonus = if reached {
        constant(constants, "dailyMissionRewardCount")?
    } else {
        0
    };
    mission["process"] = json!(count);
    mission["state"] = json!(i64::from(reached));
    state.set_value(&DAILY, mission)?;
    Ok((count - previous, bonus))
}

fn add_points(state: &mut PlayerState, catalog: &Catalog, earned: i64) -> Result<i64, RuleError> {
    let cap = catalog.activity["mileStoneList"]
        .as_array()
        .and_then(|rows| rows.iter().filter_map(|row| row["tokenNum"].as_i64()).max())
        .ok_or_else(|| RuleError::internal("卫戍协议缺少功勋兑换处配置"))?;
    let previous = state.get_i64(&MILESTONE_POINT).unwrap_or(0).max(0);
    let current = previous
        .saturating_add(earned.max(0))
        .min(cap)
        .max(previous);
    if current != previous {
        state.set_i64(&MILESTONE_POINT, current)?;
    }
    Ok(current - previous)
}

pub(crate) fn grant_points(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    reward: &RewardBundle,
) -> Result<Option<Vec<GrantedItem>>, RuleError> {
    if reward.id != TOKEN {
        return Ok(None);
    }
    let catalog = Catalog::get()?;
    if !catalog.rewarding(package, now) || !state.contains(PATH) {
        return Ok(Some(Vec::new()));
    }
    let count = add_points(state, catalog, reward.count)?;
    Ok(Some(if count > 0 {
        vec![GrantedItem {
            id: TOKEN.into(),
            ty: "ACTIVITY_ITEM".into(),
            count,
        }]
    } else {
        Vec::new()
    }))
}

fn mission_id_target(row: &Value) -> Result<(&str, i64), RuleError> {
    let id = row["id"].as_str();
    let target = row["param"][3]
        .as_str()
        .and_then(|value| value.parse::<i64>().ok());
    id.zip(target.filter(|&target| target > 0))
        .ok_or_else(|| RuleError::internal("卫戍协议关键目标配置无效"))
}

fn mission_path(id: &str) -> [&str; 4] {
    ["mission", "missions", MISSION_TYPE, id]
}

fn write_mission(
    state: &mut PlayerState,
    id: &str,
    target: i64,
    value: i64,
) -> Result<(), RuleError> {
    write_mission_node(state, MISSION_TYPE, id, MISSION_STATE_ACTIVE, target, value)?;
    Ok(())
}

fn advance_missions(
    state: &mut PlayerState,
    catalog: &Catalog,
    result: &Outcome<'_>,
) -> Result<(), RuleError> {
    for row in &catalog.missions {
        let modes = row["param"][2].as_str().unwrap_or_default();
        if !modes.split(';').any(|mode| mode == result.mode) {
            continue;
        }
        let (id, target) = mission_id_target(row)?;
        let current = state.get(&mission_path(id)).unwrap_or(Value::Null);
        if current["state"] == MISSION_STATE_CLAIMED {
            continue;
        }
        let old = current["progress"][0]["value"].as_i64().unwrap_or_default();
        let value = match row["template"].as_str() {
            Some("ActAutoChessForceDamage") => old.max(result.damage),
            Some("ActAutoChessForceKill") => old.saturating_add(result.defeated),
            _ => return Err(RuleError::internal("卫戍协议关键目标模板无效")),
        };
        if value > old {
            write_mission(state, id, target, value)?;
        }
    }
    Ok(())
}

pub(crate) fn confirm_missions(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let catalog = Catalog::get()?;
    let mut out = MissionOutcome::default();
    if !catalog.rewarding(package, now) || !state.contains(PATH) {
        return Ok(out);
    }
    for row in &catalog.missions {
        let (id, target) = mission_id_target(row)?;
        let selected = match claim {
            ActivityClaim::Single(wanted) => id == wanted,
            ActivityClaim::List(ids) => ids.iter().any(|wanted| id == wanted),
            ActivityClaim::Group(group) => group == ID,
        };
        if !selected {
            continue;
        }
        let mut node = state.get(&mission_path(id)).unwrap_or(Value::Null);
        if node["state"] != MISSION_STATE_ACTIVE
            || node["progress"][0]["value"].as_i64().unwrap_or(0) < target
        {
            continue;
        }
        let rewards = serde_json::from_value::<Vec<RewardBundle>>(row["rewards"].clone())
            .map_err(|err| RuleError::internal(format!("卫戍协议关键目标奖励无效: {err}")))?;
        let granted = grant_rewards_with_chars(state, package, now, &rewards)?;
        node["state"] = json!(MISSION_STATE_CLAIMED);
        state.set_value(&mission_path(id), node)?;
        merge_items(&mut out.items, granted.items);
        out.reward_items.extend(granted.reward_items);
        out.changed = true;
    }
    if out.changed {
        if catalog.missions.iter().all(|row| {
            row["id"].as_str().is_some_and(|id| {
                state.get_i64(&["mission", "missions", MISSION_TYPE, id, "state"])
                    == Some(MISSION_STATE_CLAIMED)
            })
        }) {
            state.set_i64(&["mission", "missionGroups", ID], 1)?;
        }
        crate::system_push::settle_activity_medals(state, package, now, ID)?;
    }
    Ok(out)
}

#[derive(Default)]
pub struct MilestoneClaim {
    pub milestones: Vec<String>,
    pub items: Vec<Value>,
    pub medals: Vec<String>,
}

pub fn claim_milestones(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    milestone_id: Option<&str>,
) -> Result<MilestoneClaim, RuleError> {
    let catalog = Catalog::get()?;
    if !catalog.rewarding(package, now) || !state.contains(PATH) {
        return Err(RuleError::bad_request("卫戍协议功勋兑换处未开放"));
    }
    let point = state.get_i64(&MILESTONE_POINT).unwrap_or_default();
    let mut got = state
        .get(&MILESTONE_GOT)
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default();
    let mut claimed = Vec::new();
    let mut rewards = Vec::new();
    let rows = catalog.activity["mileStoneList"]
        .as_array()
        .ok_or_else(|| RuleError::internal("卫戍协议缺少功勋兑换处配置"))?;
    if milestone_id.is_some_and(|wanted| {
        !rows.iter().any(|row| {
            row["milestoneId"] == wanted
                && row["tokenNum"]
                    .as_i64()
                    .is_some_and(|target| target <= point)
        })
    }) {
        return Err(RuleError::bad_request(
            "卫戍协议功勋奖励档位不存在或认证不足",
        ));
    }
    for row in rows {
        let id = row["milestoneId"]
            .as_str()
            .ok_or_else(|| RuleError::internal("卫戍协议功勋兑换处缺少档位编号"))?;
        let target = constant(row, "tokenNum")?;
        if point < target
            || milestone_id.is_some_and(|wanted| wanted != id)
            || got.iter().any(|got| got == id)
        {
            continue;
        }
        let reward = serde_json::from_value::<RewardBundle>(row["item"].clone())
            .map_err(|err| RuleError::internal(format!("卫戍协议功勋奖励无效: {err}")))?;
        claimed.push(id.to_owned());
        rewards.push(reward);
    }
    if claimed.is_empty() {
        return Ok(MilestoneClaim::default());
    }
    let items = grant_rewards_with_chars(state, package, now, &rewards)?.reward_items;
    got.extend(claimed.iter().map(|id| json!(id)));
    state.set_value(&MILESTONE_GOT, Value::Array(got))?;
    let medals = crate::medal_progress::settle_ungrouped_activity_medals(state, package, now, ID)?;
    Ok(MilestoneClaim {
        milestones: claimed,
        items,
        medals,
    })
}
