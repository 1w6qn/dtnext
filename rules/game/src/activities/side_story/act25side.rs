use crate::activities::shared::medals::ActivityScope;
use crate::medal_progress::settle_activity_medals;
use crate::activities::shared::side_story::stage_cleared as cleared;
use crate::ext::{ext_get, ext_set};
use crate::reset::latest_game_day_start;
use crate::PlayerEdit;
use dtnext_data::record::{key_values, strings};
use dtnext_rules_core::activity::{tables::{detail_entries, verified_basic}, window::validated_times};
use dtnext_rules_core::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

mod production;
pub use production::content;
use production::economy;
use production::harvest;
mod objectives;

pub(crate) use economy::{coin_mirror, grant_currency};

pub(crate) const KIND: &str = "TYPE_ACT25SIDE";
const ENTRY: &str = "act25side_tr01";
const DOING: i64 = 0;
const FINISHED: i64 = 1;
const CLAIMED: i64 = 2;
const PENDING: [&str; 3] = ["battle", "pendingBattle", "loneTrailInvestigation"];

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

struct Area {
    stage: String,
    reward: Reward,
    missions: Vec<Mission>,
}

struct Mission {
    id: String,
    stage: String,
    zone: bool,
    rate: i64,
    rewards: Vec<Reward>,
    buffs: Vec<String>,
}

struct Reward(String, i64, String);

impl Reward {
    fn bundle(&self, multiplier: i64) -> RewardBundle {
        RewardBundle::new(&self.0, self.1 * multiplier, &self.2)
    }
}

struct InvestigationTables(BTreeMap<String, Investigation>);

fn tables(package: &Package) -> Arc<InvestigationTables> {
    package.cached_projection(|| {
        let mut seen = BTreeSet::new();
        let mut editions = BTreeMap::new();
        for (id, row) in detail_entries(package, "TypeAct25SideData") {
            if !seen.insert(id) {
                editions.remove(id);
            } else if let Some(investigation) = investigation(package, id, row) {
                editions.insert(id.to_owned(), investigation);
            }
        }
        InvestigationTables(editions)
    })
}

fn investigation(package: &Package, id: &str, row: Record<'_>) -> Option<Investigation> {
    let (_, end, _) = validated_times(verified_basic(package, id, KIND)?)?;
    let constants = row.table("ConstData")?;
    let positive = |name| constants.i64(name).filter(|n| *n > 0);
    let read_reward = |item: Record<'_>| {
        let id = item.nonempty_str("Id")?;
        let count = item.i64("Count").filter(|n| *n > 0)?;
        let ty = package.enum_name(dtnext_rules_core::reward::ITEM_TYPE_ENUM, item.i64("Type")?)?;
        Some(Reward(id.to_owned(), count, ty.to_owned()))
    };
    let mut farm = BTreeMap::new();
    for entry in row.list("FarmList")?.records() {
        let rate = entry.i64("Transform")?;
        let duration = entry.i64("UnitTime")?;
        if (rate == -1 && duration != 0) || (rate != -1 && (rate < 0 || duration <= 0))
            || farm.insert(rate, duration).is_some()
        {
            return None;
        }
    }
    if !farm.contains_key(&0) || !farm.contains_key(&-1) {
        return None;
    }
    let buffs: Vec<String> = key_values(Some(row.list("BattlePerformanceData")?))
        .map(|(id, _)| id.to_owned()).collect();
    let mut by_area = BTreeMap::<_, Vec<_>>::new();
    for (id, mission) in key_values(Some(row.list("AreaMissionData")?)) {
        let area = mission.nonempty_str("AreaId")?;
        let order = mission.i64("SortId").filter(|n| *n > 0)?;
        let previous = mission.nonempty_str("PreposedMissionId");
        let zone = mission.bool("IsZone")?;
        let stage = mission.str("StageId")?;
        if !zone && stage.is_empty() {
            return None;
        }
        let rewards = mission.list("Rewards")?.records().map(read_reward).collect::<Option<_>>()?;
        let tech = strings(mission.list("ArchiveItems"))
            .filter(|id| buffs.iter().any(|buff| buff.as_str() == *id)).map(str::to_owned).collect();
        by_area.entry(area).or_default().push((order, previous, Mission {
            id: id.to_owned(),
            stage: stage.to_owned(),
            zone,
            rate: mission.i64("Transform").filter(|rate| *rate >= 0)?,
            rewards,
            buffs: tech,
        }));
    }
    let mut areas = BTreeMap::new();
    for (id, area) in key_values(Some(row.list("AreaInfoData")?)) {
        let mut missions = by_area.remove(id)?;
        missions.sort_unstable_by_key(|(order, _, _)| *order);
        if missions.first()?.1.is_some()
            || missions.windows(2).any(|pair| pair[0].0 == pair[1].0 || pair[1].1 != Some(pair[0].2.id.as_str()))
            || area.nonempty_str("FinalId")? != missions.last()?.2.id
        {
            return None;
        }
        let reward = read_reward(area.table("Reward")?)?;
        areas.insert(id.to_owned(), Area {
            stage: area.nonempty_str("PreposedStage")?.to_owned(),
            reward,
            missions: missions.into_iter().map(|(_, _, mission)| mission).collect(),
        });
    }
    if areas.is_empty() || !by_area.is_empty() {
        return None;
    }
    Some(Investigation {
        end,
        daily: positive("GetDailyCount")?,
        token_limit: positive("CostLimit")?,
        total_limit: positive("CostCountLimit")?,
        cost: positive("CostCount")?,
        reward_limit: usize::try_from(positive("RewardLimit")?).ok()?,
        harvest: read_reward(constants.table("HarvestReward")?)?,
        farm,
        buffs,
        areas,
    })
}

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

