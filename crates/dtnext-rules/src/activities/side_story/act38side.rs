mod battle;
mod content;
mod progress;
pub mod workshop;

use crate::activities::missions::StageMissionActivity;
use crate::activities::shared::medals::ActivityScope;
use crate::medal_progress::settle_activity_medals;
use crate::activities::shared::sidestory::stage_cleared as passed;

pub use battle::stage_belongs;
pub(crate) use battle::{
    adjust_drops, favor_bonus, player_stage_open, retro_stage, seed_stage_entries, stage_open,
    stage_variant,
};
pub(crate) use content::{
    currency_balance, edition_at, grant_currency, shop_currency, sync_currency,
};

use std::collections::{BTreeMap, HashSet};

use dtnext_data::{Package, Record};
use dtnext_rules_core::reward::RewardBundle;
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};

use crate::grant::grant_activity_rewards;
use crate::{GrantedItem, PlayerEdit, RuleError};

use content::{Activity, Plates};
use progress::FireworkProgress;

const ACTIVITY_TYPE: &str = "TYPE_ACT38SIDE";
use dtnext_rules_core::activity::act38side::FIREWORK_BUCKET;
pub(crate) use dtnext_rules_core::activity::act38side::{ORIGINAL, RERUN};

pub(crate) const RETRO: &str = "permanent_sidestory_28_i_portatori_dei_velluti";
pub const MAIN_ENTRY: &str = "main_01-10";
pub const ENTRY_STAGE: &str = "act38side_tr01";
pub(crate) const MEDAL_TEMPLATE: &str = "Act38SideCompletePuzzle";
const GRID_WIDTH: i32 = 7;
const GRID_RADIUS: i32 = GRID_WIDTH / 2;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct PlateSlot {
    pub id: String,
    pub idx: i32,
}

pub struct GetInfo {
    pub activity_id: String,
}

pub struct CompletePuzzle {
    pub activity_id: String,
    pub puzzle_id: String,
    pub solution: Vec<PlateSlot>,
}

pub struct UseHint {
    pub activity_id: String,
    pub puzzle_id: String,
    pub solution: Vec<PlateSlot>,
}

pub struct PuzzleInfo {
    pub puzzle_data: BTreeMap<String, PuzzlePattern>,
    pub puzzle_info_map: BTreeMap<String, PuzzleDetails>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PuzzlePattern {
    pub plate_content: Vec<Cell>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PuzzleDetails {
    pub start_time: i64,
    pub plate_group_id_list: Vec<String>,
    pub solve_plate_id: String,
    pub slot_num: usize,
    pub hint_times: usize,
    pub hint_plate_list: Vec<PlateSlot>,
    pub reward_item: RewardBundle,
}

impl Activity {
    fn puzzle_reward(&self) -> RewardBundle {
        RewardBundle::new(FIREWORK_BUCKET, self.reward_count, "VOUCHER_MGACHA")
    }
}

#[derive(Debug, Clone, Default)]
pub struct Unlocks {
    pub workshop: bool,
    pub plates: Vec<String>,
    pub animals: Vec<String>,
}

#[derive(Serialize)]
pub struct Cell {
    pub row: i32,
    pub col: i32,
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

pub(crate) fn entry_unlocked(state: &mut PlayerState) -> bool {
    passed(state, MAIN_ENTRY)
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
        let activity = activity?;
        FireworkProgress::new(state, &activity.id).initialize(&activity.puzzles, now, unlocked)?;
    }
    seed_stage_entries(state, package, now)?;
    StageMissionActivity::Firework.refresh(state, package, now)?;
    if unlocked && workshop::available(state, package, now) {
        if cleared_stage.is_some() {
            return workshop::refresh(state, package);
        }
        workshop::refresh_pending(state, package)?;
    }
    Ok(Unlocks::default())
}

fn open_commission(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
) -> Result<(Activity, Plates), RuleError> {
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
    FireworkProgress::new(state, activity_id).initialize(&activity.puzzles, now, true)?;
    Ok((activity, Plates::load(package)?))
}

pub fn get_info(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: GetInfo,
) -> Result<PuzzleInfo, RuleError> {
    let state = player.state;
    let (activity, plates) = open_commission(state, package, now, &command.activity_id)?;
    let reward = activity.puzzle_reward();
    let mut progress = FireworkProgress::new(state, &activity.id);
    let mut puzzle_data = BTreeMap::new();
    let mut puzzle_info_map = BTreeMap::new();
    for (id, schedule) in activity.puzzles.into_iter().filter(|(_, s)| s.start <= now) {
        let board = plates.board(schedule.order);
        puzzle_data.insert(
            id.clone(),
            PuzzlePattern {
                plate_content: board.target.cells(),
            },
        );
        let details = PuzzleDetails {
            start_time: schedule.start,
            plate_group_id_list: board.groups,
            solve_plate_id: id.clone(),
            slot_num: board.slots,
            hint_times: board.hints,
            hint_plate_list: progress.hints(&id).slots,
            reward_item: reward.clone(),
        };
        puzzle_info_map.insert(id, details);
    }
    Ok(PuzzleInfo {
        puzzle_data,
        puzzle_info_map,
    })
}

fn submitted_board(
    activity: &Activity,
    plates: &Plates,
    now: i64,
    puzzle_id: &str,
    solution: &[PlateSlot],
) -> Result<(Board, Vec<usize>), RuleError> {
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
    Ok((board, submitted))
}

pub fn use_hint(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: UseHint,
) -> Result<PlateSlot, RuleError> {
    let state = player.state;
    let (activity, plates) = open_commission(state, package, now, &command.activity_id)?;
    let puzzle = &command.puzzle_id;
    let (board, submitted) = submitted_board(&activity, &plates, now, puzzle, &command.solution)?;
    let covered = board.coverage(&submitted);
    let mut progress = FireworkProgress::new(state, &activity.id);
    let complete = progress.is_complete(puzzle);
    let shown = progress.hints(puzzle);
    if complete || shown.slots.len() >= board.hints || covered == board.target.0 {
        return Err(RuleError::bad_request("此委托已完成或暂无可用提示"));
    }
    let slot = board
        .hint(&submitted, &shown.slots)
        .ok_or_else(|| RuleError::bad_request("此设计暂无可用提示"))?;
    progress.reveal(puzzle, shown, &slot)?;
    Ok(slot)
}

pub fn complete_puzzle(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: CompletePuzzle,
) -> Result<Vec<GrantedItem>, RuleError> {
    let state = player.state;
    let (activity, plates) = open_commission(state, package, now, &command.activity_id)?;
    let puzzle = &command.puzzle_id;
    let (board, submitted) = submitted_board(&activity, &plates, now, puzzle, &command.solution)?;
    if board.coverage(&submitted) != board.target.0 {
        return Err(RuleError::bad_request("烟花设计不符合委托要求"));
    }
    if FireworkProgress::new(state, &activity.id).is_complete(puzzle) {
        return Ok(Vec::new());
    }
    let granted = grant_activity_rewards(
        state,
        package,
        now,
        &activity.id,
        &[activity.puzzle_reward()],
        None,
    )?;
    FireworkProgress::new(state, &activity.id).complete(puzzle)?;
    settle_activity_medals(state, package, now, ActivityScope::Firework)?;
    Ok(granted)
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
    let mut count = |id: &str| FireworkProgress::new(state, id).completed_count();
    let current = count(activity_id);
    Some(if activity_id == "act38sre" {
        current.max(count("act38side"))
    } else {
        current
    })
}
