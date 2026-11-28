//! 委托的开放、烟花范围校验、提示与首通结算。

mod battle;
mod content;
pub mod workshop;

pub use battle::stage_belongs;
pub(crate) use battle::{
    adjust_drops, favor_bonus, player_stage_open, retro_stage, seed_stage_entries, stage_open,
    stage_variant,
};
pub(crate) use content::{
    currency_balance, edition_at, grant_currency, shop_currency, sync_currency,
};

use std::collections::HashSet;

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::depot::FIREWORK_BUCKET;
use crate::grant::{grant_activity_rewards, RewardBundle};
use crate::RuleError;

use content::{Activity, Plates};

const ACTIVITY_TYPE: &str = "TYPE_ACT38SIDE";
pub(crate) const ORIGINAL: &str = "act38side";
pub(crate) const RERUN: &str = "act38sre";
pub(crate) const RETRO: &str = "permanent_sidestory_28_i_portatori_dei_velluti";
pub const MAIN_ENTRY: &str = "main_01-10";
pub const ENTRY_STAGE: &str = "act38side_tr01";
pub(crate) const MEDAL_TEMPLATE: &str = "Act38SideCompletePuzzle";
const LOCKED: i64 = 0;
const OPEN: i64 = 1;
const COMPLETE: i64 = 2;
const GRID_WIDTH: i32 = 7;
const GRID_RADIUS: i32 = GRID_WIDTH / 2;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct PlateSlot {
    pub id: String,
    pub idx: i32,
}

#[derive(Clone, Copy)]
pub enum Action<'a> {
    GetInfo,
    Complete {
        puzzle_id: &'a str,
        solution: &'a [PlateSlot],
    },
    Hint {
        puzzle_id: &'a str,
        solution: &'a [PlateSlot],
    },
}

pub enum Outcome {
    Info {
        puzzle_data: Value,
        puzzle_info_map: Value,
    },
    Completed(Vec<Value>),
    Hint(PlateSlot),
}

#[derive(Debug, Clone, Default)]
pub struct Unlocks {
    pub workshop: bool,
    pub plates: Vec<String>,
    pub animals: Vec<String>,
}

#[derive(Serialize)]
struct Cell {
    row: i32,
    col: i32,
}

impl Cell {
    fn read(record: Record<'_>) -> Option<Self> {
        Some(Self {
            row: i32::try_from(record.i64("Row").unwrap_or(0)).ok()?,
            col: i32::try_from(record.i64("Col").unwrap_or(0)).ok()?,
        })
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Mask(u64);

impl Mask {
    fn insert(&mut self, cell: Cell) -> Option<()> {
        let range = -GRID_RADIUS..=GRID_RADIUS;
        if !range.contains(&cell.row) || !range.contains(&cell.col) {
            return None;
        }
        let index = (cell.row + GRID_RADIUS) * GRID_WIDTH + cell.col + GRID_RADIUS;
        self.0 |= 1 << index;
        Some(())
    }

    fn cells(self) -> Vec<Cell> {
        (0..GRID_WIDTH * GRID_WIDTH)
            .filter(|&i| self.0 & (1 << i) != 0)
            .map(|i| Cell {
                row: i / GRID_WIDTH - GRID_RADIUS,
                col: i % GRID_WIDTH - GRID_RADIUS,
            })
            .collect()
    }
}

struct Board {
    groups: Vec<String>,
    variants: Vec<(PlateSlot, Mask)>,
    target: Mask,
    slots: usize,
    hints: usize,
}

impl Board {
    fn submitted(&self, solution: &[PlateSlot]) -> Result<Vec<usize>, RuleError> {
        if solution.len() > self.slots {
            return Err(RuleError::bad_request("烟花设计超出槽位上限"));
        }
        let mut indices = Vec::with_capacity(solution.len());
        for piece in solution {
            let index = self
                .variants
                .iter()
                .position(|(choice, _)| choice == piece)
                .ok_or_else(|| RuleError::bad_request("委托不允许该样片或旋转角度"))?;
            if indices.contains(&index) {
                return Err(RuleError::bad_request("烟花设计含重复样片"));
            }
            indices.push(index);
        }
        Ok(indices)
    }

    fn coverage(&self, pieces: &[usize]) -> u64 {
        pieces.iter().fold(0, |covered, &i| {
            let (_, mask) = &self.variants[i];
            covered | mask.0
        })
    }

    fn hint(&self, submission: &[usize], shown: &[PlateSlot]) -> Option<PlateSlot> {
        let mut answer = self.submitted(shown).ok()?;
        let mut choices: Vec<_> = self
            .variants
            .iter()
            .enumerate()
            .filter(|(_, (_, mask))| mask.0 & !self.target.0 == 0)
            .map(|(i, _)| i)
            .collect();
        // 优先沿用玩家当前放对的样片，同时让本次提示与之前给出的提示相容。
        choices.sort_by_key(|i| !submission.contains(i));
        let covered = self.coverage(&answer);
        if !self.solve(covered, &choices, &mut answer, &mut HashSet::new()) {
            return None;
        }
        answer[shown.len()..]
            .iter()
            .find(|index| !submission.contains(index))
            .map(|&index| self.variants[index].0.clone())
    }

    fn solve(
        &self,
        covered: u64,
        choices: &[usize],
        answer: &mut Vec<usize>,
        dead: &mut HashSet<(u64, usize)>,
    ) -> bool {
        if covered == self.target.0 {
            return true;
        }
        if answer.len() == self.slots || !dead.insert((covered, answer.len())) {
            return false;
        }
        // 每一步至少覆盖当前仍缺的一格。样片可重叠，已经选中的样片不会再次覆盖这格。
        let missing = 1 << (self.target.0 & !covered).trailing_zeros();
        for &index in choices {
            let (_, mask) = &self.variants[index];
            if mask.0 & missing == 0 {
                continue;
            }
            answer.push(index);
            if self.solve(covered | mask.0, choices, answer, dead) {
                return true;
            }
            answer.pop();
        }
        false
    }
}

fn passed(state: &mut PlayerState, stage: &str) -> bool {
    state
        .get_i64(&["dungeon", "stages", stage, "state"])
        .is_some_and(|value| value >= 2)
}

pub(crate) fn entry_unlocked(state: &mut PlayerState) -> bool {
    passed(state, MAIN_ENTRY)
}

fn puzzle_path<'a>(activity: &'a str, puzzle: &'a str) -> [&'a str; 5] {
    [
        "activity",
        ACTIVITY_TYPE,
        activity,
        "fireworkPuzzleDict",
        puzzle,
    ]
}

fn puzzle_field<'a>(activity: &'a str, puzzle: &'a str, field: &'a str) -> [&'a str; 6] {
    [
        "activity",
        ACTIVITY_TYPE,
        activity,
        "fireworkPuzzleDict",
        puzzle,
        field,
    ]
}

