use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::content::{Activity, Challenge, Round};
use super::processing::{self, Processing};
use super::shop::Shop;
use crate::{random::next_u64, RuleError};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
    Buy = 1,
    Process = 2,
    Next = 3,
    Settle = 4,
    Info = 5,
}

const MATERIALS: [&str; 4] = [
    "material_fire_1",
    "material_leaf_1",
    "material_clst_1",
    "material_sand",
];

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Course {
    pub id: String,
    pub round: i64,
    pub score: i64,
    pub state: i64,
    round_coin_add: i64,
    material: BTreeMap<String, i64>,
    pub card: BTreeMap<String, i64>,
    pub slot_cnt: i64,
    pub shop: Shop,
    mission: Option<Mission>,
}

#[derive(Serialize, Deserialize)]
struct Mission {
    id: String,
    progress: [i64; 2],
}

impl Course {
    pub fn start(activity: &Activity, id: &str, rng: &mut u64) -> Result<Self, RuleError> {
        let card = match id {
            "challenge_1" => BTreeMap::from([("card_fire_1".to_owned(), 1)]),
            "challenge_8" => activity
                .cards
                .keys()
                .map(|id| (id.clone(), activity.card_max_level))
                .collect(),
            _ => BTreeMap::new(),
        };
        let round = round_data(activity, &activity.challenges[id], 1)?;
        let material = round_material(round, rng);
        let shop = Shop::new(activity, id, 1, 0, activity.initial_slots, &card, rng);
        Ok(Self {
            id: id.to_owned(),
            round: 1,
            score: 0,
            state: Phase::Info as i64,
            round_coin_add: -1,
            material,
            card,
            slot_cnt: activity.initial_slots,
            shop,
            mission: mission_start(activity, id, 1),
        })
    }

    pub fn in_phase(&self, phase: Phase) -> bool {
        self.state == phase as i64
    }

    pub fn require(&self, phase: Phase) -> Result<(), RuleError> {
        if self.in_phase(phase) {
            Ok(())
        } else {
            Err(RuleError::bad_request("当前课程阶段不能执行此操作"))
        }
    }

    pub fn process(
        &mut self,
        activity: &Activity,
        challenge: &Challenge,
        cards: &[String],
    ) -> Result<(Processing, bool), RuleError> {
        self.require(Phase::Process)?;
        let round = round_data(activity, challenge, self.round)?;
        let output = processing::process(
            activity,
            self.slot_cnt,
            &self.card,
            &self.material,
            cards,
            self.score,
        )?;
        let task_reward = self.advance_mission(activity, &output.engraved);
        let passed = output.score >= round.target;
        self.score = output.score;
        self.round_coin_add = if passed { round.pass_coins } else { 0 } + task_reward;
        self.shop.coin += self.round_coin_add;
        self.state = if passed && (self.round as usize) < challenge.round_ids.len() {
            Phase::Next as i64
        } else {
            Phase::Settle as i64
        };
        if matches!(self.id.as_str(), "challenge_9" | "challenge_10") {
            // 课程只回收本轮放在操作台上的工艺。
            for id in cards {
                self.card.remove(id);
            }
        }
        Ok((output, task_reward > 0))
    }

    pub fn next_round(
        &mut self,
        activity: &Activity,
        challenge: &Challenge,
        rng: &mut u64,
    ) -> Result<Vec<String>, RuleError> {
        self.require(Phase::Next)?;
        let next = self
            .round
            .checked_add(1)
            .ok_or_else(|| RuleError::internal("课程轮次无效"))?;
        let round = round_data(activity, challenge, next)?;
        self.round = next;
        self.round_coin_add = -1;
        let material = round_material(round, rng);
        let removed = self
            .material
            .keys()
            .filter(|id| !material.contains_key(*id))
            .cloned()
            .collect();
        self.material = material;
        self.shop = Shop::new(
            activity,
            &self.id,
            next,
            self.shop.coin,
            self.slot_cnt,
            &self.card,
            rng,
        );
        self.state = Phase::Buy as i64;
        if let Some(mission) = mission_start(activity, &self.id, next) {
            self.mission = Some(mission);
        } else if task_schedule(&self.id).iter().any(|&(id, _, end)| {
            next > end
                && self
                    .mission
                    .as_ref()
                    .is_some_and(|mission| mission.id == id)
        }) {
            self.mission = None;
        }
        Ok(removed)
    }

    pub fn passed_rounds(
        &self,
        activity: &Activity,
        challenge: &Challenge,
    ) -> Result<i64, RuleError> {
        let round = round_data(activity, challenge, self.round)?;
        let processed = self.in_phase(Phase::Next) || self.in_phase(Phase::Settle);
        Ok(if processed && self.score >= round.target {
            self.round
        } else {
            self.round - 1
        })
    }

    fn advance_mission(&mut self, activity: &Activity, products: &BTreeMap<String, i64>) -> i64 {
        let Some(mission) = &mut self.mission else {
            return 0;
        };
        let Some(task) = activity.tasks.get(&mission.id) else {
            return 0;
        };
        let [current, target] = mission.progress;
        if current >= target {
            return 0;
        }
        let count = products.get(&task.material).copied().unwrap_or(0);
        mission.progress[0] = current.saturating_add(count).min(target);
        if mission.progress[0] == target {
            task.coins
        } else {
            0
        }
    }
}

fn round_data<'a>(
    activity: &'a Activity,
    challenge: &Challenge,
    number: i64,
) -> Result<&'a Round, RuleError> {
    usize::try_from(number)
        .ok()
        .and_then(|number| number.checked_sub(1))
        .and_then(|index| challenge.round_ids.get(index))
        .and_then(|id| activity.rounds.get(id))
        .ok_or_else(|| RuleError::internal("课程轮次缺少配置"))
}

fn round_material(round: &Round, rng: &mut u64) -> BTreeMap<String, i64> {
    if !round.random_material {
        return round.materials.clone();
    }
    let mut remaining = 100;
    let mut ids = MATERIALS;
    for index in (1..ids.len()).rev() {
        ids.swap(index, (next_u64(rng) % (index + 1) as u64) as usize);
    }
    ids.into_iter()
        .enumerate()
        .map(|(index, id)| {
            let rest = (MATERIALS.len() - index - 1) as i64;
            let low = (remaining - rest * 37).max(13);
            let high = (remaining - rest * 13).min(37);
            let amount = low + (next_u64(rng) % (high - low + 1) as u64) as i64;
            remaining -= amount;
            (id.to_owned(), amount)
        })
        .collect()
}

// 内容包提供任务目标和奖励，任务出现轮次来自课程规则。
fn task_schedule(id: &str) -> &'static [(&'static str, i64, i64)] {
    match id {
        "challenge_3" => &[("task_3_1", 2, 4)],
        "challenge_4" => &[("task_4_1", 2, 4)],
        "challenge_5" => &[("task_5_1", 2, 4)],
        "challenge_6" => &[("task_6_1", 2, 4)],
        "challenge_7" => &[
            ("task_7_1", 15, 16),
            ("task_7_2", 19, 20),
            ("task_7_3", 23, 24),
        ],
        _ => &[],
    }
}

fn mission_start(activity: &Activity, id: &str, round: i64) -> Option<Mission> {
    let &(id, _, _) = task_schedule(id)
        .iter()
        .find(|&&(_, start, _)| start == round)?;
    let task = activity.tasks.get(id)?;
    Some(Mission {
        id: id.to_owned(),
        progress: [0, task.amount],
    })
}
