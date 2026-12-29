//! 先生成完整跨班可行解，作为分支定界的下界。速度只改变试算顺序，不能证明支配。
mod local;
mod production;
mod refine;
mod relief;
mod swaps;

use std::{collections::VecDeque, time::Instant};

use anyhow::Result;
use dtnext_rules_base::{self as rules, room::speed::ManufactureSpeedCeiling};
use dtnext_state::PlayerState;

use super::{expired, replay, Action, Frame, Model, Node, Room, Roster, Shift};

type Line = Vec<Vec<Action>>;

pub(super) struct Guide {
    lines: VecDeque<(Line, bool)>,
    first: VecDeque<(Vec<Action>, Node)>,
    pub(super) projections: usize,
}

struct Candidates {
    base: Line,
    limit: usize,
    lines: Vec<Line>,
}

impl Candidates {
    fn from_node(node: &Node, limit: usize) -> Result<Self> {
        let base = node
            .steps
            .iter()
            .map(replay::start_actions)
            .collect::<Result<Line>>()?;
        Ok(Self {
            base,
            limit,
            lines: Vec::new(),
        })
    }

    fn into_lines(self) -> impl Iterator<Item = (Line, bool)> {
        self.lines.into_iter().map(|line| (line, false))
    }

    fn into_guide(self, projections: usize) -> Guide {
        Guide {
            lines: self.into_lines().collect(),
            first: VecDeque::new(),
            projections,
        }
    }
}

impl Guide {
    pub(super) fn new(
        model: &Model<'_>,
        opening: &Node,
        seed: &Node,
        first_shift: Shift,
        count: usize,
        profile: Option<&ManufactureSpeedCeiling>,
    ) -> Result<Self> {
        let mut candidates = Candidates::from_node(seed, count)?;
        candidates.lines.push(candidates.base.clone());
        let mut sample = opening.state.fork();
        if count <= 1
            || model
                .apply_actions(&mut sample, &candidates.base[0], first_shift.start)?
                .is_none()
        {
            return Ok(candidates.into_guide(0));
        }

        let swaps = candidates.project_swaps(model, &mut sample, first_shift.start)?;
        let rotations = candidates.production(model, &mut sample, first_shift, profile, &swaps)?;
        let projections = swaps.projections;
        swaps.fill(&mut candidates);

        // 每组可暂时超出限额，按总限额的三分之二插入轮换方案后再统一截断。
        let mut guide = candidates.into_guide(projections);
        let tail = guide.lines.split_off(guide.lines.len().min(count * 2 / 3));
        guide
            .lines
            .extend(rotations.into_iter().map(|line| (line, true)));
        guide.lines.extend(tail);
        guide.lines.truncate(count);
        Ok(guide)
    }

    pub(super) fn local_witness_search(
        model: &Model<'_>,
        opening: &Node,
        best: &Node,
        first: Shift,
        profile: Option<&ManufactureSpeedCeiling>,
        limit: usize,
    ) -> Result<Self> {
        let mut candidates = Candidates::from_node(best, limit)?;
        if let Some((profile, gold)) = profile
            .zip(model.gold_formula.as_ref())
            .filter(|_| limit > 3)
        {
            candidates.gold_routes(model, opening, first, profile, gold)?;
        }
        if candidates.base.len() == 2 && limit >= 12 {
            candidates.exchange_teams(model, opening, first, best)?;
        }
        if candidates.base.len() == 2 && limit >= 18 {
            candidates.trade_pairs(model, best)?;
        }
        candidates.remove_actions();
        Ok(candidates.into_guide(0))
    }

    // 首班复用会留下引导限额。围绕已完整结算的最佳班表调整配方和人员。
    pub(super) fn refine(&mut self, model: &Model<'_>, best: &Node, limit: usize) -> Result<()> {
        if limit == 0 {
            return Ok(());
        }
        let mut candidates = Candidates::from_node(best, limit)?;
        let choices = candidates.staff_changes(model, best)?;
        candidates.recipe_changes(model);
        candidates.last_shift_changes(choices);
        self.lines.extend(candidates.into_lines());
        Ok(())
    }

