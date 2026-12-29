//! 固定布局的联合排班证明。迭代遍历决策树，不预先展开人员排列或跨班笛卡尔积。

mod cell;
mod certificate;
mod cursor;
mod envelope;
mod gold_requirement;
mod guide;
mod journal;
mod seed_seat;
mod session;
mod trade_opening;
mod work;

use super::*;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
    time::{Duration, Instant},
};

use self::cell::CellBounds;
pub(crate) use cell::RootCell;
pub(super) use certificate::Trace;
pub(crate) use certificate::{binding, ReportInput, Request};
use certificate::{rank_value, Choice};
pub(super) use session::run;

struct Roster {
    id: String,
    production: bool,
    manufacturing: bool,
    control: bool,
    // 每个座位记录原干员在人员池中的位置。枚举时先尝试原班表。
    current: Vec<usize>,
}

impl Roster {
    fn opening_speed(&self, state: &mut PlayerState, start: i64) -> Option<f64> {
        let stamp = state.get_i64(&["building", "rooms", "TRADING", &self.id, "lastUpdateTime"])?;
        if stamp < start {
            return None;
        }
        state.get_f64(&["building", "rooms", "TRADING", &self.id, "buff", "speed"])
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Cursor {
    digits: Vec<usize>,
    done: bool,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Frontier {
    version: u32,
    binding: String,
    unpruned: bool,
    path: Vec<Choice>,
    cursors: Vec<Cursor>,
}

#[derive(Default)]
struct GoldRecipeFilter {
    axes: Vec<(usize, BTreeSet<usize>)>,
    impossible: bool,
}

fn gold_recipe_at_start(
    model: &Model<'_>,
    state: &mut PlayerState,
    room: &Room,
    actions: &[Action],
) -> Option<bool> {
    let explicit = actions.iter().rev().find_map(|action| match action {
        Action::Formula(slot, recipe, _) if slot == &room.id => Some(recipe.as_str()),
        _ => None,
    });
    let stored;
    let id = if let Some(recipe) = explicit.or(room.production.mandatory.as_deref()) {
        recipe
    } else {
        stored = current_formula(state, &room.id)?;
        stored.as_str()
    };
    Some(model.formulas.get(id)?.item_id == GOLD_BAR)
}

fn gold_recipe_digits(default: bool, choices: impl IntoIterator<Item = bool>) -> BTreeSet<usize> {
    std::iter::once(default)
        .chain(choices)
        .enumerate()
        .filter_map(|(digit, gold)| gold.then_some(digit))
        .collect()
}

struct FactoryPairs<'a> {
    rows: &'a [Option<Vec<i64>>],
    projections: &'a [Option<work::ImprovementPair>],
    caps: [Option<i64>; 3],
    compatible: u32,
}

impl FactoryPairs<'_> {
    fn observe(&mut self, station: usize, cap: i64) -> bool {
        self.compatible = work::filter_factory_pairs(self.rows, self.compatible, station, cap);
        let Some(out) = self.caps.get_mut(station) else {
            return false;
        };
        *out = Some(out.map_or(cap, |prior| prior.min(cap)));
        true
    }

    fn filter_batches(&mut self) {
        for (i, row) in self.projections.iter().enumerate() {
            let mask = 1_u32 << i;
            if self.compatible & mask != 0
                && row.as_ref().is_some_and(|pair| !pair.fits(&self.caps))
            {
                self.compatible &= !mask;
            }
        }
    }

    fn limit(&mut self, station: usize, cap: i64) {
        if self.observe(station, cap) {
            self.filter_batches();
        }
    }
}

fn combine_factory_floors(
    previous: Option<Vec<Option<Vec<i64>>>>,
    actual: Option<&[Option<Vec<i64>>]>,
) -> Option<Vec<Option<Vec<i64>>>> {
    let Some(actual) = actual else {
        return previous;
    };
    let Some(mut previous) = previous else {
        return Some(actual.to_vec());
    };
    if previous.len() != actual.len() {
        return Some(previous);
    }
    for (left, right) in previous.iter_mut().zip(actual) {
        let Some(right) = right else {
            continue;
        };
        match left {
            Some(left) if left.len() == right.len() => {
                for (l, r) in left.iter_mut().zip(right) {
                    *l = (*l).max(*r);
                }
            }
            None => *left = Some(right.clone()),
            _ => {} // Inconsistent dimensions cannot justify a stronger cut.
        }
    }
    Some(previous)
}

fn changes_upper(
    mut upper: candidates::Rank,
    existing: usize,
    guaranteed: usize,
) -> candidates::Rank {
    upper.4 = upper.4.min(-(existing as i128) - guaranteed as i128);
    upper
}

fn recipe_trajectory_blocked(
    row: &[Option<candidates::Rank>],
    mask: Option<usize>,
    incumbent: Option<candidates::Rank>,
) -> bool {
    mask.and_then(|index| row.get(index))
        .is_some_and(|upper| upper.is_none_or(|rank| incumbent.is_some_and(|old| rank <= old)))
}

type FinalPremium = (i64, i64, BTreeSet<String>);

fn merge_final_premium(
    current: &mut Option<FinalPremium>,
    candidate: Option<FinalPremium>,
) -> bool {
    let Some((holder, need, stations)) = candidate else {
        return false;
    };
    if let Some((previous, required, eligible)) = current {
        if *previous != holder {
            return false;
        }
        *required = (*required).max(need);
        eligible.retain(|site| stations.contains(site));
    } else {
        *current = Some((holder, need, stations));
    }
    true
}

macro_rules! prune_counters {
    (root { $($root:ident => $root_key:literal,)* } frames { $($name:ident => $key:literal,)* }) => {
        #[derive(Default, Debug)]
        pub(crate) struct Prunes {
            $(pub(crate) $root: usize,)*
            $(pub(crate) $name: usize,)*
        }

        impl Prunes {
            fn merge(&mut self, frame: &Self, include_gold: bool) {
                if include_gold {
                    $(self.$root = self.$root.saturating_add(frame.$root);)*
                }
                $(self.$name = self.$name.saturating_add(frame.$name);)*
            }

            fn write(&self, report: &mut Value) {
                $(report[$root_key] = json!(self.$root);)*
                $(report[$key] = json!(self.$name);)*
            }
        }
    };
}

prune_counters! {
    root {
        gold_role => "prunedGoldRolePrefixes",
        gold_packing => "prunedGoldPackingPrefixes",
    }
    frames {
        premium_role => "prunedOpeningPremiumPrefixes",
        premium_crew_work => "prunedPremiumCrewWorkPrefixes",
        premium_crew_order => "prunedPremiumCrewOrderPrefixes",
        repeat_premium => "prunedRepeatedPremiumPrefixes",
        gold_recipe => "prunedRequiredGoldRecipePrefixes",
        recipe_trajectory => "prunedRecipeTrajectoryPrefixes",
        opening_factory_work => "prunedOpeningFactoryWorkPrefixes",
        final_factory_work => "prunedFinalFactoryWorkPrefixes",
        post_action_factory => "prunedPostActionFactoryChoices",
        joint_factory_recipe => "prunedJointFactoryRecipePrefixes",
    }
}

fn cached_bound<K: Ord, V: Copy>(
    cache: &mut BTreeMap<K, V>,
    key: K,
    capacity: usize,
    compute: impl FnOnce(&K) -> V,
) -> V {
    if let Some(&value) = cache.get(&key) {
        return value;
    }
    let value = compute(&key);
    if cache.len() >= capacity {
        cache.clear();
    }
    cache.insert(key, value);
    value
}

struct Frame {
    node: Node,
    opening_action_prefix: RefCell<Option<OpeningPrefix>>,
    rooms: Vec<Roster>,
    choices: Vec<Vec<Action>>,
    choices_first: bool,
    cell: Option<CellBounds>,
    opening_gold: Option<gold_requirement::GoldRequirement>,
    prunes: Prunes,
    cursor_cache: cursor::Cache,
    no_repeat_premium: Option<(i64, String)>,
    final_premium: Option<FinalPremium>,
    requires_fresh_boundary_lock: bool,
    gold_recipes: Option<GoldRecipeFilter>,
    digits: Vec<usize>,
    radix: Vec<usize>,
    floors: Vec<i64>,
    modes: Vec<Option<bool>>,
    done: bool,
    ceiling: Option<candidates::Rank>,
    recipe_cases: Option<work::RecipeCases>,
    final_recipe_ranks: Option<Vec<Option<candidates::Rank>>>,
    recipe_mask_key: Option<(Vec<usize>, Option<usize>)>,
    opening_factory_minimums: Option<Vec<Option<Vec<i64>>>>,
    first_factory_pairs: Option<Vec<Vec<Option<Vec<i64>>>>>,
    improvement_factory_pairs: Option<Vec<Vec<Option<work::ImprovementPair>>>>,
    final_factory_frame: bool,
    work_interval_start: i64,
    // 已固定贸易站的生产前缀用 None，只固定部分制造站的前缀按长度区分。
    prefix_limits: BTreeMap<Option<usize>, (Vec<usize>, Option<candidates::Rank>)>,
}

impl Frame {
    fn new(
        model: &Model<'_>,
        node: Node,
        pool: &[i64],
        shift: Shift,
        terminal: bool,
    ) -> Result<Self> {
        Self::with_order(model, node, pool, shift, terminal, 4)
    }

