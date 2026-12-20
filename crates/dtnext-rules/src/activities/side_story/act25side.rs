use crate::activities::shared::medals::ActivityScope;
use crate::medal_progress::settle_activity_medals;
use std::collections::BTreeMap;
use std::sync::LazyLock;

use dtnext_data::Package;
use dtnext_rules_core::reward::{GrantedItem, RewardBundle};
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::activities::shared::sidestory::stage_cleared as cleared;
use crate::ext::{ext_get, ext_set};
use crate::reset::latest_game_day_start;
use crate::RuleError;

pub mod content;
mod economy;
mod harvest;
mod objectives;

pub(crate) use economy::{coin_mirror, grant_currency, replicate_furniture};

pub(crate) const KIND: &str = "TYPE_ACT25SIDE";
const ENTRY: &str = "act25side_tr01";
const DOING: i64 = 0;
const FINISHED: i64 = 1;
const CLAIMED: i64 = 2;
const PENDING: [&str; 3] = ["battle", "pendingBattle", "loneTrailInvestigation"];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Investigation {
    end: i64,
    daily: i64,
    token_limit: i64,
    total_limit: i64,
    cost: i64,
    reward_limit: usize,
    harvest: Reward,
    farm: BTreeMap<i64, i64>,
    buffs: Vec<String>,
    areas: BTreeMap<String, Area>,
}

#[derive(Deserialize)]
struct Area {
    stage: String,
    reward: Reward,
    missions: Vec<Mission>,
}

#[derive(Deserialize)]
struct Mission {
    id: String,
    stage: String,
    zone: bool,
    rate: i64,
    rewards: Vec<Reward>,
    buffs: Vec<String>,
}

#[derive(Deserialize)]
struct Reward(String, i64, String);

impl Reward {
    fn bundle(&self, multiplier: i64) -> RewardBundle {
        RewardBundle::new(&self.0, self.1 * multiplier, &self.2)
    }
}

static DATA: LazyLock<BTreeMap<String, Investigation>> = LazyLock::new(|| {
    dtnext_json::from_str(include_str!("../../../../../data/act25side/investigation.json"))
        .expect("孤星专项调查数据无效")
});

