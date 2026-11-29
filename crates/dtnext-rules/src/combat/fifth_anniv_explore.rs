//! EP14 隐秘战线。客户端可见的在局、任务及上一支小队保存在 mainline.explore。

use std::collections::{BTreeMap, BTreeSet};

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{
    activity_checkin::year5,
    grant::{grant_rewards, item_type_name, RewardBundle},
    random::next_u64,
    RuleError,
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
            .root_record("activity_table", "clz_Torappu_ActivityTable")?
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

fn values(row: &Record<'_>, name: &str) -> AbilityValues {
    row.list(name).map_or_else(BTreeMap::new, |rows| {
        (0..rows.len())
            .filter_map(|index| {
                let row = rows.table(index)?;
                Some((row.str("Key")?.to_owned(), row.i64("Value").unwrap_or(0)))
            })
            .collect()
    })
}

fn strings(row: &Record<'_>, name: &str) -> Vec<String> {
    row.list(name).map_or_else(Vec::new, |rows| {
        (0..rows.len())
            .filter_map(|index| rows.str(index).map(str::to_owned))
            .collect()
    })
}

fn load(state: &mut PlayerState) -> Result<Explore, RuleError> {
    let Some(data) = state.get(PATH).filter(|data| !data.is_null()) else {
        return Ok(Explore::default());
    };
    serde_json::from_value(data)
        .map_err(|err| RuleError::internal(format!("隐秘战线存档无效：{err}")))
}

fn store(state: &mut PlayerState, explore: Explore) -> Result<(), RuleError> {
    let value = serde_json::to_value(explore)
        .map_err(|err| RuleError::internal(format!("隐秘战线写档失败：{err}")))?;
    state.set_value(PATH, value)?;
    Ok(())
}

fn passed(state: &mut PlayerState, stage_id: &str) -> bool {
    if let Some(suffix) = stage_id.strip_prefix("easy_14-") {
        return ["easy_14-", "main_14-", "tough_14-"]
            .into_iter()
            .any(|prefix| {
                let id = format!("{prefix}{suffix}");
                state
                    .get_i64(&["dungeon", "stages", &id, "state"])
                    .unwrap_or(0)
                    >= 2
            });
    }
    state
        .get_i64(&["dungeon", "stages", stage_id, "state"])
        .unwrap_or(0)
        >= 2
}

fn refresh_explore(
    explore: &mut Explore,
    state: &mut PlayerState,
    content: &Content<'_>,
    chapter_ready: bool,
) -> Result<bool, RuleError> {
    let mut changed = false;
    if chapter_ready && passed(state, "easy_14-04") && !explore.outer.is_open {
        explore.outer.is_open = true;
        crate::system_push::enqueue(state, "exploreUnlock", json!({}))?;
        changed = true;
    }
    for (id, row) in &content.missions {
        if !explore.outer.mission.contains_key(id) {
            let goal = row
                .i64("ProgressUpLimit")
                .filter(|goal| *goal > 0)
                .ok_or_else(|| RuleError::internal("战线任务配置缺少进度上限"))?;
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

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    let Some(content) = Content::read(package) else {
        return Ok(());
    };
    let chapter_ready = year5::chapter_ready(state, package, now);
    let mut explore = load(state)?;
    if refresh_explore(&mut explore, state, &content, chapter_ready)? {
        store(state, explore)?;
    }
    Ok(())
}

pub fn completed_missions(state: &mut PlayerState, package: &Package) -> usize {
    let Some(content) = Content::read(package) else {
        return 0;
    };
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

fn ability_map(values: [i64; 3]) -> AbilityValues {
    ABILITIES
        .into_iter()
        .map(str::to_owned)
        .zip(values)
        .collect()
}

fn meets(abilities: &AbilityValues, required: &AbilityValues) -> bool {
    required
        .iter()
        .all(|(key, need)| abilities.get(key).copied().unwrap_or(0) >= *need)
}

fn target_available(content: &Content<'_>, game: &Game, id: &str) -> bool {
    content.targets.get(id).is_some_and(|target| {
        meets(&game.state.abilities, &values(target, "TargetValues"))
            && target
                .str("RequireEventId")
                .filter(|id| !id.is_empty())
                .is_none_or(|event| game.log.pass_events.iter().any(|id| id == event))
    })
}

fn targets(content: &Content<'_>, next: Option<&str>, previous: Option<&str>) -> Vec<String> {
    content
        .targets
        .iter()
        .filter(|(id, row)| {
            row.str("LinkStageId") == next
                && match previous {
                    Some("target_3_1") => {
                        matches!(id.as_str(), "target_4_1" | "target_4_2" | "target_4_3")
                    }
                    Some("target_3_2") => {
                        matches!(id.as_str(), "target_4_2" | "target_4_3" | "target_4_4")
                    }
                    Some("target_3_3") => {
                        matches!(id.as_str(), "target_4_3" | "target_4_4" | "target_4_5")
                    }
                    _ => true,
                }
        })
        .map(|(id, _)| id.clone())
        .collect()
}

fn update_broadcasts(game: &mut Game, content: &Content<'_>, rng: &mut u64) {
    let matching = content
        .broadcasts
        .iter()
        .filter(|(_, row)| {
            row.str("StageId") == Some(game.state.stage_id.as_str())
                && row.i64("EventCount").unwrap_or(0) == game.state.stage_node_index as i64
        })
        .map(|(id, _)| id)
        .collect::<Vec<_>>();
    if !matching.is_empty() {
        game.state
            .broadcast
            .push(matching[(next_u64(rng) % matching.len() as u64) as usize].clone());
    }
}

fn start_game(
    outer: &Outer,
    content: &Content<'_>,
    group_id: &str,
    heritage: bool,
    now: i64,
    rng: &mut u64,
) -> Result<Game, RuleError> {
    let group = content
        .groups
        .get(group_id)
        .ok_or_else(|| RuleError::bad_request("隐秘战线小队不存在"))?;
    let mut abilities = values(group, "InitialValues");
    if let Some(last) = outer.last_game_result.as_ref().filter(|_| heritage) {
        let specialty = group.i64("HeritageValueType").unwrap_or(0) as usize;
        let key = ABILITIES
            .get(specialty)
            .ok_or_else(|| RuleError::internal("隐秘战线专长配置无效"))?;
        let inherited = last
            .heritage_abilities
            .get(*key)
            .copied()
            .unwrap_or(0)
            .clamp(0, HERITAGE_MAX);
        *abilities.entry((*key).to_owned()).or_default() += inherited;
    }
    let stage = content
        .stages
        .get(FIRST_STAGE)
        .ok_or_else(|| RuleError::internal("隐秘战线起始阶段缺失"))?;
    let next = stage.str("NextStageId").map(str::to_owned);
    let group_code = format!(
        "{}-{:03X}",
        group.str("Code").unwrap_or_default(),
        next_u64(rng) % 4096
    );
    let points = content
        .stages
        .keys()
        .enumerate()
        .map(|(index, stage_id)| {
            let center = 48.0 + index as f64 * 74.0;
            let jitter = |rng: &mut u64| (next_u64(rng) % 6001) as f64 / 100.0 - 30.0;
            ControlPoint {
                stage_id: stage_id.clone(),
                pos: Position {
                    x: center + jitter(rng),
                    y: center + jitter(rng),
                },
            }
        })
        .collect();
    let mut game = Game {
        state: RunState {
            abilities,
            group_id: group_id.to_owned(),
            group_code,
            state: Phase::FinishNode,
            targets: targets(content, next.as_deref(), None),
            stage_id: FIRST_STAGE.to_owned(),
            next_stage_id: next,
            stage_node_index: 0,
            broadcast: Vec::new(),
            block_stage_id: None,
            start_ts: now,
        },
        map: RunMap {
            display: DisplayMap {
                node_seed: (next_u64(rng) & i32::MAX as u64) as u32,
                path_seed: (now.max(0) as u64 & i32::MAX as u64) as u32,
                control_points: points,
            },
        },
        log: RunLog::default(),
        node: Node {
            kind: NodeKind::None,
            event: None,
        },
    };
    update_broadcasts(&mut game, content, rng);
    game.node = event_node(content, &game, rng)?;
    Ok(game)
}

// 官表只有选项文案；首节点实测之外的属性变化按各阶段危机阈值拟合。
fn choice_values(id: &str, event_id: &str, stage: usize) -> (AbilityValues, AbilityValues) {
    let rank = stage.min(3);
    if event_id == "eventSerial_1_1" {
        return (ability_map([2; 3]), ability_map([10; 3]));
    }
    if rank == 0 {
        let observed = match id {
            "eventChoice_1_1_3" => Some(([11, 1, 6], [6, 5, 5])),
            "eventChoice_1_1_21" => Some(([3, 11, 2], [7, 3, 2])),
            "eventChoice_1_1_1" => Some(([1, 2, 8], [3, 3, 4])),
            "eventChoice_0_4_1" => Some(([8, 3, 1], [3, 4, 4])),
            "eventChoice_0_4_21" => Some(([2, 11, 2], [7, 2, 3])),
            "eventChoice_0_4_3" => Some(([2, 5, 11], [5, 3, 6])),
            _ => None,
        };
        if let Some((delta, condition)) = observed {
            return (ability_map(delta), ability_map(condition));
        }
    }
    let gains = [10, 15, 32, 57];
    let requirements = [6, 25, 60, 140];
    let option = id.rsplit('_').next().unwrap_or_default();
    let (reward, requirement) = match option {
        "1" => (gains[rank] * 9 / 10, requirements[rank] * 4 / 5),
        "3" => (gains[rank] * 5 / 4, requirements[rank] * 5 / 4),
        _ => (gains[rank], requirements[rank]),
    };
    let primary = match option {
        "1" => 0,
        "2" | "21" | "22" | "23" => 1,
        _ => 2,
    };
    let mut delta = [reward / 3; 3];
    delta[primary] = reward;
    delta[(primary + 1) % 3] = reward / 2;
    if event_id.starts_with("eventSerial_") {
        delta[primary] = reward * 3 / 2;
    }
    let mut condition = [requirement / 2; 3];
    condition[primary] = requirement;
    (ability_map(delta), ability_map(condition))
}

fn chance(abilities: &AbilityValues, condition: &AbilityValues) -> f64 {
    if meets(abilities, condition) {
        return 1.0;
    }
    // 首节点样本 [62, 9, 8] 对需求 [10, 10, 10] 给出 70%。
    let shortage = condition
        .iter()
        .filter(|(_, required)| **required > 0)
        .map(|(key, required)| {
            let current = abilities.get(key).copied().unwrap_or(0).max(0);
            required.saturating_sub(current).max(0) as f64 / *required as f64
        })
        .sum::<f64>();
    ((1.0 - shortage) * 10.0).round().clamp(1.0, 9.0) / 10.0
}

fn event_node(content: &Content<'_>, game: &Game, rng: &mut u64) -> Result<Node, RuleError> {
    let stage = content
        .stages
        .get(&game.state.stage_id)
        .ok_or_else(|| RuleError::internal("隐秘战线阶段不存在"))?;
    let stage_num = stage.i64("StageNum").unwrap_or(0).max(0) as usize;
    let mut candidates = content
        .events
        .keys()
        .filter(|id| id.starts_with("event_"))
        .cloned()
        .collect::<Vec<_>>();
    let mut events = Vec::new();
    let chains = [(1, 3), (2, 4), (3, 5)];
    for (chain, length) in chains {
        if stage_num + 1 < chain {
            continue;
        }
        let next = (1..=length)
            .map(|part| format!("eventSerial_{chain}_{part}"))
            .find(|id| !game.log.pass_events.contains(id));
        if let Some(id) = next.filter(|id| content.events.contains_key(id)) {
            // 一条事件链首次出现后，在后续决策保留可推进的事件。
            let started = game
                .log
                .pass_events
                .contains(&format!("eventSerial_{chain}_1"));
            if started || (chain == (stage_num + 1).min(3) && game.state.stage_node_index == 0) {
                events.push(id);
            } else {
                candidates.push(id);
            }
        }
    }
    while events.len() < 3 && !candidates.is_empty() {
        let index = (next_u64(rng) % candidates.len() as u64) as usize;
        events.push(candidates.swap_remove(index));
    }
    let mut choices = Vec::new();
    for event_id in &events {
        let event = content
            .events
            .get(event_id)
            .ok_or_else(|| RuleError::internal("隐秘战线事件配置缺失"))?;
        let mut options = strings(event, "ChoiceIds");
        let flexible = options
            .iter()
            .filter(|id| {
                id.starts_with("eventChoice_")
                    && id
                        .rsplit_once('_')
                        .is_some_and(|(_, suffix)| matches!(suffix, "21" | "22" | "23"))
            })
            .cloned()
            .collect::<Vec<_>>();
        if !flexible.is_empty() {
            options.retain(|id| !flexible.contains(id));
            options.insert(
                1,
                flexible[(next_u64(rng) % flexible.len() as u64) as usize].clone(),
            );
        }
        let mut event_choices = Vec::new();
        for choice_id in options {
            if content
                .choices
                .get(&choice_id)
                .and_then(|row| row.str("EventId"))
                != Some(event_id.as_str())
            {
                return Err(RuleError::internal("隐秘战线事件选项配置无效"));
            }
            let (abilities_delta, abilities_condition) =
                choice_values(&choice_id, event_id, stage_num);
            let success_rate = chance(&game.state.abilities, &abilities_condition);
            event_choices.push(Choice {
                event_id: event_id.clone(),
                choice_id,
                abilities_delta,
                abilities_condition,
                success_rate,
            });
        }
        event_choices.sort_by_key(|choice| {
            ABILITIES
                .iter()
                .enumerate()
                .max_by_key(|(_, key)| choice.abilities_delta.get(**key).copied().unwrap_or(0))
                .map_or(0, |(index, _)| index)
        });
        choices.extend(event_choices);
    }
    if choices.is_empty() {
        return Err(RuleError::internal("隐秘战线事件池为空"));
    }
    Ok(Node {
        kind: NodeKind::Event,
        event: Some(EventNode { events, choices }),
    })
}

enum Progress<'a> {
    Event(Option<&'a str>),
    Target(&'a str, &'a str),
    FinishedGame,
    Abilities(&'a AbilityValues),
}

fn advance_missions(outer: &mut Outer, content: &Content<'_>, update: Progress<'_>) {
    for (id, mission) in &mut outer.mission {
        if mission.complete() || mission.state == CLAIMED {
            continue;
        }
        let Some(row) = content.missions.get(id) else {
            continue;
        };
        let args = || strings(row, "Param");
        let increment = match (row.str("Template"), &update) {
            (Some("FinishEventNTimes"), Progress::Event(_))
            | (Some("FinishGameNTimes"), Progress::FinishedGame) => true,
            (Some("FinishEventX"), Progress::Event(Some(event))) => {
                args().first().is_some_and(|value| value == event)
            }
            (Some("PassTargetX"), Progress::Target(target, _)) => {
                args().first().is_some_and(|value| value == target)
            }
            (Some("PassStageX"), Progress::Target(_, stage)) => {
                args().first().is_some_and(|value| value == stage)
            }
            (Some("ReachAbility"), Progress::Abilities(abilities)) => {
                let args = args();
                args.len() == 6
                    && args[..3].iter().zip(&args[3..]).all(|(key, required)| {
                        required
                            .parse::<i64>()
                            .ok()
                            .is_some_and(|need| abilities.get(key).copied().unwrap_or(0) >= need)
                    })
            }
            _ => false,
        };
        if increment {
            mission.progress[0] = mission.progress[0]
                .saturating_add(1)
                .min(mission.progress[1]);
        }
    }
}

fn select_event(
    explore: &mut Explore,
    content: &Content<'_>,
    index: usize,
    rng: &mut u64,
) -> Result<Value, RuleError> {
    let game = explore
        .game
        .as_mut()
        .ok_or_else(|| RuleError::bad_request("隐秘战线尚未开始"))?;
    if game.state.state != Phase::FinishNode || game.node.kind != NodeKind::Event {
        return Err(RuleError::bad_request("当前不是隐秘战线事件决策"));
    }
    let choice = game
        .node
        .event
        .as_ref()
        .and_then(|event| event.choices.get(index))
        .ok_or_else(|| RuleError::bad_request("隐秘战线选项不存在"))?;
    let success = (next_u64(rng) % 10_000) as f64 / 10_000.0 < choice.success_rate;
    let mut delta = AbilityValues::new();
    let event_id = choice.event_id.clone();
    let choice_id = choice.choice_id.clone();
    if success {
        for (key, change) in &choice.abilities_delta {
            let value = game.state.abilities.entry(key.clone()).or_default();
            let new = value.saturating_add(*change).clamp(0, ABILITY_MAX);
            delta.insert(key.clone(), new - *value);
            *value = new;
        }
        if !game.log.pass_events.contains(&event_id) {
            game.log.pass_events.push(event_id.clone());
        }
    }
    advance_missions(
        &mut explore.outer,
        content,
        Progress::Event(success.then_some(&event_id)),
    );
    advance_missions(
        &mut explore.outer,
        content,
        Progress::Abilities(&game.state.abilities),
    );
    game.state.stage_node_index += 1;
    update_broadcasts(game, content, rng);
    let total = content
        .stages
        .get(&game.state.stage_id)
        .and_then(|row| row.i64("EventCount"))
        .ok_or_else(|| RuleError::internal("隐秘战线阶段决策数缺失"))?;
    if game.state.stage_node_index as i64 >= total {
        game.node = Node {
            kind: NodeKind::Check,
            event: None,
        };
        if !game
            .state
            .targets
            .iter()
            .any(|id| target_available(content, game, id))
        {
            game.state.state = Phase::Fail;
        }
    } else {
        game.node = event_node(content, game, rng)?;
    }
    Ok(json!({ "success": success, "abilitiesDelta": delta, "choiceChose": choice_id }))
}

fn select_target(
    explore: &mut Explore,
    player: &mut PlayerState,
    content: &Content<'_>,
    index: usize,
) -> Result<(), RuleError> {
    let game = explore
        .game
        .as_mut()
        .ok_or_else(|| RuleError::bad_request("隐秘战线尚未开始"))?;
    if game.state.state != Phase::FinishNode || game.node.kind != NodeKind::Check {
        return Err(RuleError::bad_request("当前不是隐秘战线危机决策"));
    }
    let target_id = game
        .state
        .targets
        .get(index)
        .filter(|id| target_available(content, game, id))
        .ok_or_else(|| RuleError::bad_request("未满足隐秘战线危机条件"))?
        .clone();
    let target = &content.targets[&target_id];
    let stage = target
        .str("LinkStageId")
        .ok_or_else(|| RuleError::internal("隐秘战线危机未指定阶段"))?;
    advance_missions(
        &mut explore.outer,
        content,
        Progress::Target(&target_id, stage),
    );
    game.log.pass_targets.push(target_id);
    game.state.block_stage_id = target
        .str("LockedLevelId")
        .filter(|gate| !gate.is_empty() && !passed(player, gate))
        .map(str::to_owned);
    game.state.state = if target.bool("IsEnd").unwrap_or(false) {
        Phase::Win
    } else {
        Phase::WaitConfirm
    };
    Ok(())
}

fn next_stage(
    game: &mut Game,
    player: &mut PlayerState,
    content: &Content<'_>,
    rng: &mut u64,
) -> Result<(), RuleError> {
    let id = game
        .log
        .pass_targets
        .last()
        .ok_or_else(|| RuleError::bad_request("尚未选择隐秘战线危机方案"))?;
    let target = content
        .targets
        .get(id)
        .ok_or_else(|| RuleError::internal("隐秘战线危机不存在"))?;
    if let Some(gate) = target
        .str("LockedLevelId")
        .filter(|gate| !gate.is_empty() && !passed(player, gate))
    {
        game.state.block_stage_id = Some(gate.to_owned());
        game.state.state = Phase::Blocking;
        return Ok(());
    }
    let stage_id = target
        .str("LinkStageId")
        .ok_or_else(|| RuleError::internal("隐秘战线危机未指定阶段"))?;
    let stage = content
        .stages
        .get(stage_id)
        .ok_or_else(|| RuleError::internal("隐秘战线阶段不存在"))?;
    game.state.block_stage_id = None;
    if game.state.stage_id != stage_id {
        crate::system_push::enqueue(player, "exploreUnlockNewStage", json!({"stageId":stage_id}))?;
    }
    game.state.stage_id = stage_id.to_owned();
    game.state.next_stage_id = stage.str("NextStageId").map(str::to_owned);
    game.state.targets = targets(content, game.state.next_stage_id.as_deref(), Some(id));
    game.state.stage_node_index = 0;
    game.state.state = Phase::FinishNode;
    update_broadcasts(game, content, rng);
    game.node = event_node(content, game, rng)?;
    Ok(())
}

fn settle(explore: &mut Explore, content: &Content<'_>) -> Result<(), RuleError> {
    let Some(game) = explore.game.take() else {
        return Ok(());
    };
    let success = match game.state.state {
        Phase::Win => true,
        Phase::Fail => false,
        _ => return Err(RuleError::bad_request("隐秘战线行动尚未结束")),
    };
    let reached = game
        .state
        .next_stage_id
        .as_deref()
        .unwrap_or(&game.state.stage_id);
    let mut path = game.map.display;
    if let Some(index) = path
        .control_points
        .iter()
        .position(|point| point.stage_id == reached)
    {
        path.control_points.truncate(index + 1);
    }
    explore
        .outer
        .history_paths
        .push(HistoryPath { success, path });
    let extra = explore
        .outer
        .history_paths
        .len()
        .saturating_sub(content.history_limit);
    explore.outer.history_paths.drain(..extra);
    explore.outer.last_game_result = Some(GameResult {
        group_id: game.state.group_id,
        group_code: game.state.group_code,
        heritage_abilities: game
            .state
            .abilities
            .into_iter()
            .map(|(key, value)| (key, value.clamp(0, HERITAGE_MAX)))
            .collect(),
    });
    if success {
        advance_missions(&mut explore.outer, content, Progress::FinishedGame);
    }
    Ok(())
}

fn claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    outer: &mut Outer,
    content: &Content<'_>,
    ids: &[&str],
) -> Result<Value, RuleError> {
    let mut rewards = Vec::new();
    let mut claimed = BTreeSet::new();
    for id in ids {
        let row = content
            .missions
            .get(*id)
            .ok_or_else(|| RuleError::bad_request("战线任务不存在"))?;
        let Some(mission) = outer.mission.get(*id) else {
            continue;
        };
        if mission.state == CLAIMED || !mission.complete() || !claimed.insert(*id) {
            continue;
        }
        let items = row
            .list("Rewards")
            .ok_or_else(|| RuleError::internal("战线任务奖励缺失"))?;
        for index in 0..items.len() {
            let item = items
                .table(index)
                .ok_or_else(|| RuleError::internal("战线任务奖励无效"))?;
            let id = item
                .str("Id")
                .ok_or_else(|| RuleError::internal("战线任务奖励 ID 缺失"))?;
            let count = item
                .i64("Count")
                .filter(|count| *count > 0)
                .ok_or_else(|| RuleError::internal("战线任务奖励数量无效"))?;
            rewards.push(RewardBundle::new(
                id,
                count,
                item_type_name(package, item.i64("Type").unwrap_or(0)),
            ));
        }
    }
    let reward = grant_rewards(state, Some(package), now, &rewards)?;
    for id in claimed {
        if let Some(mission) = outer.mission.get_mut(id) {
            mission.state = CLAIMED;
        }
    }
    Ok(json!({ "reward": reward }))
}

pub fn handle(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    path: &str,
    body: &Value,
    seed: u64,
) -> Result<Value, RuleError> {
    let content = Content::read(package).ok_or_else(|| RuleError::internal("隐秘战线配置缺失"))?;
    let mut draft = state.fork();
    let mut explore = load(&mut draft)?;
    let chapter_ready = year5::chapter_ready(&mut draft, package, now);
    refresh_explore(&mut explore, &mut draft, &content, chapter_ready)?;
    let action = path.rsplit('/').next().unwrap_or(path);
    let claiming = matches!(action, "confirmMission" | "confirmMissionList");
    let late_claim = claiming
        && package
            .record("activity_table", "BasicInfo", year5::ID)
            .is_some_and(|row| {
                row.i64("EndTime").is_some_and(|end| end < now)
                    && row.i64("RewardEndTime").is_some_and(|end| now <= end)
                    && passed(&mut draft, year5::LIMITED_ENTRY)
            });
    if !(explore.outer.is_open && (chapter_ready || late_claim)) {
        return Err(RuleError::bad_request("隐秘战线尚未开放"));
    }
    let mut rng = seed;
    let index = || {
        body.get("index")
            .and_then(Value::as_u64)
            .and_then(|index| usize::try_from(index).ok())
            .ok_or_else(|| RuleError::bad_request("隐秘战线选项序号无效"))
    };
    let response = match action {
        "selectInitGroup" => {
            let group = body
                .get("groupId")
                .and_then(Value::as_str)
                .ok_or_else(|| RuleError::bad_request("隐秘战线小队 ID 缺失"))?;
            let inherit = body
                .get("heritage")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if explore.game.is_some() {
                return Err(RuleError::bad_request("请先结束当前隐秘战线行动"));
            }
            explore.game = Some(start_game(
                &explore.outer,
                &content,
                group,
                inherit,
                now,
                &mut rng,
            )?);
            json!({})
        }
        "selectEventChoice" => select_event(&mut explore, &content, index()?, &mut rng)?,
        "selectTargetChoice" => {
            select_target(&mut explore, &mut draft, &content, index()?)?;
            json!({})
        }
        "confirmPassTarget" => {
            let game = explore
                .game
                .as_mut()
                .ok_or_else(|| RuleError::bad_request("隐秘战线尚未开始"))?;
            if game.state.state == Phase::WaitConfirm {
                next_stage(game, &mut draft, &content, &mut rng)?;
            }
            json!({})
        }
        "settleGame" => {
            settle(&mut explore, &content)?;
            json!({})
        }
        "giveUpGame" => {
            explore.game = None;
            json!({})
        }
        "confirmMission" => {
            let id = body
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| RuleError::bad_request("战线任务 ID 缺失"))?;
            claim(
                &mut draft,
                package,
                now,
                &mut explore.outer,
                &content,
                &[id],
            )?
        }
        "confirmMissionList" => {
            let ids = body
                .get("idList")
                .and_then(Value::as_array)
                .filter(|ids| ids.len() <= content.missions.len())
                .and_then(|ids| ids.iter().map(Value::as_str).collect::<Option<Vec<_>>>())
                .ok_or_else(|| RuleError::bad_request("战线任务 ID 列表无效"))?;
            claim(&mut draft, package, now, &mut explore.outer, &content, &ids)?
        }
        _ => return Err(RuleError::bad_request("未知隐秘战线操作")),
    };
    store(&mut draft, explore)?;
    *state = draft;
    Ok(response)
}