pub struct DailyRefresh {
    pub act_id: String,
}

pub struct DailyTokens {
    pub token_delta: i64,
    pub reach_recv_max: bool,
}

pub struct Harvest {
    pub act_id: String,
}

pub struct HarvestRewards {
    pub items: Vec<RewardBundle>,
    pub additional_items: Vec<RewardBundle>,
}

pub struct Investigate {
    pub act_id: String,
    pub area_id: String,
}

pub struct FinishInvestigation {
    pub act_id: String,
    pub area_id: String,
}

pub struct InvestigationRewards {
    pub items: Vec<RewardBundle>,
}

fn load<T: for<'a> Deserialize<'a> + Default>(value: Option<Value>) -> RuleResult<T> {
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
) -> RuleResult<(Progress, Private, Vec<Value>)> {
    let mut progress: Progress = load(state.get(&saved_path(edition)))?;
    if !state.contains(&["activity", KIND, edition, "actCoin"]) {
        progress.act_coin = progress
            .extra.field_i64("coin")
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
) -> RuleResult {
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

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    content::seed_stage_entries(state, package, now)?;
    crate::activities::missions::refresh_lone_trail(state, package, now)?;
    let edition = some_or!(content::edition_at(package, now, true), return Ok(()));
    let tables = tables(package);
    let data = some_or!(tables.0.get(edition), return Ok(()));
    let (progress, private, _) = sync(state, edition, data, now)?;
    save(state, edition, data, progress, private)
}

fn update<T>(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    edition: &str,
    apply: impl FnOnce(&mut PlayerState, &Investigation, &mut Progress, &mut Private) -> RuleResult<T>,
) -> RuleResult<T> {
    if content::edition_at(package, now, true) != Some(edition) || !cleared(state, ENTRY) {
        return Err(RuleError::bad_request("专项调查尚未开放"));
    }
    let tables = tables(package);
    let data = tables.0.get(edition).or_bad_request("当前内容包缺少孤星专项调查表")?;
    let (mut progress, mut private, _) = sync(state, edition, data, now)?;
    let outcome = apply(state, data, &mut progress, &mut private)?;
    save(state, edition, data, progress, private)?;
    Ok(outcome)
}

pub fn daily_refresh(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: DailyRefresh,
) -> RuleResult<DailyTokens> {
    update(player.state, package, now, &command.act_id, |_, data, progress, private| {
        let token_delta = if progress.daily_token_refresh {
            let delta = data
                .daily
                .min(data.token_limit - progress.investigative_token)
                .min(data.total_limit - progress.token_recv_cnt)
                .max(0);
            progress.investigative_token += delta;
            progress.token_recv_cnt += delta;
            private.token_day = Some(latest_game_day_start(now));
            progress.daily_token_refresh = false;
            delta
        } else {
            0
        };
        Ok(DailyTokens { token_delta, reach_recv_max: limit_reached(progress, data) })
    })
}

pub fn harvest(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: Harvest,
) -> RuleResult<HarvestRewards> {
    update(player.state, package, now, &command.act_id, |state, data, progress, _| {
        let (count, additional) = harvest::collect(&mut progress.incremenal_game, now);
        let items =
            crate::grant_rewards(state, Some(package), now, &[data.harvest.bundle(count)])?;
        let additional_items = crate::grant_rewards(
            state,
            Some(package),
            now,
            &[data.harvest.bundle(additional)],
        )?;
        Ok(HarvestRewards { items, additional_items })
    })
}

pub fn investigate(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: Investigate,
) -> RuleResult {
    update(player.state, package, now, &command.act_id, |_, data, progress, _| {
        RuleError::reject_if(now > data.end || progress.investigative_token < data.cost, "授权调查许可不足或作战已结束")?;
        let area = progress.areas.get_mut(&command.area_id).or_bad_request("调查区域尚未开放")?;
        let mission = data
            .areas
            .get(&command.area_id)
            .and_then(|area_data| {
                area_data.missions.iter().find(|mission| {
                    area.missions
                        .get(&mission.id)
                        .is_none_or(|entry| entry.state != CLAIMED)
                })
            })
            .filter(|_| area.mission_id.as_deref().is_none_or(str::is_empty))
            .or_bad_request("没有可接取的调查委托")?;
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
        Ok(())
    })
}

pub fn finish_investigation(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: FinishInvestigation,
) -> RuleResult<InvestigationRewards> {
    let state = player.state;
    let items = update(state, package, now, &command.act_id, |state, data, progress, _| {
        let area = progress.areas.get_mut(&command.area_id).or_bad_request("调查区域尚未开放")?;
        let mission = data
            .areas
            .get(&command.area_id)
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
            }).or_bad_request("调查委托尚未完成或已领奖")?;
        let rewards: Vec<_> = mission
            .rewards
            .iter()
            .map(|reward| reward.bundle(1))
            .collect();
        let items = crate::grant_rewards(state, Some(package), now, &rewards)?;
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
        Ok(items)
    })?;
    settle_activity_medals(state, package, now, ActivityScope::LoneTrail)?;
    Ok(InvestigationRewards { items })
}