fn initialize(
    state: &mut PlayerState,
    activity: &Activity,
    now: i64,
    unlocked: bool,
) -> Result<(), RuleError> {
    let base = ["activity", ACTIVITY_TYPE, &activity.id];
    if state.get(&base).is_none_or(|value| value.is_null()) {
        state.set_value(&base, json!({"coin": 0, "fireworkPuzzleDict": {}}))?;
    } else if state
        .get(&[
            "activity",
            ACTIVITY_TYPE,
            &activity.id,
            "fireworkPuzzleDict",
        ])
        .is_some_and(|value| value.is_null())
    {
        state.set_value(
            &[
                "activity",
                ACTIVITY_TYPE,
                &activity.id,
                "fireworkPuzzleDict",
            ],
            json!({}),
        )?;
    }
    state.set_value(
        &["activity", ACTIVITY_TYPE, &activity.id, "favorList"],
        json!(battle::TRUST_BONUS),
    )?;
    sync_currency(state, &activity.id)?;
    for (id, schedule) in &activity.puzzles {
        let path = puzzle_path(&activity.id, id);
        let at = puzzle_field(&activity.id, id, "puzzleStatus");
        let status = state.get_i64(&at).unwrap_or(LOCKED);
        let open = unlocked && schedule.start <= now;
        if state.get(&path).is_none_or(|value| value.is_null()) {
            let status = if open { OPEN } else { LOCKED };
            state.set_value(&path, json!({"puzzleStatus": status, "solutionList": []}))?;
        } else if status == LOCKED && open {
            state.set_i64(&at, OPEN)?;
        }
    }
    Ok(())
}

pub fn refresh(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    cleared_stage: Option<&str>,
) -> Result<Unlocks, RuleError> {
    if cleared_stage.is_some_and(|stage| stage != MAIN_ENTRY && !stage_belongs(stage))
        || !entry_unlocked(state)
    {
        return Ok(Unlocks::default());
    }
    let unlocked = passed(state, ENTRY_STAGE);
    for activity in content::activities(package, now) {
        initialize(state, &activity?, now, unlocked)?;
    }
    seed_stage_entries(state, package, now)?;
    crate::mission::refresh_firework_missions(state, package, now)?;
    if unlocked && workshop::available(state, package, now) {
        return workshop::refresh(state, package);
    }
    Ok(Unlocks::default())
}