#[derive(Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
struct Progress {
    investigative_token: i64,
    act_coin: i64,
    daily_token_refresh: bool,
    #[serde(deserialize_with = "default_on_null")]
    areas: BTreeMap<String, AreaProgress>,
    #[serde(deserialize_with = "default_on_null")]
    favor_list: Vec<String>,
    #[serde(deserialize_with = "default_on_null")]
    incremenal_game: harvest::Harvest,
    token_recv_cnt: i64,
    #[serde(deserialize_with = "default_on_null")]
    buff: Vec<String>,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
struct AreaProgress {
    #[serde(deserialize_with = "default_on_null")]
    missions: BTreeMap<String, MissionProgress>,
    mission_id: Option<String>,
    last_fin_mission_id: Option<String>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct MissionProgress {
    state: i64,
    #[serde(deserialize_with = "default_on_null")]
    progress: Counter,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Counter {
    target: i64,
    value: i64,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
struct Private {
    token_day: Option<i64>,
    farm: harvest::Farm,
}

#[derive(Deserialize, Serialize)]
struct ActiveMissions {
    edition: String,
    missions: BTreeMap<String, String>,
}

pub enum Command {
    DailyRefresh,
    Harvest,
    Investigate(String),
    FinishInvestigation(String),
}

#[derive(Default)]
pub struct Response {
    pub token_delta: i64,
    pub reach_recv_max: bool,
    pub items: Vec<GrantedItem>,
    pub additional_items: Vec<GrantedItem>,
}

fn load<T: for<'a> Deserialize<'a> + Default>(value: Option<Value>) -> Result<T, RuleError> {
    match value.filter(|value| !value.is_null()) {
        Some(value) => serde_json::from_value(value)
            .map_err(|error| RuleError::internal(format!("孤星存档无效：{error}"))),
        None => Ok(T::default()),
    }
}

fn default_on_null<'a, D, T>(source: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'a>,
    T: Deserialize<'a> + Default,
{
    Ok(Option::<T>::deserialize(source)?.unwrap_or_default())
}

fn saved_path(edition: &str) -> [&str; 3] {
    ["activity", KIND, edition]
}

fn limit_reached(progress: &Progress, data: &Investigation) -> bool {
    progress.token_recv_cnt >= data.total_limit
        || data.areas.iter().all(|(id, area)| {
            progress.areas.get(id).is_some_and(|saved| {
                area.missions.last().is_some_and(|last| {
                    saved.mission_id.as_deref() == Some(last.id.as_str())
                        || saved
                            .missions
                            .get(&last.id)
                            .is_some_and(|mission| mission.state == CLAIMED)
                })
            })
        })
}

fn sync(
    state: &mut PlayerState,
    edition: &str,
    data: &Investigation,
    now: i64,
) -> Result<(Progress, Private, Vec<Value>), RuleError> {
    let mut progress: Progress = load(state.get(&saved_path(edition)))?;
    if !state.contains(&["activity", KIND, edition, "actCoin"]) {
        progress.act_coin = progress
            .extra
            .get("coin")
            .and_then(Value::as_i64)
            .unwrap_or(0);
    }
    let mut private: Private = load(ext_get(state, &["act25side", edition]))?;
    let rerun = edition == content::RERUN;
    let playing = now <= data.end;
    let unlocked = cleared(state, ENTRY);
    let mut push = Vec::new();
    if unlocked {
        let farm = &mut progress.incremenal_game;
        harvest::advance(farm, &mut private.farm, data, now);
        if playing {
            if farm.prepared_rate < 0 {
                harvest::prepare(farm, &mut private.farm, 0, now);
            }
            for (id, area) in &data.areas {
                if !progress.areas.contains_key(id) && (rerun || cleared(state, &area.stage)) {
                    progress.areas.insert(id.clone(), AreaProgress::default());
                    farm.additional_harvest += area.reward.1;
                    push.push(json!({
                        "path": "act25sideUnlockArea",
                        "payload": {"activityId": edition, "areaId": id},
                    }));
                }
            }
        }
    }
    if rerun && progress.buff != data.buffs {
        progress.buff.clone_from(&data.buffs);
    }
    if progress.favor_list.is_empty() {
        progress.favor_list = content::FAVOR_CHARACTERS.map(str::to_owned).to_vec();
    }
    progress.daily_token_refresh = playing
        && unlocked
        && !limit_reached(&progress, data)
        && private
            .token_day
            .is_none_or(|day| day < latest_game_day_start(now));
    Ok((progress, private, push))
}

fn save(
    state: &mut PlayerState,
    edition: &str,
    data: &Investigation,
    mut progress: Progress,
    private: Private,
) -> Result<(), RuleError> {
    harvest::project(&mut progress.incremenal_game, &private.farm, data);
    let visible = json!(progress);
    if state.get(&saved_path(edition)).as_ref() != Some(&visible) {
        state.set_value(&saved_path(edition), visible)?;
    }
    let internal = json!(private);
    let path = ["act25side", edition];
    if ext_get(state, &path).as_ref() != Some(&internal) {
        ext_set(state, &path, internal)?;
    }
    economy::sync_currency(state, edition)
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    content::seed_stage_entries(state, package, now)?;
    crate::activities::missions::refresh_lone_trail(state, package, now)?;
    let Some(edition) = content::edition_at(package, now, true) else {
        return Ok(());
    };
    let data = &DATA[edition];
    let (progress, private, _) = sync(state, edition, data, now)?;
    save(state, edition, data, progress, private)
}

pub fn execute(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    edition: &str,
    command: Command,
) -> Result<Response, RuleError> {
    if content::edition_at(package, now, true) != Some(edition) || !cleared(state, ENTRY) {
        return Err(RuleError::bad_request("专项调查尚未开放"));
    }
    let data = &DATA[edition];
    let (mut progress, mut private, _) = sync(state, edition, data, now)?;
    let mut response = Response::default();
    let claimed = matches!(command, Command::FinishInvestigation(_));
    match command {
        Command::DailyRefresh => {
            if progress.daily_token_refresh {
                let delta = data
                    .daily
                    .min(data.token_limit - progress.investigative_token)
                    .min(data.total_limit - progress.token_recv_cnt)
                    .max(0);
                progress.investigative_token += delta;
                progress.token_recv_cnt += delta;
                private.token_day = Some(latest_game_day_start(now));
                progress.daily_token_refresh = false;
                response.token_delta = delta;
            }
            response.reach_recv_max = limit_reached(&progress, data);
        }
        Command::Harvest => {
            let (count, additional) = harvest::collect(&mut progress.incremenal_game, now);
            response.items =
                crate::grant_rewards(state, Some(package), now, &[data.harvest.bundle(count)])?;
            response.additional_items = crate::grant_rewards(
                state,
                Some(package),
                now,
                &[data.harvest.bundle(additional)],
            )?;
        }
        Command::Investigate(id) => {
            if now > data.end || progress.investigative_token < data.cost {
                return Err(RuleError::bad_request("授权调查许可不足或作战已结束"));
            }
            let Some(area) = progress.areas.get_mut(&id) else {
                return Err(RuleError::bad_request("调查区域尚未开放"));
            };
            let Some(mission) = data
                .areas
                .get(&id)
                .and_then(|area_data| {
                    area_data.missions.iter().find(|mission| {
                        area.missions
                            .get(&mission.id)
                            .is_none_or(|entry| entry.state != CLAIMED)
                    })
                })
                .filter(|_| area.mission_id.as_deref().is_none_or(str::is_empty))
            else {
                return Err(RuleError::bad_request("没有可接取的调查委托"));
            };
            area.mission_id = Some(mission.id.clone());
            area.missions.insert(
                mission.id.clone(),
                MissionProgress {
                    state: DOING,
                    progress: Counter {
                        target: objectives::target(mission),
                        value: 0,
                    },
                },
            );
            progress.investigative_token -= data.cost;
        }
        Command::FinishInvestigation(id) => {
            let Some(area) = progress.areas.get_mut(&id) else {
                return Err(RuleError::bad_request("调查区域尚未开放"));
            };
            let Some(mission) = data
                .areas
                .get(&id)
                .and_then(|area_data| {
                    let active = area.mission_id.as_deref()?;
                    area_data
                        .missions
                        .iter()
                        .find(|mission| mission.id == active)
                })
                .filter(|mission| {
                    area.missions
                        .get(&mission.id)
                        .is_some_and(|entry| entry.state == FINISHED)
                })
            else {
                return Err(RuleError::bad_request("调查委托尚未完成或已领奖"));
            };
            let rewards: Vec<_> = mission
                .rewards
                .iter()
                .map(|reward| reward.bundle(1))
                .collect();
            response.items = crate::grant_rewards(state, Some(package), now, &rewards)?;
            area.missions
                .get_mut(&mission.id)
                .expect("finished mission")
                .state = CLAIMED;
            area.last_fin_mission_id = area.mission_id.take();
            for buff in &mission.buffs {
                if !progress.buff.contains(buff) {
                    progress.buff.push(buff.clone());
                }
            }
        }
    }
    save(state, edition, data, progress, private)?;
    if claimed {
        settle_activity_medals(state, package, now, ActivityScope::LoneTrail)?;
    }
    Ok(response)
}

pub(crate) fn prepare_battle(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage: &str,
) -> Result<(), RuleError> {
    if !content::stage_belongs(stage) {
        return Ok(());
    }
    let Some(edition) = content::edition_at(package, now, false) else {
        return Ok(());
    };
    let progress: Progress = load(state.get(&saved_path(edition)))?;
    let missions: BTreeMap<_, _> = progress
        .areas
        .into_iter()
        .filter_map(|(id, area)| {
            let mission = area.mission_id?;
            (area.missions.get(&mission)?.state == DOING).then_some((id, mission))
        })
        .collect();
    if missions.is_empty() {
        return Ok(());
    }
    ext_set(
        state,
        &PENDING,
        json!(ActiveMissions {
            edition: edition.to_owned(),
            missions
        }),
    )?;
    Ok(())
}

pub(crate) fn on_stage_clear(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage: &str,
) -> Result<Vec<Value>, RuleError> {
    if !content::stage_belongs(stage) {
        return Ok(Vec::new());
    }
    content::seed_stage_entries(state, package, now)?;
    let Some(edition) = content::edition_at(package, now, true) else {
        return Ok(Vec::new());
    };
    let data = &DATA[edition];
    let (progress, private, push) = sync(state, edition, data, now)?;
    save(state, edition, data, progress, private)?;
    Ok(push)
}

pub(crate) fn settle_battle(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage: &str,
    rank: i64,
    stats: &Value,
) -> Result<(), RuleError> {
    let Some(active) = ext_get(state, &PENDING) else {
        return Ok(());
    };
    let active: ActiveMissions = serde_json::from_value(active)
        .map_err(|error| RuleError::internal(format!("孤星开战记录无效：{error}")))?;
    if rank < 2 || content::edition_at(package, now, true) != Some(active.edition.as_str()) {
        return Ok(());
    }
    let data = &DATA[&active.edition];
    let (mut progress, mut private, _) = sync(state, &active.edition, data, now)?;
    for (id, mission_id) in active.missions {
        let Some(mission) = data.areas.get(&id).and_then(|area| {
            area.missions
                .iter()
                .find(|mission| mission.id == mission_id)
        }) else {
            continue;
        };
        let Some(entry) = progress
            .areas
            .get_mut(&id)
            .and_then(|area| {
                (area.mission_id.as_deref() == Some(&mission_id))
                    .then(|| area.missions.get_mut(&mission_id))
                    .flatten()
            })
            .filter(|entry| entry.state == DOING)
        else {
            continue;
        };
        if objectives::matches(mission, stage, rank, stats) {
            entry.progress.target = objectives::target(mission);
            entry.progress.value = (entry.progress.value + 1).min(entry.progress.target);
            if entry.progress.value >= entry.progress.target {
                entry.state = FINISHED;
                let farm = &mut progress.incremenal_game;
                harvest::prepare(
                    farm,
                    &mut private.farm,
                    farm.prepared_rate + mission.rate,
                    now,
                );
            }
        }
    }
    save(state, &active.edition, data, progress, private)
}

pub(crate) fn completed_areas(state: &mut PlayerState, edition: &str) -> i64 {
    let Some(data) = DATA.get(edition) else {
        return 0;
    };
    let Some(progress) = state.get(&saved_path(edition)) else {
        return 0;
    };
    data.areas
        .iter()
        .filter(|(id, area)| {
            area.missions.last().is_some_and(|last| {
                progress["areas"][id.as_str()]["missions"][last.id.as_str()]["state"] == CLAIMED
            })
        })
        .count() as i64
}
