mod events;
mod journey;
mod missions;

use events::select_event;
pub use events::EventResult;
use journey::{next_stage, select_target, settle, start_game};
use missions::claim;

use dtnext_rules_core::str_list;
use dtnext_rules_core::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use dtnext_rules_core::activity::stage_cleared;
use dtnext_rules_core::tables::ACTIVITY_TABLE;
use serde::{Deserialize, Serialize};
use crate::{
    activity_checkin::year5, fifth_anniv::{check_open, Rewards}, grant::grant_rewards,
    random::next_u64, RewardBundle, PlayerEdit, RuleError,
};

const PATH: &[&str] = &["mainline", "explore"];
const FIRST_STAGE: &str = "stage_0";
const READY: i64 = 2;
const CLAIMED: i64 = 3;
const HERITAGE_MAX: i64 = 50;
const ABILITY_MAX: i64 = 999;
const ABILITIES: [&str; 3] = ["TEAMVALUE_1", "TEAMVALUE_2", "TEAMVALUE_3"];

type AbilityValues = BTreeMap<String, i64>;

#[derive(Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
struct Explore {
    game: Option<Game>,
    outer: Outer,
}

#[derive(Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
struct Outer {
    is_open: bool,
    last_game_result: Option<GameResult>,
    history_paths: Vec<HistoryPath>,
    mission: BTreeMap<String, Mission>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct GameResult {
    group_id: String,
    group_code: String,
    heritage_abilities: AbilityValues,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
struct HistoryPath {
    success: bool,
    path: DisplayMap,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
struct Mission {
    state: i64,
    progress: [i64; 2],
}

impl Mission {
    fn complete(&self) -> bool {
        self.progress[1] > 0 && self.progress[0] >= self.progress[1]
    }
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
struct Game {
    state: RunState,
    map: RunMap,
    log: RunLog,
    node: Node,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct RunState {
    abilities: AbilityValues,
    group_id: String,
    group_code: String,
    state: Phase,
    targets: Vec<String>,
    stage_id: String,
    next_stage_id: Option<String>,
    stage_node_index: usize,
    #[serde(alias = "broadCast")]
    broadcast: Vec<String>,
    block_stage_id: Option<String>,
    start_ts: i64,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum Phase {
    None,
    Win,
    FinishNode,
    Blocking,
    WaitConfirm,
    Fail,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
struct RunMap {
    display: DisplayMap,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct DisplayMap {
    node_seed: u32,
    path_seed: u32,
    control_points: Vec<ControlPoint>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct ControlPoint {
    stage_id: String,
    pos: Position,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
struct Position {
    x: f64,
    y: f64,
}

#[derive(Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct RunLog {
    pass_events: Vec<String>,
    pass_targets: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
struct Node {
    #[serde(rename = "type")]
    kind: NodeKind,
    event: Option<EventNode>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum NodeKind {
    None,
    Check,
    Event,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
struct EventNode {
    events: Vec<String>,
    choices: Vec<Choice>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Choice {
    event_id: String,
    choice_id: String,
    abilities_delta: AbilityValues,
    abilities_condition: AbilityValues,
    success_rate: f64,
}

struct Content<'a> {
    groups: BTreeMap<String, Record<'a>>,
    stages: BTreeMap<String, Record<'a>>,
    targets: BTreeMap<String, Record<'a>>,
    events: BTreeMap<String, Record<'a>>,
    choices: BTreeMap<String, Record<'a>>,
    broadcasts: BTreeMap<String, Record<'a>>,
    missions: BTreeMap<String, Record<'a>>,
    history_limit: usize,
}

impl<'a> Content<'a> {
    fn read(package: &'a Package) -> Option<Self> {
        let row = package
            .root(ACTIVITY_TABLE)?
            .table("FifthAnnivExploreData")?;
        Some(Self {
            groups: records(&row, "ExploreGroupData")?,
            stages: records(&row, "ExploreStageData")?,
            targets: records(&row, "ExploreTargetData")?,
            events: records(&row, "ExploreEventData")?,
            choices: records(&row, "ExploreChoiceData")?,
            broadcasts: records(&row, "BroadcastData")?,
            missions: records(&row, "MissionData")?,
            history_limit: row
                .table("ExploreConst")?
                .i64("PrevRecordNum")?
                .try_into()
                .ok()?,
        })
    }
}

fn records<'a>(row: &Record<'a>, name: &str) -> Option<BTreeMap<String, Record<'a>>> {
    let rows = row.list(name)?;
    (0..rows.len())
        .map(|index| {
            let row = rows.table(index)?;
            Some((row.str("Key")?.to_owned(), row.table("Value")?))
        })
        .collect()
}

fn values(row: &Record<'_>, name: &str) -> RuleResult<AbilityValues> {
    let rows = row.list(name).or_internal("隐秘战线能力表缺失")?;
    let mut result = AbilityValues::new();
    for index in 0..rows.len() {
        let entry = rows.table(index).or_internal("隐秘战线能力条目无效")?;
        result.insert(entry.require_str("Key")?.to_owned(), entry.require_i64("Value")?);
    }
    Ok(result)
}

fn load(state: &mut PlayerState) -> RuleResult<Explore> {
    let data = some_or!(state.get(PATH).filter(|data| !data.is_null()), return Ok(Explore::default()));
    serde_json::from_value(data)
        .map_err(|err| RuleError::internal(format!("隐秘战线存档无效：{err}")))
}

fn store(state: &mut PlayerState, explore: Explore) -> RuleResult {
    let value = serde_json::to_value(explore)
        .map_err(|err| RuleError::internal(format!("隐秘战线写档失败：{err}")))?;
    state.set_value(PATH, value)?;
    Ok(())
}

fn passed(state: &mut PlayerState, stage_id: &str) -> bool {
    if let Some(suffix) = stage_id.strip_prefix("easy_14-") {
        return ["easy_14-", "main_14-", "tough_14-"]
            .into_iter()
            .any(|prefix| stage_cleared(state, &format!("{prefix}{suffix}")));
    }
    stage_cleared(state, stage_id)
}

fn refresh_explore(
    explore: &mut Explore,
    state: &mut PlayerState,
    content: &Content<'_>,
    chapter_ready: bool,
) -> RuleResult<bool> {
    let mut changed = false;
    if chapter_ready && passed(state, "easy_14-04") && !explore.outer.is_open {
        explore.outer.is_open = true;
        crate::system_push::enqueue(state, "exploreUnlock", json!({}))?;
        changed = true;
    }
    for (id, row) in &content.missions {
        if !explore.outer.mission.contains_key(id) {
            let goal = row
                .i64("ProgressUpLimit").filter(|goal| *goal > 0).or_internal("战线任务配置缺少进度上限")?;
            explore.outer.mission.insert(
                id.clone(),
                Mission {
                    state: READY,
                    progress: [0, goal],
                },
            );
            changed = true;
        }
    }
    if let Some(game) = explore.game.as_mut().filter(|game| {
        chapter_ready
            && game.state.state == Phase::Blocking
            && game
                .state
                .block_stage_id
                .as_deref()
                .is_some_and(|id| passed(state, id))
    }) {
        let mut seed = u64::from(game.map.display.node_seed);
        next_stage(game, state, content, &mut seed)?;
        changed = true;
    }
    Ok(changed)
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    let content = some_or!(Content::read(package), return Ok(()));
    let chapter_ready = year5::chapter_ready(state, package, now);
    let mut explore = load(state)?;
    if refresh_explore(&mut explore, state, &content, chapter_ready)? {
        store(state, explore)?;
    }
    Ok(())
}

pub fn completed_missions(state: &mut PlayerState, package: &Package) -> usize {
    let content = some_or!(Content::read(package), return 0);
    let Ok(explore) = load(state) else { return 0 };
    content
        .missions
        .keys()
        .filter(|id| {
            explore
                .outer
                .mission
                .get(*id)
                .is_some_and(Mission::complete)
        })
        .count()
}

fn update_explore<T>(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    claiming: bool,
    action: impl FnOnce(&mut Explore, &mut PlayerState, &Content<'_>) -> RuleResult<T>,
) -> RuleResult<T> {
    let state = player.state;
    let chapter_ready = check_open(state, package, now, claiming)?;
    let content = Content::read(package).or_internal("隐秘战线配置缺失")?;
    let mut draft = state.fork();
    let mut explore = load(&mut draft)?;
    refresh_explore(&mut explore, &mut draft, &content, chapter_ready)?;
    RuleError::reject_if(!explore.outer.is_open, "隐秘战线尚未开放")?;
    let outcome = action(&mut explore, &mut draft, &content)?;
    store(&mut draft, explore)?;
    *state = draft;
    super::archive::refresh(state, package, now)?;
    Ok(outcome)
}

pub struct ExploreInit {
    pub group_id: String,
    pub heritage: bool,
}

pub fn explore_init(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: ExploreInit,
    mut seed: u64,
) -> RuleResult {
    update_explore(player, package, now, false, |explore, _, content| {
        RuleError::reject_if(explore.game.is_some(), "请先结束当前隐秘战线行动")?;
        explore.game = Some(start_game(
            &explore.outer,
            content,
            &command.group_id,
            command.heritage,
            now,
            &mut seed,
        )?);
        Ok(())
    })
}

pub struct ExploreEvent {
    pub index: i64,
}

pub fn explore_event(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: ExploreEvent,
    mut seed: u64,
) -> RuleResult<EventResult> {
    update_explore(player, package, now, false, |explore, _, content| {
        select_event(explore, content, command.index as usize, &mut seed)
    })
}

pub struct ExploreTarget {
    pub index: i64,
}

pub fn explore_target(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: ExploreTarget,
) -> RuleResult {
    update_explore(player, package, now, false, |explore, state, content| {
        select_target(explore, state, content, command.index as usize)
    })
}

pub struct ExplorePass {}

pub fn explore_pass(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    _: ExplorePass,
    mut seed: u64,
) -> RuleResult {
    update_explore(player, package, now, false, |explore, state, content| {
        let game = explore.game.as_mut().or_bad_request("隐秘战线尚未开始")?;
        if game.state.state == Phase::WaitConfirm {
            next_stage(game, state, content, &mut seed)?;
        }
        Ok(())
    })
}

pub struct ExploreSettle {}

pub fn explore_settle(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    _: ExploreSettle,
) -> RuleResult {
    update_explore(player, package, now, false, |explore, _, content| settle(explore, content))
}

pub struct ExploreGiveUp {}

pub fn explore_give_up(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    _: ExploreGiveUp,
) -> RuleResult {
    update_explore(player, package, now, false, |explore, _, _| {
        explore.game = None;
        Ok(())
    })
}

pub struct ExploreSingle {
    pub id: String,
}

pub fn explore_single(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: ExploreSingle,
) -> RuleResult<Rewards<RewardBundle>> {
    update_explore(player, package, now, true, |explore, state, content| {
        let reward = claim(state, package, now, &mut explore.outer, content, &[command.id])?;
        Ok(Rewards { reward })
    })
}

pub struct ExploreAll {
    pub id_list: Vec<String>,
}

pub fn explore_all(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: ExploreAll,
) -> RuleResult<Rewards<RewardBundle>> {
    update_explore(player, package, now, true, |explore, state, content| {
        RuleError::reject_if(command.id_list.len() > content.missions.len(), "战线任务 ID 列表无效")?;
        let reward = claim(state, package, now, &mut explore.outer, content, &command.id_list)?;
        Ok(Rewards { reward })
    })
}
