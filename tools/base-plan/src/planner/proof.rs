//! 固定布局的联合排班证明。迭代遍历决策树，不预先展开人员排列或跨班笛卡尔积。
use super::*;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
    time::{Duration, Instant},
};

include!("proof/receipts.rs");
mod envelope;
mod guide;
include!("proof/resource_bounds.rs");
mod session;
mod work;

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
    gold_packing_cache: BTreeMap<gold_requirement::GoldPackingKey, bool>,
    profiled_trade_pool: Option<bool>,
    trade_opening_clock: Option<Option<rules::trading::CrewOrderClock>>,
    trade_seat_catalog: BTreeMap<String, Option<rules::trading::CrewSeatCatalog>>,
    trade_after_factories: BTreeMap<Vec<usize>, bool>,
    trade_order_team_cap: BTreeMap<String, (Vec<i64>, Option<i64>)>,
    trade_clock_cut_by_teams: BTreeMap<(Vec<(String, Vec<i64>)>, i64, bool), bool>,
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
    opening_factory_peaks: BTreeMap<String, (Vec<i64>, Option<i64>)>,
    fixed_control_bases: BTreeMap<Vec<Vec<i64>>, Option<i64>>,
    fixed_trade_control_bases: BTreeMap<Vec<Vec<i64>>, Option<i64>>,
    unprofiled_factory_pool: Option<Vec<i64>>,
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
            gold_packing_cache: BTreeMap::new(),
            profiled_trade_pool: None,
            trade_opening_clock: None,
            trade_seat_catalog: BTreeMap::new(),
            trade_after_factories: BTreeMap::new(),
            trade_order_team_cap: BTreeMap::new(),
            trade_clock_cut_by_teams: BTreeMap::new(),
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
            opening_factory_peaks: BTreeMap::new(),
            fixed_control_bases: BTreeMap::new(),
            fixed_trade_control_bases: BTreeMap::new(),
            unprofiled_factory_pool: None,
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

    fn changes_blocked(
        &self,
        local: Option<candidates::Rank>,
        incumbent: Option<candidates::Rank>,
        guaranteed: usize,
    ) -> bool {
        incumbent.is_some_and(|reference| {
            self.ceiling
                .into_iter()
                .chain(local)
                .any(|upper| changes_upper(upper, self.node.changes, guaranteed) <= reference)
        })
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

    fn next_with_cursor(
        &mut self,
        pool: &[i64],
        cap: usize,
        capture: bool,
        trade_work: Option<(&rules::trading::LongOrderBound, i64, i64)>,
        trajectory: Option<(&Model<'_>, &work::Work, Option<candidates::Rank>)>,
        recipe_ranks: Option<&[Option<candidates::Rank>]>,
        deadline: Option<Instant>,
    ) -> Option<(Choice, Option<Vec<usize>>)> {
        let premium_crew = self.premium_crew();
        let requires_fresh_boundary_lock = self.requires_fresh_boundary_lock
            || self
                .opening_gold
                .as_ref()
                .and_then(|g| g.first_premium.as_ref())
                .is_some_and(|premium| premium.requires_fresh_boundary_lock);
        let factories_before_other_rooms =
            self.rooms.iter().take_while(|r| r.manufacturing).count();
        let joint_factory_count = self
            .rooms
            .iter()
            .take_while(|r| r.manufacturing && r.current.len() == 3)
            .count();
        let joint_factory_pack = joint_factory_count == 3
            && self.rooms.iter().filter(|r| r.manufacturing).count() == 3
            && self.opening_gold.as_ref().is_some_and(|req| {
                req.production.as_ref().is_none_or(|plan| {
                    self.rooms
                        .iter()
                        .filter(|r| r.manufacturing)
                        .all(|r| plan.rooms.contains(&r.id))
                })
            });
        if self.opening_gold.as_ref().is_some_and(|req| {
            req.production_impossible
                || req
                    .first_trade_factory_footprints
                    .as_ref()
                    .is_some_and(Vec::is_empty)
                || req
                    .first_premium
                    .as_ref()
                    .is_some_and(|premium| premium.stations.is_empty())
        }) {
            self.prunes.premium_role += 1;
            self.prunes.gold_role += 1;
            self.done = true;
        }
        'candidate: while !self.done {
            // 前缀跳过也可能超时，必须保留未访问的游标。
            if expired(deadline) {
                return None;
            }
            if self.outside_cell() {
                self.done = true;
                break;
            }
            if let Some(recipes) = &self.gold_recipes {
                if recipes.impossible {
                    self.prunes.gold_recipe = self.prunes.gold_recipe.saturating_add(1);
                    self.done = true;
                    break;
                }
                let invalid = recipes.axes.iter().find_map(|(axis, allowed)| {
                    let digit = self.digits[*axis];
                    (!allowed.contains(&digit))
                        .then(|| (*axis, allowed.range(digit..).next().copied()))
                });
                if let Some((axis, next)) = invalid {
                    self.prunes.gold_recipe = self.prunes.gold_recipe.saturating_add(1);
                    self.seek_required_seat(axis, next);
                    continue 'candidate;
                }
            }
            let active_mask = if self.final_recipe_ranks.is_some()
                || self.opening_factory_minimums.is_some()
                || recipe_ranks.is_some()
                || self.recipe_cases.is_some()
            {
                trajectory.and_then(|(model, work, _)| self.current_recipe_mask(model, work))
            } else {
                None
            };
            if let Some(((_, _, incumbent), bounds)) = trajectory
                .filter(|_| self.choices_first)
                .zip(self.final_recipe_ranks.as_ref())
            {
                let recipe_count = self.choices.len();
                if recipe_trajectory_blocked(bounds, active_mask, incumbent) {
                    self.prunes.recipe_trajectory = self.prunes.recipe_trajectory.saturating_add(1);
                    if let Some(last) = recipe_count.checked_sub(1) {
                        self.advance(last);
                    } else {
                        self.done = true;
                    }
                    continue 'candidate;
                }
            }
            let rank_reference = trajectory.and_then(|(_, _, reference)| reference);
            let local_rank = active_mask.and_then(|i| {
                recipe_ranks
                    .or_else(|| self.recipe_cases.as_ref().map(|c| c.ranks.as_slice()))?
                    .get(i)
                    .copied()
                    .flatten()
            });
            // 非零策略和配方各占一次操作。调入干员还须在目标房执行换人。
            let mut necessary_changes = if self.choices_first {
                self.digits[..self.choices.len()]
                    .iter()
                    .filter(|&&d| d != 0)
                    .count()
            } else {
                0
            };
            if self.choices_first
                && self.changes_blocked(local_rank, rank_reference, necessary_changes)
            {
                if let Some(last) = self.choices.len().checked_sub(1) {
                    self.advance(last);
                } else {
                    self.done = true;
                }
                continue 'candidate;
            }
            let mut used = BTreeSet::new();
            let mut staff = Vec::new();
            let mut factories: [Vec<i64>; 3] = Default::default();
            let mut complete_factories = 0;
            let mut factories_fixed_before_trade = 0;
            let mut index = self.staff_offset();
            let mut final_premium = self.final_premium.as_ref().map(|(_, _, stations)| {
                (
                    self.rooms
                        .iter()
                        .filter(|r| stations.contains(&r.id))
                        .map(|r| r.current.len())
                        .sum::<usize>(),
                    false,
                )
            });
            if final_premium == Some((0, false)) {
                self.prunes.premium_role = self.prunes.premium_role.saturating_add(1);
                self.done = true;
                break;
            }
            let mut gold = self.opening_gold.as_ref().map(|req| {
                let across = |kind: fn(&Roster) -> bool| {
                    self.rooms
                        .iter()
                        .filter(|r| kind(r))
                        .map(|r| r.current.len())
                        .sum::<usize>()
                };
                let premium_seats = req.first_premium.as_ref().map_or(0, |prem| {
                    self.rooms
                        .iter()
                        .filter(|r| prem.stations.contains(&r.id))
                        .map(|r| r.current.len())
                        .sum()
                });
                (
                    req.min_hunters,
                    across(|r| r.manufacturing),
                    across(|r| r.control),
                    false,
                    premium_seats,
                    req.first_premium.is_none(),
                )
            });
            let factory_limits = active_mask
                .and_then(|mask| {
                    self.opening_factory_minimums
                        .as_ref()?
                        .get(mask)?
                        .as_deref()
                })
                .zip(trajectory.map(|(_, work, _)| work));
            let mut pairs = active_mask.and_then(|mask| {
                let rows = self.first_factory_pairs.as_ref()?.get(mask)?;
                if rows.len() > u32::BITS as usize {
                    return None;
                }
                let projections = self
                    .improvement_factory_pairs
                    .as_ref()
                    .and_then(|p| p.get(mask))
                    .filter(|p| p.len() <= u32::BITS as usize)
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                let compatible = rows.iter().enumerate().fold(0_u32, |bits, (i, row)| {
                    if row.is_some() {
                        bits | (1_u32 << i)
                    } else {
                        bits
                    }
                });
                Some(FactoryPairs {
                    rows,
                    projections,
                    compatible,
                    caps: [None; 3],
                })
            });
            let mut fixed_makers = Vec::<(String, usize, Vec<i64>)>::new();
            let mut fixed_production = Vec::<(String, Vec<i64>)>::new();
            let mut fixed_premium_crew: Option<(String, Vec<i64>, Vec<i64>, i64, f64)> = None;
            for room in &self.rooms {
                let floor = if room.manufacturing {
                    factory_limits.and_then(|(row, work)| {
                        let index = work.factory_index(&room.id)?;
                        Some((*row.get(index)?, index, work))
                    })
                } else {
                    None
                };
                let mut team = Vec::with_capacity(room.current.len());
                let mut changed = false;
                let mut forced_room_change = false;
                for (seat, &old) in room.current.iter().enumerate() {
                    let digit = self.digits[index];
                    let candidate_pick = |d| Self::roster_pick(old, d);
                    if room.manufacturing {
                        if let Some(domain) = self
                            .opening_gold
                            .as_ref()
                            .and_then(|r| r.station_roles.as_ref()?.get(&room.id))
                        {
                            if !domain.contains(&pool[candidate_pick(digit)]) {
                                let next = ((digit + 1)..self.radix[index]).find(|&d| {
                                    let pick = candidate_pick(d);
                                    (pick == 0 || !used.contains(&pick))
                                        && domain.contains(&pool[pick])
                                });
                                self.prunes.gold_packing += 1;
                                self.prunes.gold_role += 1;
                                self.seek_required_seat(index, next);
                                continue 'candidate;
                            }
                        }
                    }
                    let deadline = gold.as_ref().zip(self.opening_gold.as_ref()).and_then(
                        |(
                            &(
                                needed,
                                factory_left,
                                control_left,
                                controller_found,
                                premium_left,
                                premium_found,
                            ),
                            req,
                        )| {
                            let pick = |id| Self::required_seat_digit(pool, &used, id, old, digit);
                            if room.manufacturing && needed > 0 && needed == factory_left {
                                Some((req.hunters.iter().filter_map(|&id| pick(id)).min(), false))
                            } else if room.control && control_left == 1 && !controller_found {
                                Some((pick(req.controller), false))
                            } else if premium_left == 1 && !premium_found {
                                req.first_premium
                                    .as_ref()
                                    .filter(|prem| prem.stations.contains(&room.id))
                                    .map(|prem| (pick(prem.holder), true))
                            } else {
                                None
                            }
                        },
                    );
                    if let Some((target, premium)) =
                        deadline.filter(|(target, _)| *target != Some(digit))
                    {
                        // Every skipped digit has the same infeasible role
                        // prefix; seeking also respects fixed-cell prefixes.
                        self.prunes.gold_role = self.prunes.gold_role.saturating_add(1);
                        if premium {
                            self.prunes.premium_role = self.prunes.premium_role.saturating_add(1);
                        }
                        self.seek_required_seat(index, target);
                        continue 'candidate;
                    }
                    if let Some((&(holder, _, ref stations), &(1, false))) =
                        self.final_premium.as_ref().zip(final_premium.as_ref())
                    {
                        if stations.contains(&room.id) {
                            let target = Self::required_seat_digit(pool, &used, holder, old, digit);
                            if target != Some(digit) {
                                self.prunes.premium_role =
                                    self.prunes.premium_role.saturating_add(1);
                                self.seek_required_seat(index, target);
                                continue 'candidate;
                            }
                        }
                    }
                    let pick = Self::roster_pick(old, digit);
                    changed |= old != pick;
                    if (pick != 0 && !used.insert(pick)) || (changed && staff.len() >= cap) {
                        self.advance(index);
                        continue 'candidate;
                    }
                    let id = pool[pick];
                    if !forced_room_change && pick != 0 && pick != old {
                        forced_room_change = true;
                        necessary_changes += 1;
                        if self.changes_blocked(local_rank, rank_reference, necessary_changes) {
                            self.advance(index);
                            continue 'candidate;
                        }
                    }
                    if self
                        .no_repeat_premium
                        .as_ref()
                        .is_some_and(|(holder, slot)| *holder == id && slot == &room.id)
                    {
                        self.prunes.repeat_premium = self.prunes.repeat_premium.saturating_add(1);
                        self.advance(index);
                        continue 'candidate;
                    }
                    if let Some(((left, found), (holder, _, stations))) =
                        final_premium.as_mut().zip(self.final_premium.as_ref())
                    {
                        let allowed = stations.contains(&room.id);
                        if allowed {
                            *left -= 1;
                            *found |= id == *holder;
                        }
                        if (!allowed && id == *holder) || (!*found && *left == 0) {
                            self.prunes.premium_role = self.prunes.premium_role.saturating_add(1);
                            self.advance(index);
                            continue 'candidate;
                        }
                    }
                    let mut premium_impossible = false;
                    let impossible = gold.as_mut().zip(self.opening_gold.as_ref()).is_some_and(
                        |(
                            (
                                need,
                                manufacturing_left,
                                control_left,
                                controller_found,
                                premium_left,
                                premium_found,
                            ),
                            req,
                        )| {
                            if room.manufacturing {
                                *manufacturing_left -= 1;
                                if req.hunters.contains(&id) {
                                    *need = need.saturating_sub(1);
                                }
                            }
                            if room.control {
                                *control_left -= 1;
                                *controller_found |= id == req.controller;
                            }
                            let wrong_premium = req.first_premium.as_ref().is_some_and(|prem| {
                                let allowed = prem.stations.contains(&room.id);
                                if allowed {
                                    *premium_left -= 1;
                                    *premium_found |= id == prem.holder;
                                }
                                !allowed && id == prem.holder
                            });
                            premium_impossible =
                                wrong_premium || (!*premium_found && *premium_left == 0);
                            let must_manufacture = req
                                .first_premium
                                .as_ref()
                                .is_some_and(|p| p.busy_manufacturers.contains(&id));
                            *need > *manufacturing_left
                                || (!*controller_found && *control_left == 0)
                                || (!room.control && id == req.controller)
                                || (!room.manufacturing && must_manufacture)
                                || premium_impossible
                        },
                    );
                    let slow = room.manufacturing
                        && self.opening_gold.as_ref().is_some_and(|req| {
                            !req.factory_can_reach(
                                team.iter().copied().chain([id]),
                                room.current.len() - seat - 1,
                                |id| {
                                    pool.binary_search(&id)
                                        .is_ok_and(|position| !used.contains(&position))
                                },
                            )
                        });
                    if impossible || slow {
                        self.prunes.gold_role = self.prunes.gold_role.saturating_add(1);
                        if premium_impossible {
                            self.prunes.premium_role = self.prunes.premium_role.saturating_add(1);
                        }
                        self.advance(index);
                        continue 'candidate;
                    }
                    team.push(id);
                    if room.manufacturing && joint_factory_pack && complete_factories < 3 {
                        let req = self
                            .opening_gold
                            .as_ref()
                            .expect("factory roles checked above");
                        let known_index = req
                            .production
                            .as_ref()
                            .and_then(|plan| plan.rooms.iter().position(|name| name == &room.id));
                        let pos = known_index.unwrap_or(complete_factories);
                        factories[pos] = team.clone();
                        let mut cached_pack = |key| {
                            cached_bound(&mut self.gold_packing_cache, key, 2048, |key| {
                                req.packing_can_finish(key)
                            })
                        };
                        let mut possible = req.packing_key(&factories).is_none_or(&mut cached_pack);
                        if let Some(rows) = req
                            .first_trade_factory_footprints
                            .as_ref()
                            .filter(|_| possible)
                        {
                            possible = rows.iter().any(|reserved| {
                                // This join only sees manufacturers; not
                                // requiring a full Trade plan is deliberate.
                                if factories.iter().flatten().any(|id| reserved.contains(id)) {
                                    return false;
                                }
                                rows.len() > 32
                                    || reserved.is_empty()
                                    || req
                                        .packing_key_excluding(&factories, reserved)
                                        .is_none_or(&mut cached_pack)
                            });
                        }
                        if !possible {
                            self.prunes.gold_packing += 1;
                            self.prunes.gold_role += 1;
                            self.advance(index);
                            continue 'candidate;
                        }
                        if seat + 1 == room.current.len() {
                            complete_factories += 1;
                        }
                    }

                    if room.production && !room.manufacturing && seat + 1 < room.current.len() {
                        if let Some(((holder, need), (bound, start, seconds))) =
                            premium_crew.zip(trade_work)
                        {
                            if need > 0
                                && team.contains(&holder)
                                && *self
                                    .profiled_trade_pool
                                    .get_or_insert_with(|| bound.trade_candidates_known(pool))
                            {
                                let old = room.opening_speed(&mut self.node.state, start);
                                let required_opening_roles = self
                                    .opening_gold
                                    .as_ref()
                                    .filter(|_| self.final_premium.is_none());
                                let available = |id| {
                                    pool.binary_search(&id)
                                        .is_ok_and(|pos| !used.contains(&pos))
                                        && required_opening_roles.is_none_or(|req| {
                                            id != req.controller
                                                && req.first_premium.as_ref().is_none_or(|p| {
                                                    !p.busy_manufacturers.contains(&id)
                                                })
                                        })
                                };
                                let work_cap = old.and_then(|old| {
                                    let cap_team = bound.optimistic_holder_completion(
                                        &team,
                                        room.current.len() - seat - 1,
                                        available,
                                    )?;
                                    let prior =
                                        room.current.iter().map(|&i| pool[i]).collect::<Vec<_>>();
                                    let incoming = bound.required_locked_opening_work(
                                        &mut self.node.state,
                                        &room.id,
                                        start,
                                    );
                                    bound.crew_new_long_cap_after_incoming(
                                        &prior, &cap_team, old, seconds, incoming,
                                    )
                                });
                                if work_cap.is_some_and(|peak| peak < need) {
                                    self.prunes.premium_crew_work += 1;
                                    self.advance(index);
                                    continue 'candidate;
                                }
                                if old.is_some() {
                                    let clock = self.trade_opening_clock.get_or_insert_with(|| {
                                        bound.crew_order_clock(&mut self.node.state, start, seconds)
                                    });
                                    let cap = clock.as_ref().and_then(|clock| {
                                        let catalog = self
                                            .trade_seat_catalog
                                            .entry(room.id.clone())
                                            .or_insert_with(|| {
                                                bound.crew_seat_catalog(
                                                    clock,
                                                    &mut self.node.state,
                                                    &room.id,
                                                )
                                            });
                                        bound.partial_warm_holder_cap(
                                            clock,
                                            &room.id,
                                            catalog.as_ref()?,
                                            &team,
                                            need,
                                            available,
                                        )
                                    });
                                    if cap.is_some_and(|cap| cap < need) {
                                        self.prunes.premium_crew_order += 1;
                                        self.advance(index);
                                        continue 'candidate;
                                    }
                                }
                            }
                        }
                    }
                    if seat + 1 < room.current.len() {
                        if let Some((need, station, work)) =
                            floor.filter(|(need, _, _)| *need > 0 || pairs.is_some())
                        {
                            let left = room.current.len() - seat - 1;
                            let unknown = self.unprofiled_factory_pool.get_or_insert_with(|| {
                                pool.iter()
                                    .copied()
                                    .filter(|id| {
                                        *id > 0
                                            && work
                                                .speed
                                                .opening_member_rates
                                                .get(id)
                                                .is_none_or(Option::is_none)
                                    })
                                    .collect()
                            });
                            if let Some(cap) = work.partial_opening_crew_peak(
                                &mut self.node.state,
                                &room.id,
                                &team,
                                left,
                                self.work_interval_start,
                                unknown,
                                |id| {
                                    pool.binary_search(&id)
                                        .is_ok_and(|pos| !used.contains(&pos))
                                },
                            ) {
                                if let Some(pairs) = &mut pairs {
                                    pairs.limit(station, cap);
                                }
                                if cap < need
                                    || pairs.as_ref().is_some_and(|pairs| pairs.compatible == 0)
                                {
                                    if cap >= need {
                                        self.prunes.joint_factory_recipe += 1;
                                    }
                                    if self.final_factory_frame {
                                        self.prunes.final_factory_work += 1;
                                    } else {
                                        self.prunes.opening_factory_work += 1;
                                    }
                                    self.advance(index);
                                    continue 'candidate;
                                }
                            }
                        }
                    }
                    if seat + 1 == room.current.len() {
                        if room.manufacturing {
                            factories_fixed_before_trade += 1;
                            // Existing raw v4 prefixes enumerate every
                            // manufacturing room before any other staff.
                            if self.choices_first
                                && factories_fixed_before_trade <= factories_before_other_rooms
                                && factories_before_other_rooms == 3
                            {
                                let requirement = self
                                    .final_premium
                                    .as_ref()
                                    .map(|(_, need, stations)| (*need, stations, None))
                                    .or_else(|| {
                                        self.opening_gold.as_ref().and_then(|r| {
                                            r.first_premium.as_ref().map(|p| {
                                                (
                                                    p.first_new_required,
                                                    &p.stations,
                                                    Some(r.controller),
                                                )
                                            })
                                        })
                                    });
                                if let Some((
                                    (need, stations, reserved_center),
                                    (bound, start, seconds),
                                )) = requirement.zip(trade_work)
                                {
                                    if need > 0
                                        && !stations.is_empty()
                                        && *self.profiled_trade_pool.get_or_insert_with(|| {
                                            bound.trade_candidates_known(pool)
                                        })
                                    {
                                        let taken = used.iter().copied().collect::<Vec<_>>();
                                        let known = self.trade_after_factories.get(&taken).copied();
                                        let always_makers = self
                                            .opening_gold
                                            .as_ref()
                                            .filter(|r| r.min_hunters == r.hunters.len())
                                            .map(|r| &r.hunters);
                                        let impossible = known.unwrap_or_else(|| {
                                            let clock =
                                                self.trade_opening_clock.get_or_insert_with(|| {
                                                    bound.crew_order_clock(
                                                        &mut self.node.state,
                                                        start,
                                                        seconds,
                                                    )
                                                });
                                            let Some(clock) = clock.as_ref() else {
                                                return false;
                                            };
                                            let allowed = |id| {
                                                Some(id) != reserved_center
                                                    && always_makers.is_none_or(|workers| {
                                                        !workers.contains(&id)
                                                    })
                                                    && pool
                                                        .binary_search(&id)
                                                        .is_ok_and(|pos| !used.contains(&pos))
                                            };
                                            stations.iter().all(|slot| {
                                                let catalog = self
                                                    .trade_seat_catalog
                                                    .entry(slot.clone())
                                                    .or_insert_with(|| {
                                                        bound.crew_seat_catalog(
                                                            clock,
                                                            &mut self.node.state,
                                                            slot,
                                                        )
                                                    });
                                                catalog
                                                    .as_ref()
                                                    .and_then(|roles| {
                                                        bound.partial_warm_holder_cap(
                                                            clock,
                                                            slot,
                                                            roles,
                                                            &[],
                                                            need,
                                                            allowed,
                                                        )
                                                    })
                                                    .is_some_and(|cap| cap < need)
                                            })
                                        });
                                        if self.trade_after_factories.len() >= 128 {
                                            self.trade_after_factories.clear();
                                        }
                                        self.trade_after_factories.insert(taken, impossible);
                                        if impossible {
                                            self.prunes.premium_crew_order += 1;
                                            self.advance(index);
                                            continue 'candidate;
                                        }
                                    }
                                }
                            }
                        }
                        if let Some((_, station, _)) = floor {
                            fixed_makers.push((room.id.clone(), station, team.clone()));
                        }
                        if room.production || room.control {
                            fixed_production.push((room.id.clone(), team.clone()));
                        }
                        let frozen_key = || {
                            fixed_production
                                .iter()
                                .map(|(_, crew)| crew.clone())
                                .collect::<Vec<_>>()
                        };
                        if room.control {
                            if let (
                                Some((slot, initial, final_crew, need, old)),
                                Some((bound, start, seconds)),
                                Some((model, _, _)),
                            ) = (fixed_premium_crew.as_ref(), trade_work, trajectory)
                            {
                                if *need > 0
                                    && rules::accrue::building_clock(&mut self.node.state)
                                        == Some(start)
                                {
                                    let base = cached_bound(
                                        &mut self.fixed_trade_control_bases,
                                        frozen_key(),
                                        64,
                                        |_| {
                                            rules::room_speed::conditioned_trade_opening_base(
                                                model.package,
                                                &mut self.node.state,
                                                &room.id,
                                                &team,
                                                &fixed_production,
                                            )
                                        },
                                    );
                                    if let Some(base) = base {
                                        let clock =
                                            self.trade_opening_clock.get_or_insert_with(|| {
                                                bound.crew_order_clock(
                                                    &mut self.node.state,
                                                    start,
                                                    seconds,
                                                )
                                            });
                                        if clock
                                            .as_ref()
                                            .and_then(|clock| {
                                                bound.crew_orders_with_control_base(
                                                    clock,
                                                    &mut self.node.state,
                                                    slot,
                                                    initial,
                                                    final_crew,
                                                    *old,
                                                    base,
                                                    requires_fresh_boundary_lock,
                                                )
                                            })
                                            .is_some_and(|cap| cap < *need)
                                        {
                                            self.prunes.premium_crew_order += 1;
                                            self.advance(index);
                                            continue 'candidate;
                                        }
                                    }
                                }
                            }
                        }
                        if room.control
                            && fixed_makers.len() == 3
                            && fixed_makers.iter().all(|(_, _, crew)| crew.len() == 3)
                            && rules::accrue::building_clock(&mut self.node.state)
                                == Some(self.work_interval_start)
                        {
                            if let Some(((model, work, _), (row, _))) =
                                trajectory.zip(factory_limits)
                            {
                                if row.len() == 3 && row.iter().any(|&need| need > 0) {
                                    let base = cached_bound(
                                        &mut self.fixed_control_bases,
                                        frozen_key(),
                                        64,
                                        |_| {
                                            rules::room_speed::conditioned_manufacture_opening_base(
                                                model.package,
                                                &mut self.node.state,
                                                &room.id,
                                                &team,
                                                3,
                                                &fixed_production,
                                            )
                                        },
                                    );
                                    if let Some(base) = base {
                                        let mut impossible = false;
                                        for (id, station, makers) in &fixed_makers {
                                            let peak = work.crew_peak_with_fixed_control(
                                                &mut self.node.state,
                                                id,
                                                makers,
                                                self.work_interval_start,
                                                base,
                                            );
                                            if let Some(cap) = peak {
                                                impossible |= row
                                                    .get(*station)
                                                    .is_some_and(|&need| cap < need);
                                                if let Some(pairs) = &mut pairs {
                                                    pairs.observe(*station, cap);
                                                }
                                            }
                                        }
                                        if let Some(pairs) = &mut pairs {
                                            pairs.filter_batches();
                                        }
                                        if impossible
                                            || pairs
                                                .as_ref()
                                                .is_some_and(|pairs| pairs.compatible == 0)
                                        {
                                            self.prunes.joint_factory_recipe += 1;
                                            self.advance(index);
                                            continue 'candidate;
                                        }
                                    }
                                }
                            }
                        }
                        if let Some((need, station, work)) =
                            floor.filter(|(need, _, _)| *need > 0 || pairs.is_some())
                        {
                            // A support-room suffix does not change this
                            // conservative old/new/opening projection ceiling.
                            let peak = match self.opening_factory_peaks.get(&room.id) {
                                Some((fixed, peak)) if fixed == &team => *peak,
                                _ => {
                                    let peak = work.opening_crew_peak(
                                        &mut self.node.state,
                                        &room.id,
                                        &team,
                                        self.work_interval_start,
                                    );
                                    self.opening_factory_peaks
                                        .insert(room.id.clone(), (team.clone(), peak));
                                    peak
                                }
                            };
                            if let Some((cap, pairs)) = peak.zip(pairs.as_mut()) {
                                pairs.limit(station, cap);
                            }
                            let independently_too_slow = peak.is_some_and(|cap| cap < need);
                            if independently_too_slow
                                || pairs.as_ref().is_some_and(|pairs| pairs.compatible == 0)
                            {
                                if !independently_too_slow {
                                    self.prunes.joint_factory_recipe =
                                        self.prunes.joint_factory_recipe.saturating_add(1);
                                }
                                let count = if self.final_factory_frame {
                                    &mut self.prunes.final_factory_work
                                } else {
                                    &mut self.prunes.opening_factory_work
                                };
                                *count = count.saturating_add(1);
                                self.advance(index);
                                continue 'candidate;
                            }
                        }
                        if let Some(((holder, need), (bound, start, seconds))) =
                            premium_crew.zip(trade_work)
                        {
                            if team.contains(&holder) {
                                let old = room.opening_speed(&mut self.node.state, start);
                                let prior: Vec<i64> =
                                    room.current.iter().map(|&i| pool[i]).collect();
                                let incoming = bound.required_locked_opening_work(
                                    &mut self.node.state,
                                    &room.id,
                                    start,
                                );
                                let work_too_low = old
                                    .and_then(|speed| {
                                        bound.crew_new_long_cap_after_incoming(
                                            &prior, &team, speed, seconds, incoming,
                                        )
                                    })
                                    .is_some_and(|jobs| jobs < need);
                                let orders_too_low = !work_too_low
                                    && need > 0
                                    && old.is_some_and(|speed| {
                                        let clock =
                                            self.trade_opening_clock.get_or_insert_with(|| {
                                                bound.crew_order_clock(
                                                    &mut self.node.state,
                                                    start,
                                                    seconds,
                                                )
                                            });
                                        let cap = match self.trade_order_team_cap.get(&room.id) {
                                            Some((fixed, cap)) if fixed == &team => *cap,
                                            _ => {
                                                let cap = clock.as_ref().and_then(|clock| {
                                                    bound.crew_orders_at_most_with_boundary(
                                                        clock,
                                                        &mut self.node.state,
                                                        &room.id,
                                                        &prior,
                                                        &team,
                                                        speed,
                                                        requires_fresh_boundary_lock,
                                                    )
                                                });
                                                self.trade_order_team_cap
                                                    .insert(room.id.clone(), (team.clone(), cap));
                                                cap
                                            }
                                        };
                                        cap.is_some_and(|jobs| jobs < need)
                                    });
                                if let Some(old) = old {
                                    fixed_premium_crew =
                                        Some((room.id.clone(), prior, team.clone(), need, old));
                                }
                                if work_too_low || orders_too_low {
                                    self.prunes.premium_crew_order += usize::from(orders_too_low);
                                    self.prunes.premium_crew_work =
                                        self.prunes.premium_crew_work.saturating_add(1);
                                    self.advance(index);
                                    continue 'candidate;
                                }
                            }
                        }
                        if room.production
                            && !room.manufacturing
                            && trajectory.is_some_and(|(m, _, _)| {
                                // The clock itself requires all sites already on
                                // O_GOLD, so no TradeGold action can reset them.
                                m.options.orundum.is_none()
                                    && m.options.max_drones == 0
                                    && !m.options.drain_natural_drones
                            })
                        {
                            if let (
                                Some((slot, initial, crew, need, old)),
                                Some((bound, start, seconds)),
                            ) = (fixed_premium_crew.as_ref(), trade_work)
                            {
                                let sites = self
                                    .rooms
                                    .iter()
                                    .filter(|r| r.production && !r.manufacturing)
                                    .map(|r| r.id.as_str())
                                    .collect::<BTreeSet<_>>();
                                let fixed = fixed_production
                                    .iter()
                                    .filter(|(name, _)| sites.contains(name.as_str()))
                                    .cloned()
                                    .collect::<Vec<_>>();
                                if fixed.len() == sites.len() {
                                    let key = (fixed, *need, requires_fresh_boundary_lock);
                                    let excludes = cached_bound(
                                        &mut self.trade_clock_cut_by_teams,
                                        key,
                                        64,
                                        |key| {
                                            bound.crew_order_clock_with_trade_rosters(&mut self.node.state, start, seconds, Some(&key.0))
                                            .is_some_and(|clock| {
                                                if bound.crew_orders_at_most_with_boundary(&clock, &mut self.node.state, slot,
                                                    initial, crew, *old, requires_fresh_boundary_lock).is_some_and(|cap| cap < *need) {
                                                    return true;
                                                }
                                                self.opening_gold.as_ref().and_then(|gold| gold.first_premium.as_ref())
                                                    .and_then(|opening| envelope::legacy_cases_for_fixed_station(opening, bound, slot))
                                                    .is_some_and(|cases| cases.into_iter().all(|(needed, carry, early)| {
                                                        let mut case_clock = clock.clone();
                                                        if early { bound.require_legacy_premium_mode(&mut case_clock); }
                                                        bound.crew_orders_at_most_with_boundary(&case_clock, &mut self.node.state, slot,
                                                            initial, crew, *old, carry).is_some_and(|cap| cap < needed)
                                                    }))
                                            })
                                        },
                                    );
                                    if excludes {
                                        self.prunes.premium_crew_order += 1;
                                        self.advance(index);
                                        continue 'candidate;
                                    }
                                }
                            }
                        }
                    }
                    index += 1;
                }
                if changed {
                    staff.push(Action::Assign(room.id.clone(), team));
                }
            }
            let mut plan = Vec::new();
            let recipe_offset = if self.choices_first { 0 } else { index };
            for (i, row) in self.choices.iter().enumerate() {
                let digit = self.digits[recipe_offset + i];
                if digit != 0 {
                    plan.push(row[digit - 1].clone());
                }
            }
            if !self.choices_first {
                index += self.choices.len();
            }
            staff.sort_unstable();
            plan.extend(staff);
            let mode = self.modes[self.digits[index]];
            let floor = self.floors[self.digits[index + 1]];
            let before = capture.then(|| self.digits.clone());
            self.advance(index + 1);
            return Some((
                Choice {
                    actions: plan,
                    orundum_active: mode,
                    delivery_floor: floor,
                },
                before,
            ));
        }
        None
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