    pub(super) fn next(
        &mut self,
        model: &mut Model<'_>,
        opening: &Node,
        pool: &[i64],
        shifts: &[Shift],
        per_shift: &mut [usize],
        deadline: Option<Instant>,
    ) -> Result<Option<Node>> {
        'line: while let Some((mut line, rotate)) = self.lines.pop_front() {
            if expired(deadline) {
                return Ok(None);
            }
            let mut node = opening.fork();
            for (i, actions) in line.iter_mut().enumerate() {
                if expired(deadline) {
                    return Ok(None);
                }
                if rotate && i > 0 {
                    relief::relieve(model, &mut node.state, shifts[i], actions)?;
                }
                if i == 0 {
                    if let Some((_, cached)) = self.first.iter().find(|(a, _)| a == actions) {
                        node = cached.fork();
                        continue;
                    }
                }
                let mut frame = Frame::new(model, node, pool, shifts[i], i + 1 == shifts.len())?;
                frame.prefer(pool, actions);
                let Some(choice) = frame.next(pool, usize::MAX) else {
                    continue 'line;
                };
                per_shift[i] += 1;
                let Some(child) = frame.evaluate(model, choice, shifts[i], 0)? else {
                    continue 'line;
                };
                if i == 0 && shifts.len() > 1 {
                    if self.first.len() == 16 {
                        self.first.pop_front();
                    }
                    self.first.push_back((actions.clone(), child.fork()));
                }
                node = child;
            }
            return Ok(Some(node));
        }
        Ok(None)
    }
}

fn push_unique(lines: &mut Vec<Line>, line: Line) {
    if !lines.contains(&line) {
        lines.push(line);
    }
}

fn with_opening(base: &Line, actions: &[Action]) -> Line {
    let mut line = base.clone();
    line[0].extend_from_slice(actions);
    line
}

fn control_room<'a>(model: &'a Model<'_>) -> Option<&'a Room> {
    model
        .rooms
        .iter()
        .find(|r| r.auto_assignment && r.kind == "CONTROL")
}

fn skilled_operators<'a>(model: &'a Model<'_>, kind: &str) -> impl Iterator<Item = i64> + 'a {
    model
        .shortlist
        .get(kind)
        .into_iter()
        .flatten()
        .filter_map(|&(id, skills)| (skills != 0).then_some(id))
}

fn shift_ap(shift: Shift) -> f64 {
    (shift.end - shift.start) as f64 * rules::mood::MOOD_AP_PER_POINT as f64 / 3600.0
}

fn room_speed(state: &mut PlayerState, room: &Room) -> i64 {
    (state
        .get_f64(&["building", "rooms", &room.kind, &room.id, "buff", "speed"])
        .unwrap_or_default()
        * 10000.0)
        .round() as i64
}

impl Frame {
    // 把启发式操作还原为本节点的座次与生产选择，再走同一枚举入口。
    // 即使前一班的换人改变了本班可选操作，也不会把树外方案当成证明下界。
    fn prefer(&mut self, pool: &[i64], actions: &[Action]) {
        write_preferred_digits(
            &mut self.digits,
            &self.rooms,
            &self.choices,
            self.choices_first,
            pool,
            actions,
        );
        debug_assert!(self.digits.iter().zip(&self.radix).all(|(d, n)| d < n));
    }
}

fn write_preferred_digits(
    digits: &mut [usize],
    rooms: &[Roster],
    choices: &[Vec<Action>],
    choices_first: bool,
    pool: &[i64],
    actions: &[Action],
) {
    let mut roster: Vec<_> = rooms.iter().map(|r| r.current.clone()).collect();
    let seats = roster.iter().map(Vec::len).sum::<usize>();
    let (recipe_offset, staff_offset) = if choices_first {
        (0, choices.len())
    } else {
        (seats, 0)
    };
    for action in actions {
        if let Action::Assign(id, ids) = action {
            let Some(i) = rooms.iter().position(|r| &r.id == id) else {
                continue;
            };
            let team: Vec<_> = ids
                .iter()
                .map(|id| pool.binary_search(id).unwrap_or(0))
                .collect();
            for seat in roster.iter_mut().flatten() {
                if team.contains(seat) {
                    *seat = 0;
                }
            }
            for (seat, pick) in roster[i].iter_mut().zip(team) {
                *seat = pick;
            }
        } else {
            let mut choice = action.clone();
            if let Action::Formula(_, _, count) = &mut choice {
                *count = None;
            }
            for (i, row) in choices.iter().enumerate() {
                if let Some(pos) = row.iter().position(|a| *a == choice) {
                    digits[recipe_offset + i] = pos + 1;
                }
            }
        }
    }
    for ((digit, old), pick) in digits[staff_offset..staff_offset + seats]
        .iter_mut()
        .zip(rooms.iter().flat_map(|r| &r.current))
        .zip(roster.into_iter().flatten())
    {
        *digit = if pick == *old {
            0
        } else if pick == 0 {
            *old
        } else {
            pick
        };
    }
}