pub(crate) fn prepare_battle(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage: &str,
) -> RuleResult {
    if !content::stage_belongs(stage) {
        return Ok(());
    }
    let edition = some_or!(content::edition_at(package, now, false), return Ok(()));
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
) -> RuleResult<Vec<Value>> {
    if !content::stage_belongs(stage) {
        return Ok(Vec::new());
    }
    content::seed_stage_entries(state, package, now)?;
    let edition = some_or!(content::edition_at(package, now, true), return Ok(Vec::new()));
    let tables = tables(package);
    let data = some_or!(tables.0.get(edition), return Ok(Vec::new()));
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
    runs: i64,
) -> RuleResult {
    let active = some_or!(ext_get(state, &PENDING), return Ok(()));
    let active: ActiveMissions = serde_json::from_value(active)
        .map_err(|error| RuleError::internal(format!("孤星开战记录无效：{error}")))?;
    if !rank_passed(rank) || content::edition_at(package, now, true) != Some(active.edition.as_str()) {
        return Ok(());
    }
    let tables = tables(package);
    let data = some_or!(tables.0.get(&active.edition), return Ok(()));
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
            entry.progress.value = entry.progress.value.saturating_add(runs).min(entry.progress.target);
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

pub(crate) fn completed_areas(state: &mut PlayerState, package: &Package, edition: &str) -> i64 {
    let tables = tables(package);
    let data = some_or!(tables.0.get(edition), return 0);
    let areas = some_or!(state.object_row(&["activity", KIND, edition, "areas"]), return 0);
    data.areas
        .iter()
        .filter(|(id, area)| {
            area.missions.last().is_some_and(|last| {
                areas.member(id)
                    .and_then(|row| row.member("missions"))
                    .and_then(|missions| missions.member(&last.id))
                    .and_then(|mission| mission.get_i64("state")) == Some(CLAIMED)
            })
        })
        .count() as i64
}

pub(crate) mod mission_rules {
    use dtnext_rules_core::prelude::*;
    use crate::activities::missions::*;
    use crate::act25side::content::{self, ORIGINAL, RERUN};

    pub fn refresh_lone_trail(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
        let edition = some_or!(content::edition_at(pkg, now, true), return Ok(()));
        if !content::main_entry_cleared(state) {
            return Ok(());
        }
        stage::clear::ClearRule::LoneTrail.apply(state, pkg, edition, None)
    }

    pub(crate) fn record_lone_trail_battle(
        state: &mut PlayerState,
        pkg: &Package,
        started_at: i64,
        stage: &str,
        rank: i64,
        runs: i64,
    ) -> RuleResult {
        if !content::stage_belongs(stage) || !rank_passed(rank) {
            return Ok(());
        }
        let edition = some_or!(content::edition_at(pkg, started_at, false), return Ok(()));
        stage::clear::ClearRule::LoneTrail.apply(state, pkg, edition, Some((stage, rank, runs)))
    }

    pub(crate) fn claim_open(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        activity_id: &str,
    ) -> bool {
        content::edition_at(pkg, now, true) == Some(activity_id) && content::main_entry_cleared(state)
    }

    pub(crate) fn is_edition(id: &str) -> bool {
        matches!(id, ORIGINAL | RERUN)
    }
}