    fn with_order(
        model: &Model<'_>,
        mut node: Node,
        pool: &[i64],
        shift: Shift,
        terminal: bool,
        order: u32,
    ) -> Result<Self> {
        let mut rooms = Vec::new();
        let mut choices = Vec::new();
        let mut radix = Vec::new();
        let mut modes = vec![None];
        let options = model.options;
        let goal = model.reserve.max(options.end_gold_reserve.unwrap_or(0));
        let mut floors = vec![if terminal { goal } else { model.reserve }];
        if !terminal && shift.visit_at_end && goal > model.reserve {
            floors.push(goal);
        }
        if shift.can_plan() {
            if options.orundum.is_some() {
                modes = vec![Some(false), Some(true)];
            }
            for r in &model.rooms {
                if r.auto_assignment && model.staff_limit(&node) != 0 {
                    let mut seats = room_ids(&mut node.state, &r.id);
                    ensure!(seats.len() <= r.seats, "overcapacity in {}", r.id);
                    seats.resize(r.seats, -1);
                    let current = seats
                        .into_iter()
                        .map(|id| {
                            pool.binary_search(&id)
                                .map_err(|_| anyhow::anyhow!("ineligible occupant in {}", r.id))
                        })
                        .collect::<Result<Vec<_>>>()?;
                    rooms.push(Roster {
                        id: r.id.clone(),
                        production: matches!(r.kind.as_str(), "MANUFACTURE" | "TRADING"),
                        manufacturing: r.kind == "MANUFACTURE",
                        control: r.kind == "CONTROL",
                        current,
                    });
                    radix.extend(std::iter::repeat_n(pool.len(), r.seats));
                }
                if r.kind == "TRADING"
                    && options
                        .orundum
                        .as_ref()
                        .is_none_or(|o| o.trade_slot != r.id)
                    && node
                        .state
                        .get_str(&["building", "rooms", "TRADING", &r.id, "strategy"])
                        .is_some_and(|s| s != "O_GOLD")
                {
                    choices.push(vec![Action::TradeGold(r.id.clone())]);
                }
                if r.kind == "MANUFACTURE" && !r.production.options.is_empty() {
                    let current = current_formula(&mut node.state, &r.id);
                    let active =
                        node.state
                            .get_i64(&["building", "rooms", "MANUFACTURE", &r.id, "state"])
                            == Some(1);
                    let mut recipes = Vec::new();
                    for (i, recipe) in r.production.options.iter().enumerate() {
                        if active && current.as_ref() == Some(recipe) {
                            continue;
                        }
                        if !r.production.enabled
                            && i > 0
                            && (!active || current.as_ref() != r.production.options.first())
                        {
                            continue;
                        }
                        recipes.push(Action::Formula(r.id.clone(), recipe.clone(), None));
                    }
                    if !recipes.is_empty() {
                        choices.push(recipes);
                    }
                }
            }
        }
        // 工厂前缀可排除全部辅助房后缀，已有游标仍须使用原顺序。
        match order {
            1 => rooms.sort_by_key(|r| r.production),
            2 => rooms.sort_by_key(|r| !r.manufacturing),
            5 => rooms.sort_by_key(|r| {
                if r.production && !r.manufacturing {
                    0
                } else if r.control {
                    1
                } else if r.manufacturing {
                    2
                } else {
                    3
                }
            }),
            _ => rooms.sort_by_key(|r| {
                if r.manufacturing {
                    0
                } else if r.production {
                    1
                } else {
                    2
                }
            }),
        }
        // 配方和贸易策略的第零项为不操作。强制配方由 evaluate 统一应用。
        let choices_first = order >= 4;
        if choices_first {
            radix.splice(0..0, choices.iter().map(|row| row.len() + 1));
        } else {
            radix.extend(choices.iter().map(|row| row.len() + 1));
        }
        radix.extend([modes.len(), floors.len()]);
        Ok(Self {
            node,
            opening_action_prefix: RefCell::new(None),
            rooms,
            choices,
            choices_first,
            cell: None,
            opening_gold: None,
            prunes: Prunes::default(),
            cursor_cache: cursor::Cache::default(),
            no_repeat_premium: None,
            final_premium: None,
            requires_fresh_boundary_lock: false,
            gold_recipes: None,
            digits: vec![0; radix.len()],
            radix,
            floors,
            modes,
            done: false,
            ceiling: None,
            recipe_cases: None,
            final_recipe_ranks: None,
            recipe_mask_key: None,
            opening_factory_minimums: None,
            first_factory_pairs: None,
            improvement_factory_pairs: None,
            final_factory_frame: false,
            work_interval_start: shift.start,
            prefix_limits: BTreeMap::new(),
        })
    }

