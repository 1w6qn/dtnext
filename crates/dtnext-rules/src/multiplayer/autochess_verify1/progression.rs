use std::collections::BTreeMap;

use dtnext_data::Package;
use dtnext_rules_core::mission::{
    write_mission_node, ActivityClaim, MissionOutcome, MISSION_STATE_ACTIVE, MISSION_STATE_CLAIMED,
};
use dtnext_rules_core::reward::{merge_items, RewardBundle};
use dtnext_state::PlayerState;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::{Catalog, Constants, EXT, ID, PATH, RUN, TRAINING};
use crate::grant::grant_rewards_with_chars;
use crate::{GrantedItem, RuleError};

const FUNNY: &str = "mode_funny";
const NORMAL: &str = "mode_normal";
const TOKEN: &str = "act1vautochess_token_chess";
const MILESTONE_POINT: [&str; 5] = [PATH[0], PATH[1], PATH[2], "milestone", "point"];
const MILESTONE_GOT: [&str; 5] = [PATH[0], PATH[1], PATH[2], "milestone", "got"];
const DAILY: [&str; 4] = [PATH[0], PATH[1], PATH[2], "dailyMission"];
const DAILY_DAY: [&str; 3] = [EXT[0], EXT[1], "dailyDay"];
const MISSION_TYPE: &str = "ACTIVITY";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Mode {
    mode_id: String,
    preposed_mode: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct DamageReward {
    damage_min: i64,
    damage_max: i64,
    item: RewardBundle,
    daily_mission_point: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Milestone {
    milestone_id: String,
    token_num: i64,
    item: RewardBundle,
}

#[derive(Deserialize)]
pub(super) struct Mission {
    id: String,
    template: MissionTemplate,
    param: MissionGoal,
    rewards: Vec<RewardBundle>,
}

#[derive(Deserialize)]
enum MissionTemplate {
    ActAutoChessForceDamage,
    ActAutoChessForceKill,
}

#[derive(Deserialize)]
#[serde(try_from = "Vec<String>")]
struct MissionGoal {
    modes: String,
    target: i64,
}

impl TryFrom<Vec<String>> for MissionGoal {
    type Error = &'static str;

    fn try_from(params: Vec<String>) -> Result<Self, Self::Error> {
        let [_, _, modes, target, ..] = params.as_slice() else {
            return Err("卫戍协议关键目标配置不完整");
        };
        let target = target
            .parse()
            .ok()
            .filter(|n| *n > 0)
            .ok_or("卫戍协议关键目标数值无效")?;
        Ok(Self {
            modes: modes.clone(),
            target,
        })
    }
}

pub(super) struct Outcome<'a> {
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
pub(super) struct ProgressDelta {
    pub points: i64,
    pub damage_bonus: i64,
    pub defeated_bonus: i64,
    pub daily_process_add: i64,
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

pub(super) fn refresh(
    state: &mut PlayerState,
    catalog: &Catalog,
    now: i64,
) -> Result<(), RuleError> {
    let mut activity = match state.get(PATH) {
        Some(activity @ Value::Object(_)) => activity,
        None | Some(Value::Null) => json!({}),
        _ => return Err(RuleError::internal("卫戍协议活动存档无效")),
    };
    if activity["mode"].is_null() {
        activity["mode"] = Value::Object(
            catalog
                .activity
                .mode_data_list
                .iter()
                .map(|mode| {
                    (
                        mode.mode_id.clone(),
                        json!({"unlock":mode.preposed_mode.is_none(),"completeCnt":0}),
                    )
                })
                .collect(),
        );
    }
    if activity["band"].is_null() {
        let mut bands = Map::new();
        for (id, row) in &catalog.activity.band_data_list_dict {
            let open = row["unlockDesc"].is_null();
            let target = if open {
                0
            } else {
                BAND_UNLOCKS
                    .iter()
                    .find(|(band, _)| *band == id)
                    .ok_or_else(|| RuleError::internal(format!("卫戍协议缺少策略解锁条件 {id}")))?
                    .1
                    .target()
            };
            bands.insert(
                id.clone(),
                json!({
                    "state": i64::from(open), "progress": {"value": 0, "target": target}
                }),
            );
        }
        activity["band"] = Value::Object(bands);
    }
    if activity["protectTs"].is_null() {
        activity["protectTs"] = json!(0);
    }
    if activity["milestone"].is_null() {
        activity["milestone"] = json!({"point":0,"got":[]});
    }
    if activity["chessPool"].is_null() {
        activity["chessPool"] = json!({});
    }
    if !state.contains(RUN) {
        activity["game"] = Value::Null;
    }
    if activity["dailyMission"].is_null() {
        activity["dailyMission"] = json!({"process": 0, "state": 0});
    }
    state.set_value(PATH, activity)?;
    let day = crate::reset::latest_game_day_start(now);
    let previous = state.get_i64(&DAILY_DAY);
    if previous.is_none_or(|previous| previous < day) {
        if previous.is_some() {
            state.set_value(&DAILY, json!({"process": 0, "state": 0}))?;
        }
        state.set_i64(&DAILY_DAY, day)?;
    }
    for mission in &catalog.missions {
        if !state.contains(&mission_path(&mission.id)) {
            write_mission(state, &mission.id, mission.param.target, 0)?;
        }
    }
    Ok(())
}

pub(super) fn check_mode(state: &mut PlayerState, mode: &str) -> Result<(), RuleError> {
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

pub(super) fn check_band(state: &mut PlayerState, band: &str) -> Result<(), RuleError> {
    if state.get_i64(&[PATH[0], PATH[1], PATH[2], "band", band, "state"]) != Some(1) {
        return Err(RuleError::bad_request("卫戍协议开局策略未解锁"));
    }
    Ok(())
}

pub(super) fn settle(
    state: &mut PlayerState,
    catalog: &Catalog,
    package: &Package,
    now: i64,
    outcome: &Outcome<'_>,
) -> Result<ProgressDelta, RuleError> {
    advance_missions(state, catalog, outcome)?;

    let mut progress = ProgressDelta {
        unlocked_bands: advance_unlocks(state, catalog, outcome)?,
        ..ProgressDelta::default()
    };
    if outcome.mode != TRAINING {
        let constants = &catalog.activity.const_data;
        let damage = outcome.damage.min(90);
        let daily_points = if damage > 0 {
            let reward = catalog
                .activity
                .base_reward_data_dict
                .get(outcome.mode)
                .and_then(|rows| {
                    rows.iter()
                        .find(|row| (row.damage_min..=row.damage_max).contains(&damage))
                })
                .ok_or_else(|| RuleError::internal("卫戍协议缺少伤害奖励档位"))?;
            progress.damage_bonus = reward.item.count;
            reward.daily_mission_point
        } else {
            0
        };
        progress.defeated_bonus = match outcome.defeated {
            1 => constants.additional_award_count1,
            2.. => constants.additional_award_count2,
            _ => 0,
        };
        let (daily_add, daily_bonus) =
            advance_daily(state, constants, daily_points + progress.defeated_bonus)?;
        progress.daily_process_add = daily_add;
        let total = progress.damage_bonus + progress.defeated_bonus + daily_bonus;
        progress.points = add_points(state, catalog, total)?;
    }
    progress.medals = super::medals::record(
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
        for mode in &catalog.activity.mode_data_list {
            if mode.preposed_mode.as_deref() == Some(result.mode) {
                state.set_value(
                    &[PATH[0], PATH[1], PATH[2], "mode", &mode.mode_id, "unlock"],
                    json!(true),
                )?;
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

fn advance_daily(
    state: &mut PlayerState,
    constants: &Constants,
    earned: i64,
) -> Result<(i64, i64), RuleError> {
    let mut mission = state
        .get(&DAILY)
        .ok_or_else(|| RuleError::internal("卫戍协议缺少每日任务进度"))?;
    if earned <= 0 || mission["state"] == 1 {
        return Ok((0, 0));
    }
    let target = constants.daily_mission_param;
    let previous = mission["process"]
        .as_i64()
        .unwrap_or_default()
        .clamp(0, target);
    let count = previous.saturating_add(earned).min(target);
    let reached = count >= target;
    let bonus = if reached {
        constants.daily_mission_reward_count
    } else {
        0
    };
    mission["process"] = json!(count);
    mission["state"] = json!(i64::from(reached));
    state.set_value(&DAILY, mission)?;
    Ok((count - previous, bonus))
}

fn add_points(state: &mut PlayerState, catalog: &Catalog, earned: i64) -> Result<i64, RuleError> {
    let cap = catalog
        .activity
        .mile_stone_list
        .iter()
        .map(|row| row.token_num)
        .max()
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
        if !row.param.modes.split(';').any(|mode| mode == result.mode) {
            continue;
        }
        let id = &row.id;
        let current = state.get(&mission_path(id)).unwrap_or(Value::Null);
        if current["state"] == MISSION_STATE_CLAIMED {
            continue;
        }
        let old = current["progress"][0]["value"].as_i64().unwrap_or_default();
        let value = match row.template {
            MissionTemplate::ActAutoChessForceDamage => old.max(result.damage),
            MissionTemplate::ActAutoChessForceKill => old.saturating_add(result.defeated),
        };
        if value > old {
            write_mission(state, id, row.param.target, value)?;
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
        let id = row.id.as_str();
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
            || node["progress"][0]["value"].as_i64().unwrap_or(0) < row.param.target
        {
            continue;
        }
        let granted = grant_rewards_with_chars(state, package, now, &row.rewards)?;
        node["state"] = json!(MISSION_STATE_CLAIMED);
        state.set_value(&mission_path(id), node)?;
        merge_items(&mut out.items, granted.items);
        out.reward_items.extend(granted.reward_items);
        out.changed = true;
    }
    if out.changed {
        if catalog.missions.iter().all(|row| {
            state.get_i64(&["mission", "missions", MISSION_TYPE, &row.id, "state"])
                == Some(MISSION_STATE_CLAIMED)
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
    let mut eligible = milestone_id.is_none();
    for row in &catalog.activity.mile_stone_list {
        if point < row.token_num || milestone_id.is_some_and(|id| id != row.milestone_id) {
            continue;
        }
        eligible = true;
        if !got.iter().any(|got| got == row.milestone_id.as_str()) {
            claimed.push(row.milestone_id.clone());
            rewards.push(row.item.clone());
        }
    }
    if !eligible {
        return Err(RuleError::bad_request(
            "卫戍协议功勋奖励档位不存在或认证不足",
        ));
    }
    if claimed.is_empty() {
        return Ok(MilestoneClaim::default());
    }
    let items = grant_rewards_with_chars(state, package, now, &rewards)?.reward_items;
    got.extend(claimed.iter().map(|id| json!(id)));
    state.set_value(&MILESTONE_GOT, Value::Array(got))?;
    let medals = crate::medal_progress::settle_ungrouped_medals(state, package, now, ID)?;
    Ok(MilestoneClaim {
        milestones: claimed,
        items,
        medals,
    })
}
