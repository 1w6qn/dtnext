use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{random::next_u64, RuleError};

use super::{Action, Activity, Stage, TurnOutcome};

const HAND_SIZE: usize = 5;
const SHORT_TASKS: usize = 2;
const LONG_TASKS: usize = 1;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Game {
    pub stage_id: String,
    start_ts: i64,
    buff: Vec<Buff>,
    #[serde(alias = "round")]
    turn: i64,
    card_list: Vec<i64>,
    last_card: i64,
    step: usize,
    node_list: Vec<Node>,
    task: TaskPanel,
}

#[derive(Serialize, Deserialize)]
struct Buff {
    id: String,
    process: BuffProgress,
}

#[derive(Serialize, Deserialize)]
struct BuffProgress {
    value: i64,
    target: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Node {
    resource_id: String,
    resource_basic_count: i64,
    buff_rate: i64,
    #[serde(alias = "lock")]
    is_node_lock: bool,
    #[serde(alias = "crate")]
    has_chest: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskPanel {
    short_list: Vec<Task>,
    long_list: Vec<Task>,
    score: i64,
}

#[derive(Serialize, Deserialize)]
struct Task {
    id: String,
    point: i64,
    process: Vec<Requirement>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Requirement {
    require_type: String,
    value: i64,
    target: i64,
}

#[derive(Serialize, Deserialize)]
enum Mining {
    NeedsMove,
    AfterMove,
    Combo,
}

#[derive(Serialize, Deserialize)]
pub(super) struct RunState {
    rng: i64,
    mining: Mining,
    task_sequence: u32,
    pub resources: BTreeMap<String, i64>,
}

#[derive(Clone, Copy)]
enum Effect {
    DoubleYield,
    ShuffleResources,
    LockNodes,
    LapYield(i64),
    Chest(i64),
    ExtraPlans,
}

impl Effect {
    fn from_id(id: &str) -> Result<Self, RuleError> {
        match id.strip_prefix("station_rebuild_buff_") {
            Some("1") => Ok(Self::DoubleYield),
            Some("2" | "9") => Ok(Self::ShuffleResources),
            Some("3" | "10") => Ok(Self::LockNodes),
            Some("4") => Ok(Self::LapYield(1)),
            Some("5") => Ok(Self::Chest(8)),
            Some("6") => Ok(Self::ExtraPlans),
            Some("7") => Ok(Self::Chest(15)),
            Some("8") => Ok(Self::LapYield(2)),
            _ => Err(RuleError::internal(format!("未知重建场地效果 {id}"))),
        }
    }

    fn progress_target(self) -> i64 {
        match self {
            Self::LapYield(_) => 1,
            _ => 2,
        }
    }
}

impl RunState {
    fn new(activity: &Activity, stage_id: &str, uid: &str, now: i64) -> Self {
        let mut rng = now as u64;
        for byte in uid
            .bytes()
            .chain(activity.id.bytes())
            .chain(stage_id.bytes())
        {
            rng = (rng ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
        Self {
            rng: rng as i64,
            mining: Mining::NeedsMove,
            task_sequence: 0,
            resources: BTreeMap::new(),
        }
    }

    pub fn resume(activity: &Activity, game: &Game, uid: &str) -> Self {
        let mut run = Self::new(activity, &game.stage_id, uid, game.start_ts);
        run.rng ^= game.turn.rotate_left(32) ^ game.step as i64;
        run.task_sequence = game
            .task
            .ids()
            .iter()
            .filter_map(|id| id.rsplit('_').next()?.parse().ok())
            .max()
            .unwrap_or(0);
        run.resources = game.visible_resources();
        run.mining = if game.last_card > 0 {
            Mining::Combo
        } else if game.card_list.iter().any(|point| *point <= 0) {
            Mining::AfterMove
        } else {
            Mining::NeedsMove
        };
        run
    }

    fn roll(&mut self, count: usize) -> usize {
        let mut rng = self.rng as u64;
        let draw = next_u64(&mut rng);
        self.rng = rng as i64;
        (draw % count as u64) as usize
    }

    fn task(&mut self, stage: &Stage, long: bool) -> Task {
        self.task_sequence += 1;
        let base = stage.base_yield();
        let start = self.roll(stage.resource_ids.len());
        let requirements = if long { stage.resource_ids.len() } else { 1 };
        Task {
            id: format!(
                "{}_{}",
                if long { "long" } else { "short" },
                self.task_sequence
            ),
            point: if long { 4 } else { 1 },
            process: (0..requirements)
                .map(|offset| Requirement {
                    require_type: stage.resource_ids[(start + offset) % stage.resource_ids.len()]
                        .clone(),
                    value: 0,
                    target: base * if long { 6 } else { 3 } + self.roll(3) as i64,
                })
                .collect(),
        }
    }
}

impl Stage {
    fn base_yield(&self) -> i64 {
        match self.sort_id {
            _ if self.task_required_amount == 4 => 1,
            _ if self.max_turn >= 10 => 5,
            _ if self.buff_ids.iter().any(|id| {
                matches!(
                    id.as_str(),
                    "station_rebuild_buff_4" | "station_rebuild_buff_5" | "station_rebuild_buff_6"
                )
            }) =>
            {
                3
            }
            _ => 2,
        }
    }
}

impl Game {
    pub(super) fn start(
        activity: &Activity,
        stage: &Stage,
        uid: &str,
        now: i64,
    ) -> Result<(Self, RunState), RuleError> {
        let node_count = stage.node_icon_style_indices.len();
        if node_count < 2 || stage.resource_ids.is_empty() {
            return Err(RuleError::internal("重建场地缺少资源或路线配置"));
        }
        let buff = stage
            .buff_ids
            .iter()
            .map(|id| {
                Ok(Buff {
                    id: id.clone(),
                    process: BuffProgress {
                        value: 0,
                        target: Effect::from_id(id)?.progress_target(),
                    },
                })
            })
            .collect::<Result<Vec<_>, RuleError>>()?;
        let initial_reduction = stage
            .buff_ids
            .iter()
            .filter_map(|id| match Effect::from_id(id) {
                Ok(Effect::LapYield(amount)) => Some(amount),
                _ => None,
            })
            .sum::<i64>();
        let base = stage.base_yield() - initial_reduction;
        let mut run = RunState::new(activity, &stage.id, uid, now);
        let mut resource_indices: Vec<_> = (0..node_count - 1)
            .map(|i| i % stage.resource_ids.len())
            .collect();
        for i in (1..resource_indices.len()).rev() {
            let other = run.roll(i + 1);
            resource_indices.swap(i, other);
        }
        let mut node_list = vec![Node {
            resource_id: String::new(),
            resource_basic_count: 0,
            buff_rate: 1,
            is_node_lock: false,
            has_chest: false,
        }];
        node_list.extend(resource_indices.into_iter().map(|i| Node {
            resource_id: stage.resource_ids[i].clone(),
            resource_basic_count: base,
            buff_rate: 1,
            is_node_lock: false,
            has_chest: false,
        }));
        let mut game = Self {
            stage_id: stage.id.clone(),
            start_ts: now,
            buff,
            turn: 0,
            card_list: Vec::new(),
            last_card: -1,
            step: 0,
            node_list,
            task: TaskPanel {
                short_list: (0..SHORT_TASKS).map(|_| run.task(stage, false)).collect(),
                long_list: (0..LONG_TASKS).map(|_| run.task(stage, true)).collect(),
                score: 0,
            },
        };
        game.begin_turn(stage, &mut run)?;
        Ok((game, run))
    }

    pub(super) fn score(&self) -> i64 {
        self.task.score
    }

    pub(super) fn visible_resources(&self) -> BTreeMap<String, i64> {
        let mut resources: BTreeMap<String, i64> = BTreeMap::new();
        for task in self.task.short_list.iter().chain(&self.task.long_list) {
            for requirement in &task.process {
                let amount = resources
                    .entry(requirement.require_type.clone())
                    .or_default();
                *amount = (*amount).max(requirement.value);
            }
        }
        resources
    }

    pub(super) fn play(
        &mut self,
        activity: &Activity,
        stage: &Stage,
        run: &mut RunState,
        action: Action<'_>,
    ) -> Result<TurnOutcome, RuleError> {
        if self.node_list.len() != stage.node_icon_style_indices.len()
            || self.node_list.len() < 2
            || stage.resource_ids.is_empty()
        {
            return Err(RuleError::internal("重建路线与内容配置不一致"));
        }
        if self.turn >= stage.max_turn {
            return Err(RuleError::bad_request("重建回合已结束，请结算"));
        }
        let before = self.task.ids();
        let (progressed, combo) = match action {
            Action::Move(index) => (self.advance(stage, run, index)?, false),
            Action::Mine(index) => self.mine(activity, stage, run, index)?,
            Action::EndRound => {
                self.end_round(stage, run)?;
                (false, false)
            }
            _ => return Err(RuleError::internal("无效的重建回合操作")),
        };
        Ok(TurnOutcome {
            task_progressed: progressed,
            combo,
            before_task_ids: before,
        })
    }

    fn card(&mut self, index: i32) -> Result<&mut i64, RuleError> {
        usize::try_from(index)
            .ok()
            .and_then(|index| self.card_list.get_mut(index))
            .filter(|point| (1..=5).contains(*point))
            .ok_or_else(|| RuleError::bad_request("修缮规划已使用或索引无效"))
    }

    fn advance(
        &mut self,
        stage: &Stage,
        run: &mut RunState,
        index: i32,
    ) -> Result<bool, RuleError> {
        let steps = std::mem::take(self.card(index)?) as usize;
        let mut progressed = false;
        let chest_yield = stage
            .buff_ids
            .iter()
            .find_map(|id| match Effect::from_id(id) {
                Ok(Effect::Chest(amount)) => Some(amount),
                _ => None,
            });
        for _ in 0..steps {
            self.step = self.step.saturating_add(1);
            let current = self.step % self.node_list.len();
            if current == 0 {
                self.finish_lap()?;
            } else if std::mem::take(&mut self.node_list[current].has_chest) {
                if let Some(amount) = chest_yield {
                    let resource = &stage.resource_ids[run.roll(stage.resource_ids.len())];
                    progressed |= self.collect(stage, run, resource, amount, 0);
                }
            }
        }
        self.last_card = -1;
        run.mining = Mining::AfterMove;
        Ok(progressed)
    }

    fn mine(
        &mut self,
        activity: &Activity,
        stage: &Stage,
        run: &mut RunState,
        index: i32,
    ) -> Result<(bool, bool), RuleError> {
        let points = *self.card(index)?;
        let combo = matches!(run.mining, Mining::Combo) && points == self.last_card + 1;
        if !matches!(run.mining, Mining::AfterMove) && !combo {
            return Err(RuleError::bad_request(
                "先前进才能采集，连续采集需要递增点数",
            ));
        }
        let node = &self.node_list[self.step % self.node_list.len()];
        if node.is_node_lock || node.resource_id.is_empty() {
            return Err(RuleError::bad_request("当前位置无法采集"));
        }
        let resource = node.resource_id.clone();
        let amount = node.resource_basic_count * node.buff_rate * points;
        *self.card(index)? = 0;
        self.last_card = points;
        run.mining = Mining::Combo;
        let bonus = if combo {
            activity.combo_task_progress_count
        } else {
            0
        };
        Ok((self.collect(stage, run, &resource, amount, bonus), combo))
    }

    fn collect(
        &mut self,
        stage: &Stage,
        run: &mut RunState,
        resource: &str,
        amount: i64,
        bonus: i64,
    ) -> bool {
        let total = run.resources.entry(resource.to_owned()).or_default();
        *total = total.saturating_add(amount);
        let old_score = self.task.score;
        let mut progressed = false;
        for (tasks, long) in [
            (&mut self.task.short_list, false),
            (&mut self.task.long_list, true),
        ] {
            for task in tasks {
                for item in &mut task.process {
                    let collected = if item.require_type == resource {
                        amount
                    } else {
                        0
                    };
                    let next = item
                        .value
                        .saturating_add(collected)
                        .saturating_add(bonus)
                        .min(item.target);
                    progressed |= next > item.value;
                    item.value = next;
                }
                if task.process.iter().all(|item| item.value >= item.target) {
                    self.task.score = self.task.score.saturating_add(task.point);
                    *task = run.task(stage, long);
                }
            }
        }
        let added = self.extra_plans(self.task.score) - self.extra_plans(old_score);
        for buff in &mut self.buff {
            if matches!(Effect::from_id(&buff.id), Ok(Effect::ExtraPlans)) {
                buff.process.value = self.task.score % 2;
            }
        }
        self.draw(stage, run, added);
        progressed
    }

    fn end_round(&mut self, stage: &Stage, run: &mut RunState) -> Result<(), RuleError> {
        self.turn += 1;
        self.card_list.clear();
        self.last_card = -1;
        run.mining = Mining::NeedsMove;
        if self.turn < stage.max_turn {
            self.begin_turn(stage, run)?;
        }
        Ok(())
    }

    fn begin_turn(&mut self, stage: &Stage, run: &mut RunState) -> Result<(), RuleError> {
        for buff in &mut self.buff {
            let effect = Effect::from_id(&buff.id)?;
            if matches!(effect, Effect::LapYield(_) | Effect::ExtraPlans) {
                continue;
            }
            buff.process.value += 1;
            if buff.process.value < buff.process.target {
                continue;
            }
            buff.process.value = 0;
            let nodes = &mut self.node_list[1..];
            match effect {
                Effect::DoubleYield => {
                    for node in nodes.iter_mut() {
                        node.buff_rate = 1;
                    }
                    let start = run.roll(nodes.len());
                    for offset in 0..4.min(nodes.len()) {
                        let index = (start + offset) % nodes.len();
                        nodes[index].buff_rate = 2;
                    }
                }
                Effect::ShuffleResources => {
                    for node in nodes {
                        node.resource_id
                            .clone_from(&stage.resource_ids[run.roll(stage.resource_ids.len())]);
                    }
                }
                Effect::LockNodes => {
                    let indices = choose_nodes(run, nodes.len(), 4);
                    for (index, node) in nodes.iter_mut().enumerate() {
                        node.is_node_lock = indices.contains(&index);
                        node.resource_basic_count =
                            stage.base_yield() + if node.is_node_lock { 0 } else { 2 };
                    }
                }
                Effect::Chest(_) => {
                    let indices = choose_nodes(run, nodes.len(), 3);
                    for (index, node) in nodes.iter_mut().enumerate() {
                        node.has_chest = indices.contains(&index);
                    }
                }
                _ => unreachable!("only turn effects are processed here"),
            }
        }
        let extra = self.extra_plans(self.score());
        let hand = if self
            .buff
            .iter()
            .any(|buff| matches!(Effect::from_id(&buff.id), Ok(Effect::ExtraPlans)))
        {
            HAND_SIZE - 1 + extra
        } else {
            HAND_SIZE
        };
        self.draw(stage, run, hand);
        Ok(())
    }

    fn finish_lap(&mut self) -> Result<(), RuleError> {
        for buff in &mut self.buff {
            if let Effect::LapYield(amount) = Effect::from_id(&buff.id)? {
                for node in &mut self.node_list[1..] {
                    node.resource_basic_count += amount;
                }
            }
        }
        Ok(())
    }

    fn extra_plans(&self, score: i64) -> usize {
        if self
            .buff
            .iter()
            .any(|buff| matches!(Effect::from_id(&buff.id), Ok(Effect::ExtraPlans)))
        {
            (score / 2).clamp(0, 4) as usize
        } else {
            0
        }
    }

    fn draw(&mut self, stage: &Stage, run: &mut RunState, count: usize) {
        let max = if stage
            .buff_ids
            .iter()
            .any(|id| matches!(Effect::from_id(id), Ok(Effect::LapYield(_))))
        {
            3
        } else {
            5
        };
        self.card_list
            .extend((0..count).map(|_| 1 + run.roll(max) as i64));
    }
}

impl TaskPanel {
    fn ids(&self) -> Vec<String> {
        self.short_list
            .iter()
            .chain(&self.long_list)
            .map(|task| task.id.clone())
            .collect()
    }
}

fn choose_nodes(run: &mut RunState, len: usize, count: usize) -> Vec<usize> {
    let mut pool: Vec<_> = (0..len).collect();
    (0..count.min(len))
        .map(|_| {
            let index = run.roll(pool.len());
            pool.swap_remove(index)
        })
        .collect()
}