    fn enter_cell(&mut self, scope: &RootCell) -> Result<()> {
        let bounds = scope.compile(&self.radix)?;
        self.digits.clone_from(&bounds.lower);
        self.cell = Some(bounds);
        Ok(())
    }

    fn outside_cell(&self) -> bool {
        self.cell
            .as_ref()
            .is_some_and(|cell| !cell.contains(&self.digits))
    }

    // 前缀非法时直接跳过其所有后缀；只有最高位进位才算穷尽普通节点。
    fn skip_prefix(&mut self, before: &[usize], end: usize) {
        self.digits.clone_from_slice(before);
        self.done = false;
        self.advance(end);
    }

    fn advance(&mut self, through: usize) {
        self.digits[through + 1..].fill(0);
        for i in (0..=through).rev() {
            self.digits[i] += 1;
            if self.digits[i] < self.radix[i] {
                self.done = self.outside_cell();
                return;
            }
            self.digits[i] = 0;
        }
        self.done = true;
    }

    fn seek_required_seat(&mut self, index: usize, at_or_after: Option<usize>) {
        if self
            .cell
            .as_ref()
            .is_some_and(|cell| index < cell.fixed_prefix_len)
            || at_or_after.is_none()
        {
            if index == 0 {
                self.done = true;
            } else {
                self.advance(index - 1);
            }
        } else if let Some(next) = at_or_after {
            debug_assert!(next > self.digits[index] && next < self.radix[index]);
            self.digits[index] = next;
            self.digits[index + 1..].fill(0);
            self.done = self.outside_cell();
        }
    }