fn saved_solution(state: &mut PlayerState, act_id: &str, puzzle_id: &str) -> Vec<PlateSlot> {
    state
        .get(&puzzle_field(act_id, puzzle_id, "solutionList"))
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

pub fn apply(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    action: Action<'_>,
) -> Result<Outcome, RuleError> {
    let mut current = None;
    for activity in content::activities(package, now) {
        let activity = activity?;
        if activity.id == activity_id {
            current = Some(activity);
            break;
        }
    }
    let activity = current.ok_or_else(|| RuleError::bad_request("烟花筹委会尚未开放"))?;
    if !entry_unlocked(state) || !passed(state, ENTRY_STAGE) {
        return Err(RuleError::bad_request("通关 PV-TR-1 后解锁烟花筹委会"));
    }
    initialize(state, &activity, now, true)?;
    let reward = RewardBundle::new(FIREWORK_BUCKET, activity.reward_count, "VOUCHER_MGACHA");
    let plates = Plates::load(package)?;

    let (puzzle_id, solution) = match action {
        Action::GetInfo => {
            let mut puzzle_data = Map::new();
            let mut puzzle_info_map = Map::new();
            for (id, schedule) in activity.puzzles.iter().filter(|(_, s)| s.start <= now) {
                let board = plates.board(schedule.order);
                puzzle_data.insert(id.clone(), json!({"plateContent": board.target.cells()}));
                puzzle_info_map.insert(id.clone(), json!({
                    "startTime": schedule.start,
                    "plateGroupIdList": board.groups,
                    "solvePlateId": id,
                    "slotNum": board.slots,
                    "hintTimes": board.hints,
                    "hintPlateList": saved_solution(state, activity_id, id),
                    "rewardItem": {"id": reward.id, "count": reward.count, "type": reward.item_type},
                }));
            }
            return Ok(Outcome::Info {
                puzzle_data: Value::Object(puzzle_data),
                puzzle_info_map: Value::Object(puzzle_info_map),
            });
        }
        Action::Hint {
            puzzle_id,
            solution,
        }
        | Action::Complete {
            puzzle_id,
            solution,
        } => (puzzle_id, solution),
    };
    if now > activity.end {
        return Err(RuleError::bad_request("烟花委托已截止"));
    }
    let schedule = activity
        .puzzles
        .get(puzzle_id)
        .filter(|s| s.start <= now)
        .ok_or_else(|| RuleError::bad_request("烟花委托尚未开放"))?;
    let board = plates.board(schedule.order);
    let submitted = board.submitted(solution)?;
    let covered = board.coverage(&submitted);
    let status_path = puzzle_field(activity_id, puzzle_id, "puzzleStatus");
    let status = state.get_i64(&status_path).unwrap_or(LOCKED);
    let solution_path = puzzle_field(activity_id, puzzle_id, "solutionList");
    if matches!(action, Action::Hint { .. }) {
        // 2.7.91 从未完成委托的 solutionList 读取已揭示样片并计算剩余提示次数。
        let mut shown = saved_solution(state, activity_id, puzzle_id);
        if status == COMPLETE || shown.len() >= board.hints || covered == board.target.0 {
            return Err(RuleError::bad_request("此委托已完成或暂无可用提示"));
        }
        let slot = board
            .hint(&submitted, &shown)
            .ok_or_else(|| RuleError::bad_request("此设计暂无可用提示"))?;
        shown.push(slot.clone());
        state.set_value(&solution_path, json!(shown))?;
        return Ok(Outcome::Hint(slot));
    }

    if covered != board.target.0 {
        return Err(RuleError::bad_request("烟花设计不符合委托要求"));
    }
    if status == COMPLETE {
        return Ok(Outcome::Completed(Vec::new()));
    }
    let granted = grant_activity_rewards(state, package, now, activity_id, &[reward], None)?;
    state.set_value(&solution_path, json!([]))?;
    state.set_i64(&status_path, COMPLETE)?;
    crate::medal_progress::settle_firework_medals(state, package, now)?;
    Ok(Outcome::Completed(
        granted
            .iter()
            .map(|item| {
                let mut value = item.to_json();
                value["charGet"] = Value::Null;
                value
            })
            .collect(),
    ))
}

pub(crate) fn medal_progress(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
) -> Option<i64> {
    let active = content::activities(package, now).flatten().any(|activity| {
        activity.id == activity_id || (activity_id == "act38sre" && activity.id == "act38side")
    });
    if !active {
        return None;
    }
    let mut count = |id| {
        state
            .get(&["activity", ACTIVITY_TYPE, id, "fireworkPuzzleDict"])
            .and_then(|value| {
                value.as_object().map(|puzzles| {
                    puzzles
                        .values()
                        .filter(|row| row["puzzleStatus"].as_i64() == Some(COMPLETE))
                        .count() as i64
                })
            })
            .unwrap_or(0)
    };
    let current = count(activity_id);
    Some(if activity_id == "act38sre" {
        current.max(count("act38side"))
    } else {
        current
    })
}