    fn remaining_ceiling(&self) -> Option<candidates::Rank> {
        let mut rank = self.ceiling?;
        // After the zero prefix, all remaining choices require at least one
        // optional start action (not counting the mode and delivery floor).
        if self.digits[..self.digits.len() - 2].iter().any(|&d| d != 0) {
            rank.4 = rank.4.min(-(self.node.changes as i128) - 1);
        }
        Some(rank)
    }

    fn roster_pick(old: usize, digit: usize) -> usize {
        if digit == 0 {
            old
        } else if digit == old {
            0
        } else {
            digit
        }
    }

    fn required_seat_digit(
        pool: &[i64],
        used: &BTreeSet<usize>,
        id: i64,
        old: usize,
        cursor: usize,
    ) -> Option<usize> {
        let member = pool.binary_search(&id).ok()?;
        if member == 0 || used.contains(&member) {
            return None;
        }
        let choice = if member == old { 0 } else { member };
        (choice >= cursor).then_some(choice)
    }

    fn next(&mut self, pool: &[i64], cap: usize) -> Option<Choice> {
        self.next_with_cursor(pool, cap, false, None, None, None, None)
            .map(|(choice, _)| choice)
    }

    fn staff_offset(&self) -> usize {
        if self.choices_first {
            self.choices.len()
        } else {
            0
        }
    }

    fn recipe_prefix_digit(&self) -> Option<usize> {
        if self.choices_first {
            self.choices.len().checked_sub(1)
        } else {
            None
        }
    }

    fn factory_digits(&self) -> Vec<(String, usize)> {
        let mut end = self.staff_offset();
        let mut positions = Vec::new();
        for room in &self.rooms {
            end += room.current.len();
            if room.manufacturing && end > 0 {
                positions.push((room.id.clone(), end - 1));
            }
        }
        positions
    }

    fn last_production_digit(&self) -> Option<usize> {
        let mut end = self.staff_offset();
        let mut last = None;
        for room in &self.rooms {
            end += room.current.len();
            if room.production && end > 0 {
                last = Some(end - 1);
            }
        }
        last
    }

    fn require_gold_recipes(&mut self, model: &Model<'_>) {
        if !self.choices_first {
            return;
        }
        let mut filter = GoldRecipeFilter::default();
        for room in model.rooms.iter().filter(|r| r.kind == "MANUFACTURE") {
            let Some(default) = gold_recipe_at_start(model, &mut self.node.state, room, &[]) else {
                return;
            };
            if let Some((index, choices)) = self.choices.iter().enumerate().find(|(_, row)| {
                row.first()
                    .is_some_and(|a| matches!(a, Action::Formula(slot, _, _) if slot == &room.id))
            }) {
                let Some(gold) = choices
                    .iter()
                    .map(|a| {
                        gold_recipe_at_start(
                            model,
                            &mut self.node.state,
                            room,
                            std::slice::from_ref(a),
                        )
                    })
                    .collect::<Option<Vec<_>>>()
                else {
                    return;
                };
                let allowed = gold_recipe_digits(default, gold);
                if allowed.len() != choices.len() + 1 {
                    filter.axes.push((index, allowed));
                }
            } else if !default {
                filter.impossible = true;
            }
        }
        self.gold_recipes = Some(filter);
    }

    fn repeat_premium_ban(
        req: Option<&gold_requirement::GoldRequirement>,
        state: &mut PlayerState,
    ) -> Option<(i64, String)> {
        req?.first_premium.as_ref()?.repeat_ban(state)
    }

    fn witness_meets_gold_roles(
        &self,
        choice: &Choice,
        pool: &[i64],
        gold: &gold_requirement::GoldRequirement,
    ) -> bool {
        let mut controller = false;
        let mut hunters = 0;
        let mut premium_found = gold.first_premium.is_none();
        for room in &self.rooms {
            let chosen = choice
                .actions
                .iter()
                .find_map(|action| match action {
                    Action::Assign(slot, ids) if slot == &room.id => Some(ids.clone()),
                    _ => None,
                })
                .unwrap_or_else(|| room.current.iter().map(|&i| pool[i]).collect());
            controller |= room.control && chosen.contains(&gold.controller);
            premium_found |= gold
                .first_premium
                .as_ref()
                .is_some_and(|req| req.stations.contains(&room.id) && chosen.contains(&req.holder));
            if room.manufacturing {
                if !gold.factory_can_reach(chosen.iter().copied(), 0, |_| false) {
                    return false;
                }
                hunters += chosen
                    .iter()
                    .filter(|id| gold.hunters.contains(*id))
                    .count();
            }
        }
        controller && hunters >= gold.min_hunters && premium_found
    }

    /// Upper bound uniform on a raw cell's feasible recipe prefixes. Keep
    /// canonical raw axes (including aliases) and fail open on unknown masks.
    fn scoped_recipe_ceiling(
        &mut self,
        scope: &RootCell,
        model: &Model<'_>,
        work: &work::Work,
        ranks: &[Option<candidates::Rank>],
    ) -> Option<Option<candidates::Rank>> {
        if !self.choices_first {
            return None;
        }
        let mut ranges = Vec::new();
        let mut count = 1_usize;
        for (i, _) in self.choices.iter().enumerate() {
            let (lo, hi) = if let Some(&digit) = scope.prefix.get(i) {
                (digit, digit.checked_add(1)?)
            } else if i == scope.prefix.len() {
                scope.next_digit.map_or((0, self.radix[i]), |[a, b]| (a, b))
            } else {
                (0, self.radix[i])
            };
            if hi > self.radix[i] || lo >= hi {
                return None;
            }
            count = count.checked_mul(hi - lo)?;
            if count > 256 {
                return None;
            }
            ranges.push((lo, hi));
        }
        let mut digits: Vec<_> = ranges.iter().map(|&(lo, _)| lo).collect();
        let mut best = None;
        for _ in 0..count {
            let actions = self
                .choices
                .iter()
                .zip(&digits)
                .filter_map(|(row, digit)| {
                    digit
                        .checked_sub(1)
                        .and_then(|index| row.get(index))
                        .cloned()
                })
                .collect::<Vec<_>>();
            let mask = work.opening_mask(model, &mut self.node.state, &actions)?;
            best = best.max(*ranks.get(mask)?);
            for (index, digit) in digits.iter_mut().enumerate().rev() {
                *digit += 1;
                if *digit < ranges[index].1 {
                    break;
                }
                *digit = ranges[index].0;
            }
        }
        Some(best)
    }

    fn current_recipe_mask(&mut self, model: &Model<'_>, work: &work::Work) -> Option<usize> {
        if !self.choices_first {
            return None;
        }
        let digits = &self.digits[..self.choices.len()];
        if self
            .recipe_mask_key
            .as_ref()
            .is_none_or(|(key, _)| key != digits)
        {
            let actions = self
                .choices
                .iter()
                .zip(digits)
                .filter_map(|(row, digit)| {
                    digit
                        .checked_sub(1)
                        .and_then(|index| row.get(index))
                        .cloned()
                })
                .collect::<Vec<_>>();
            let mask = work.opening_mask(model, &mut self.node.state, &actions);
            self.recipe_mask_key = Some((digits.to_vec(), mask));
        }
        self.recipe_mask_key.as_ref().and_then(|(_, mask)| *mask)
    }

    fn premium_crew(&self) -> Option<(i64, i64)> {
        self.final_premium
            .as_ref()
            .map(|&(holder, need, _)| (holder, need))
            .or_else(|| {
                self.opening_gold
                    .as_ref()
                    .and_then(|r| r.first_premium.as_ref())
                    .map(|p| (p.holder, p.first_new_required))
            })
    }
}

// 只缓存已经完整遍历的子树。淘汰条目只会重复计算，不改变证明范围。
struct Completed {
    depth: usize,
    node: Node,
}

impl Completed {
    fn covers(&self, depth: usize, next: &Node, staff_limited: bool) -> bool {
        let prev = &self.node;
        self.depth == depth
            && prev.changes <= next.changes
            && (!staff_limited || prev.staff_room_changes <= next.staff_room_changes)
            && prev.lmd == next.lmd
            && prev.exp == next.exp
            && prev.bars == next.bars
            && prev.orundum == next.orundum
            && prev.drones == next.drones
            && prev.recovered == next.recovered
            && prev.orundum_materials_spent == next.orundum_materials_spent
            && prev.state.same_ordered_values(&next.state)
    }
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FirstTurnBoundary {
    simulated_openings: usize,
    rejected_openings: usize,
    post_action_trade_checks: usize,
    post_action_trade_cuts: usize,
    admitted_second_visits: usize,
    second_bound_cuts: usize,
    second_frames_with_actual_factory_floors: usize,
    second_frames_with_actual_trade_floors: usize,
    second_frames_with_gross_cash_caps: usize,
    greatest_gross_cash_cap_reduction: i64,
    coupled_opening_trade_frames: usize,
    greatest_opening_premium_reduction: i64,
    coupled_terminal_trade_frames: usize,
    greatest_terminal_premium_reduction: i64,
    cuts_below_cash_floor: usize,
    greatest_cash_upper_at_cut: Option<i64>,
}

impl FirstTurnBoundary {
    fn observe_trade(&mut self, depth: usize, group: &envelope::Ceiling) {
        if depth == 0 && group.opening_trade_premium_reduction > 0 {
            self.coupled_opening_trade_frames += 1;
            self.greatest_opening_premium_reduction = self
                .greatest_opening_premium_reduction
                .max(group.opening_trade_premium_reduction);
        }
        if depth > 0 && group.terminal_trade_premium_reduction > 0 {
            self.coupled_terminal_trade_frames += 1;
            self.greatest_terminal_premium_reduction = self
                .greatest_terminal_premium_reduction
                .max(group.terminal_trade_premium_reduction);
        }
    }
}

/// This typed outcome is only constructed after a freshly visited cell has
/// ruled out every feasible terminal. A timeout or resume never returns it.
#[derive(Debug)]
pub(crate) struct EmptyCell {
    pub(crate) version: u32,
    pub(crate) binding: String,
    pub(crate) scope: RootCell,
    pub(crate) radices: Vec<usize>,
    pub(crate) tail_radices: Option<Vec<usize>>,
    pub(crate) evaluated: usize,
    pub(crate) first_boundary: FirstTurnBoundary,
    pub(crate) prunes: Prunes,
}

impl std::fmt::Display for EmptyCell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "root proof cell is infeasible after {} evaluations",
            self.evaluated
        )
    }
}

impl std::error::Error for EmptyCell {}

impl EmptyCell {
    pub(crate) fn report(&self) -> Value {
        let mut report = json!({"kind": "infeasible_root_proof_cell", "provenOptimal": false,
            "optimalityProof": {"complete": false, "primaryObjectiveProven": false,
                "termination": "cell_exhausted", "evaluated": self.evaluated, "firstTurnBoundary":self.first_boundary}});
        let proof = &mut report["optimalityProof"];
        self.prunes.write(proof);
        proof["rootCell"] = json!({"version": self.version, "binding": self.binding, "prefix": self.scope.prefix,
            "nextDigit": self.scope.next_digit, "tail": self.scope.tail, "radices": self.radices,
            "tailRadices": self.tail_radices, "complete": true, "infeasible": true});
        report
    }
}

#[derive(Debug)]
pub(crate) struct UnfinishedCell {
    pub(crate) version: u32,
    pub(crate) binding: String,
    pub(crate) scope: RootCell,
    pub(crate) radices: Vec<usize>,
    pub(crate) tail_radices: Option<Vec<usize>>,
    pub(crate) evaluated: usize,
    pub(crate) first_boundary: FirstTurnBoundary,
    pub(crate) prunes: Prunes,
    pub(crate) cutoff: &'static str,
    pub(crate) next_unresolved: Option<Vec<usize>>,
}
impl std::fmt::Display for UnfinishedCell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "proof stopped at the {} limit after {} cell evaluations; feasibility unknown",
            self.cutoff, self.evaluated
        )
    }
}
impl std::error::Error for UnfinishedCell {}

pub(super) struct Proof {
    pub(super) complete: bool,
    pub(super) report: Value,
}

fn expired(deadline: Option<Instant>) -> bool {
    deadline.is_some_and(|end| Instant::now() >= end)
}

/// Immutable root-only preparation, shared by one scan or cover over the
/// same actual input objects. No frame, incumbent or result enters it.
#[derive(Default)]
pub(crate) struct RootPreparation {
    data: RefCell<Option<PreparedEnvelope>>,
    gold_requirement: RefCell<Option<Option<gold_requirement::GoldRequirement>>>,
    replayed_seed: RefCell<Option<ScopedSeedCache>>,
    pub(crate) builds: Cell<usize>,
    pub(crate) recipe_diagnostics: RefCell<Option<Value>>,
    pub(crate) opening_gold_diagnostics: RefCell<Option<Value>>,
    independent_opening_trade: RefCell<Option<Option<gold_requirement::OpeningPremium>>>,
    compared_recipe_cases: RefCell<Option<Option<work::RecipeCases>>>,
    pub(crate) compared_recipe_diagnostics: RefCell<Option<Value>>,
}
struct ScopedSeedCache {
    binding: String,
    key: Vec<u8>,
    node: Node,
    checked_bounds: bool,
}
struct PreparedEnvelope {
    binding: String,
    envelope: Option<Rc<envelope::Envelope>>,
}
impl RootPreparation {
    fn get_or_build(
        &self,
        binding: &str,
        build: impl FnOnce() -> Option<envelope::Envelope>,
    ) -> Result<Option<Rc<envelope::Envelope>>> {
        if let Some(known) = self.data.borrow().as_ref() {
            ensure!(
                known.binding == binding,
                "proof preparation binding differs"
            );
            return Ok(known.envelope.clone());
        }
        let envelope = build().map(Rc::new);
        self.builds.set(self.builds.get().saturating_add(1));
        *self.data.borrow_mut() = Some(PreparedEnvelope {
            binding: binding.to_owned(),
            envelope: envelope.clone(),
        });
        Ok(envelope)
    }
}
