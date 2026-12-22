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
mod work;

pub(super) use certificate::Trace;
pub(crate) use cell::RootCell;
use self::cell::CellBounds;
pub(crate) use certificate::{binding, ReportInput, Request};
use certificate::{rank_value, Choice};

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

fn validate_terminal_shape(
    model: &mut Model<'_>,
    opening: &Node,
    pool: &[i64],
    scope: &RootCell,
    shifts: &[Shift],
    terminal: [bool; 2],
    order: u32,
    budget: i64,
    deadline: Option<Instant>,
) -> Result<Vec<usize>> {
    ensure!(
        !expired(deadline),
        "proof hit the soft time limit during baseline terminal-shape replay"
    );
    let mut root = Frame::with_order(model, opening.fork(), pool, shifts[0], terminal[0], order)?;
    root.enter_cell(scope)?;
    let cap = model.staff_limit(&root.node);
    let choice = root.next(pool, cap).ok_or_else(|| {
        anyhow::anyhow!("first vector is canonically illegal; submit its bare cell")
    })?;
    let node = root
        .evaluate(model, choice, shifts[0], budget)?
        .ok_or_else(|| {
            anyhow::anyhow!("first vector has no terminal state; submit its bare cell")
        })?;
    ensure!(
        !expired(deadline),
        "proof hit the soft time limit during baseline terminal-shape replay"
    );
    let child = Frame::with_order(model, node, pool, shifts[1], terminal[1], order)?;
    scope
        .tail
        .as_deref()
        .expect("shape validation is only for nested cells")
        .compile(&child.radix)?;
    ensure!(
        !expired(deadline),
        "proof hit the soft time limit during baseline terminal-shape validation"
    );
    Ok(child.radix)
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

pub(super) fn run(
    model: &mut Model<'_>,
    initial: Node,
    shifts: &[Shift],
    budget: i64,
    request: Request,
) -> Result<(search::SearchResult, Proof)> {
    let Request {
        cursor_version,
        limit,
        time_limit_ms,
        unpruned,
        binding,
        verification,
        seed,
        resume,
        journal,
        candidate,
        refine_seed_seats,
        root_cell,
        preparation,
    } = request;
    let started = Instant::now();
    let deadline = time_limit_ms.and_then(|ms| started.checked_add(Duration::from_millis(ms)));
    let checking = verification.is_some();
    let scoped = root_cell.is_some();
    let tail_request = root_cell.as_ref().and_then(|r| r.tail.as_deref()).cloned();
    ensure!(
        tail_request.is_none() || shifts.len() == 2,
        "a nested cell needs exactly two modeled decision frames"
    );
    ensure!(
        preparation.is_none() || scoped,
        "shared preparation is only valid for fresh root cells"
    );
    ensure!(
        !scoped || (!checking && !resume && journal.is_none()),
        "a root proof cell must start fresh"
    );
    ensure!(
        journal.is_none() || (!checking && !resume),
        "an exploration journal cannot be combined with proof verification or report resume"
    );
    let (mut journal, journal_progress) = match journal {
        Some(path) => {
            let (file, progress) = journal::Journal::open(&path)?;
            let progress = match progress {
                Some(journal::Entry::Pending(progress)) => Some(progress),
                Some(journal::Entry::Exhausted {
                    binding: prior,
                    unpruned: mode,
                }) => {
                    ensure!(
                        prior == binding && mode == unpruned,
                        "搜索前沿与当前输入或枚举模式不一致"
                    );
                    anyhow::bail!(
                        "exploration journal has no pending cursor; run without it for independent proof"
                    );
                }
                None => None,
            };
            (Some(file), progress)
        }
        None => (None, None),
    };
    let resumed_from_report = if resume {
        Some(
            seed.as_ref()
                .and_then(|r| r.optimality_proof.exploration_frontier.as_ref())
                .ok_or_else(|| anyhow::anyhow!("报告没有待续查的搜索前沿"))?,
        )
    } else {
        None
    };
    let retained = journal_progress.as_ref().or(resumed_from_report);
    if let Some(progress) = retained {
        ensure!(
            matches!(progress.version, 1..=4)
                && progress.binding == binding
                && progress.unpruned == unpruned,
            "搜索前沿与当前输入或枚举模式不一致"
        );
        ensure!(
            !checking
                && progress.path.len() + 1 == progress.cursors.len()
                && progress.cursors.len() <= shifts.len(),
            "搜索前沿深度无效"
        );
    }
    let resume = retained.is_some();
    let options = model.options;
    let order = retained.map_or(cursor_version, |p| p.version);
    let cap = model.staff_limit(&initial);
    let rooms: Vec<_> = model
        .rooms
        .iter()
        .filter(|r| r.auto_assignment && cap > 0)
        .collect();
    let mut baseline = initial.fork();
    let opening = initial.fork();
    let mut pool = vec![-1];
    pool.extend(reference::eligible_staff(&rooms, &mut baseline.state)?);
    let room_ids: Vec<_> = rooms.iter().map(|r| r.id.clone()).collect();
    let seat_count = rooms.iter().map(|r| r.seats).sum::<usize>();
    model.delivery_floor = model.reserve;
    for &shift in shifts {
        ensure!(
            !expired(deadline),
            "proof hit the soft time limit during baseline; no proof was issued"
        );
        baseline = model
            .evaluate(&baseline, &[], shift, 0, false, None)?
            .ok_or_else(|| {
                anyhow::anyhow!("existing assignment violates the opening gold reserve")
            })?;
    }
    let last_visit = shifts.iter().rposition(|s| s.visit_at_end);
    let terminal = |i| i + 1 == shifts.len() || last_visit == Some(i);
    let mut visits = vec![0_i64; shifts.len() + 1];
    let mut seconds = vec![0_i64; shifts.len() + 1];
    for (i, s) in shifts.iter().enumerate().rev() {
        visits[i] = visits[i + 1] + i64::from(s.visit_at_end);
        seconds[i] = if visits[i] == 0 {
            0
        } else {
            seconds[i + 1] + s.end - s.start
        };
    }
    let envelope = if unpruned {
        None
    } else {
        let build = || envelope::Envelope::new(model, &mut initial.state.fork(), shifts);
        if let Some(cache) = preparation.as_ref() {
            cache.get_or_build(&binding, build)?
        } else {
            build().map(Rc::new)
        }
    };
    if let Some(env) = envelope.as_ref().filter(|_| order >= 4) {
        env.certify_role_free_root_premium_upper(model, &initial, shifts, &pool, deadline);
    }
    let opening_gold = envelope.as_ref().filter(|_| order >= 4).and_then(|env| {
        let compute = || {
            let mut required = env.gold_opening_requirement(model, &initial, shifts, &pool)?;
            required.station_roles = required.build_station_roles(&pool, deadline);
            required.first_trade_factory_footprints = env.joint_first_trade_factory_footprints(
                model, &initial, shifts, &pool, &required, deadline,
            );
            Some(required)
        };
        let Some(cache) = preparation.as_ref() else {
            return compute();
        };
        if let Some(prev) = cache.gold_requirement.borrow().as_ref() {
            return prev.clone();
        }
        let result = compute();
        *cache.gold_requirement.borrow_mut() = Some(result.clone());
        result
    });
    let mut opening_gold_diagnostic = json!(opening_gold.as_ref().map(|req| json!({
        "paidTradeWorkScaledLowerAndUpper": req.paid_trade_work,
        "eligibleRoleCountsByStation": req.station_roles.as_ref().map(|items| items.values().map(BTreeSet::len).collect::<Vec<_>>()),
        "paidTradeWorkUnavailable": req.paid_trade_work_unavailable,
        "compatibleTradeFactoryFootprints": req.first_trade_factory_footprints.as_ref().map(Vec::len),
        "bothVisitsRequireGoldRecipes": true,
        "goldBatchesRequired": req.production.as_ref().map(|p| p.bars),
        "secondSharedWorkMakesOpeningImpossible": req.production_impossible,
        "firstRatePer10000": req.first_rate, "minimumHunters": req.min_hunters,
        "candidateHunters": req.hunters.len(), "huntControllerRequired": true,
        "firstPremiumTradeStations": req.first_premium.as_ref().map(|p| p.stations.len()),
        "firstNewPremiumsRequired": req.first_premium.as_ref().map(|p| p.first_new_required),
        "finalNewPremiumsRequired": req.first_premium.as_ref().and_then(|p| p.final_new_required),
        "freshBoundaryLockRequired": req.first_premium.as_ref().is_some_and(|p| p.requires_fresh_boundary_lock),
        "minimumManufacturingIdentitiesNeededByTrade": req.first_trade_factory_footprints.as_ref()
            .and_then(|rows| rows.iter().map(Vec::len).min()),
        "workersRequiredAtFactories": req.first_premium.as_ref().map(|p| p.busy_manufacturers.len()),
        "firstPremiumCannotKeepSecond": req.first_premium.as_ref().map(|p| p.cannot_keep_second.len())
    })));
    let mut ceiling = envelope
        .as_ref()
        .map(|e| e.ceiling(model, &initial, visits[0], shifts, seconds[0], true, None));
    if let Some(preparation) = preparation.as_ref() {
        if preparation.recipe_diagnostics.borrow().is_none() {
            if let Some(rows) = ceiling
                .as_ref()
                .and_then(|root| root.recipe_cases.as_ref())
                .and_then(|cases| cases.final_by_opening.as_ref())
            {
                let values = rows
                    .iter()
                    .map(|row| row.iter().map(|r| r.map(rank_value)).collect::<Vec<_>>())
                    .collect::<Vec<_>>();
                *preparation.recipe_diagnostics.borrow_mut() = Some(json!({
                    "upperRanks": values,
                    "minimumOpeningRatesPer10000": ceiling.as_ref().and_then(|n| n.recipe_cases.as_ref())
                        .and_then(|cases| cases.minimum_opening_rates.as_ref()),
                    "minimumFirstRatesByPairPer10000": ceiling.as_ref().and_then(|n| n.recipe_cases.as_ref())
                        .and_then(|cases| cases.minimum_first_rates_by_pair.as_ref()),
                    "minimumFinalRatesPer10000": ceiling.as_ref().and_then(|n| n.recipe_cases.as_ref())
                        .and_then(|cases| cases.minimum_final_rates.as_ref()),
                }));
            }
        }
    }
    let independent_opening_trade = if order >= 4
        && !resume
        && model.options.min_lmd > 0
        && opening_gold
            .as_ref()
            .is_none_or(|g| g.first_premium.is_none())
    {
        let compute = || {
            envelope.as_ref()?.independent_visit_premiums(
                model,
                &initial,
                shifts,
                &pool,
                ceiling.as_ref()?.qualified_gold_upper,
                deadline,
            )
        };
        if let Some(prep) = preparation.as_ref() {
            let previous = prep.independent_opening_trade.borrow().clone();
            if let Some(value) = previous {
                value
            } else {
                let value = compute();
                *prep.independent_opening_trade.borrow_mut() = Some(value.clone());
                value
            }
        } else {
            compute()
        }
    } else {
        None
    };

    if let Some(prem) = &independent_opening_trade {
        if opening_gold_diagnostic.is_null() {
            opening_gold_diagnostic = json!({"huntControllerRequired":false});
        }
        opening_gold_diagnostic["independentFirstNewPremiumsRequired"] =
            json!(prem.first_new_required);
        opening_gold_diagnostic["independentFirstPremiumTradeStations"] =
            json!(prem.stations.len());
        opening_gold_diagnostic["independentFinalNewPremiumsRequired"] =
            json!(prem.final_new_required);
        opening_gold_diagnostic["independentFreshBoundaryLockRequired"] =
            json!(prem.requires_fresh_boundary_lock);
    }
    if let Some(root) = &ceiling {
        opening_gold_diagnostic["grossGoldUpper"] = json!(root.top.bars);
        opening_gold_diagnostic["grossGoldUpperUnderHardTargets"] =
            json!(root.qualified_gold_upper);
    }
    if let Some(prep) = preparation.as_ref() {
        *prep.opening_gold_diagnostics.borrow_mut() = Some(opening_gold_diagnostic.clone());
    }
    let opening_premium = opening_gold
        .as_ref()
        .and_then(|g| g.first_premium.as_ref())
        .or(independent_opening_trade.as_ref());
    if let Some(top) = &ceiling {
        if scoped
            && (!top.possible
                || model
                    .targets(&top.top)
                    .iter()
                    .any(|(_, goal, upper)| goal > upper))
        {
            let mut frame =
                Frame::with_order(model, initial.fork(), &pool, shifts[0], terminal(0), order)?;
            let scope = root_cell.expect("scoped frame");
            frame.enter_cell(&scope)?;
            let tail_radices = if tail_request.is_some() {
                Some(validate_terminal_shape(
                    model,
                    &initial,
                    &pool,
                    &scope,
                    shifts,
                    [terminal(0), terminal(1)],
                    order,
                    budget,
                    deadline,
                )?)
            } else {
                None
            };
            return Err(EmptyCell {
                version: order,
                binding,
                scope,
                radices: frame.radix,
                evaluated: usize::from(tail_radices.is_some()),
                tail_radices,
                first_boundary: FirstTurnBoundary::default(),
                prunes: Prunes::default(),
            }
            .into());
        }
        for (target, goal, upper) in model.targets(&top.top) {
            ensure!(
                goal <= upper,
                "no feasible joint schedule: {target} target {goal} exceeds production upper bound {upper}"
            );
        }
        ensure!(
            top.possible,
            "no feasible joint schedule: production cannot meet all targets simultaneously"
        );
    }
    let mut pruned = 0usize;
    let mut cache = VecDeque::<Completed>::new();
    let mut merged = 0usize;
    let mut rejected = 0usize;
    let mut recipe_pruned = 0usize;
    let mut recipe_prefix_pruned = 0usize;
    let mut opening_staff_pruned = 0usize;
    let mut opening_cohort_pruned = 0usize;
    let mut partial_factory_pruned = 0usize;
    let mut production_cohort_pruned = 0usize;
    let mut incumbent = Incumbent::default();
    let mut shared_seed_replay = false;
    if let Some(report) = &verification {
        incumbent.best = Some(report.verify_witness(
            model, &opening, &pool, shifts, budget, cap, &binding, deadline,
        )?);
    } else if let Some(report) = &seed {
        if let Some(shared) = preparation.as_ref() {
            let key = report.seed_cache_key()?;
            if let Some(frozen) = shared.replayed_seed.borrow().as_ref() {
                ensure!(
                    frozen.binding == binding && frozen.key == key,
                    "scoped proof reference differs from the prepared binding or certificate"
                );
                let node = frozen.node.fork();
                if let Some(choice) = node.witness.choices().last() {
                    model.delivery_floor = choice.delivery_floor;
                }
                incumbent.best = Some(node);
                shared_seed_replay = true;
            }
            if incumbent.best.is_none() {
                let checked = report.replay_seed(
                    model, &opening, &pool, shifts, budget, cap, &binding, deadline,
                )?;
                *shared.replayed_seed.borrow_mut() = Some(ScopedSeedCache {
                    binding: binding.clone(),
                    key,
                    node: checked.fork(),
                    checked_bounds: false,
                });
                incumbent.best = Some(checked);
            }
        } else {
            incumbent.best = Some(report.replay_seed(
                model, &opening, &pool, shifts, budget, cap, &binding, deadline,
            )?);
        }
    }
    if let Some(report) = &candidate {
        let node =
            report.replay_candidate(model, &opening, &pool, shifts, budget, cap, deadline)?;
        incumbent.consider(model, node);
    }
    let mut seed_seat_stats = None;
    if !refine_seed_seats.is_empty() {
        ensure!(
            !unpruned && !checking && !resume && !scoped && journal.is_none(),
            "seed refinement is separate from scoped, resumed and unpruned proof"
        );
        let selected = incumbent
            .best
            .take()
            .ok_or_else(|| anyhow::anyhow!("seed refinement needs a verified feasible witness"))?;
        let first = refine_seed_seats
            .iter()
            .filter(|s| s.starts_with("1/"))
            .count();
        ensure!(
            first == 0 || first == refine_seed_seats.len(),
            "choose either first-visit or last-visit refinement"
        );
        let refined = if first != 0 {
            seed_seat::first_seats(
                model,
                &opening,
                selected,
                shifts,
                &pool,
                &refine_seed_seats,
                deadline,
                envelope.as_deref(),
            )?
        } else {
            seed_seat::last_seats(
                model,
                &opening,
                selected,
                shifts,
                &pool,
                &refine_seed_seats,
                deadline,
            )?
        };
        seed_seat_stats = Some((
            refined.evaluated,
            refined.terminal_alternatives_evaluated,
            refined.improved_seats,
            refined.all_requested_seats_checked,
        ));
        incumbent.best = Some(refined.node);
    }
    let opening_rank = incumbent.best.as_ref().map(|best| model.rank(best, true));
    let scoped_reference = (scoped && seed.is_some()).then_some(opening_rank).flatten();
    let claimed_rank = if checking { opening_rank } else { None };
    ensure!(
        !opening_rank
            .zip(ceiling.as_ref().map(|bound| bound.rank))
            .is_some_and(|(claim, bound)| claim > bound),
        "verified feasible witness contradicts the model upper bound"
    );
    // Recheck the tighter action-conditioned ceilings on the imported witness
    // independently of the frontier cursor. Never swallow a feasible counterexample.
    let checked_reference_bounds = scoped_reference.is_some()
        && preparation.as_ref().is_some_and(|prep| {
            prep.replayed_seed
                .borrow()
                .as_ref()
                .is_some_and(|frozen| frozen.checked_bounds)
        });
    let mut completed_reference_audit = checked_reference_bounds;
    if let Some((env, best)) = envelope
        .as_ref()
        .zip(incumbent.best.as_ref())
        .filter(|_| !checked_reference_bounds)
    {
        let rank = model.rank(best, true);
        let mut state = opening.fork();
        let mut repeat_ban = None;
        let mut witness_first_mask = None;
        let mut witness_terminal_masks = None;
        let mut verified_visits = 0;
        for (i, step) in best.witness.choices().into_iter().enumerate() {
            if expired(deadline) {
                break;
            }
            if opening_gold.is_some() {
                for room in model.rooms.iter().filter(|r| r.kind == "MANUFACTURE") {
                    ensure!(
                        gold_recipe_at_start(model, &mut state.state, room, &step.actions)
                            == Some(true),
                        "verified witness contradicts the required Gold recipes"
                    );
                }
            }
            if i == 0 {
                if let Some((req, plan)) = opening_gold
                    .as_ref()
                    .and_then(|r| r.production.as_ref().map(|p| (r, p)))
                {
                    let fixed: [Vec<i64>; 3] = std::array::from_fn(|idx| {
                        let id = &plan.rooms[idx];
                        let mut team = step
                            .actions
                            .iter()
                            .find_map(|a| match a {
                                Action::Assign(slot, members) if slot == id => {
                                    Some(members.clone())
                                }
                                _ => None,
                            })
                            .unwrap_or_else(|| super::room_ids(&mut state.state, id));
                        team.resize(3, -1);
                        team
                    });
                    ensure!(
                        req.factory_prefixes_can_pack(&fixed),
                        "verified witness contradicts joint two-visit Gold work"
                    );
                    if let Some(rows) = req.first_trade_factory_footprints.as_ref() {
                        ensure!(
                            rows.iter().any(|reserved| {
                                !fixed.iter().flatten().any(|id| reserved.contains(id))
                                    && req
                                        .packing_key_excluding(&fixed, reserved)
                                        .is_none_or(|key| req.packing_can_finish(&key))
                            }),
                            "verified witness contradicts joint opening Trade and Gold staffing"
                        );
                    }
                }
            }
            let mut observed_probe = None;
            if let Some((cases, work)) = ceiling
                .as_ref()
                .and_then(|root| root.recipe_cases.as_ref())
                .zip(env.work.as_ref())
            {
                if let Some(mask) = work.opening_mask(model, &mut state.state, &step.actions) {
                    let rates = match i {
                        0 => {
                            witness_first_mask = Some(mask);
                            cases
                                .minimum_opening_rates
                                .as_ref()
                                .and_then(|rows| rows.get(mask)?.as_ref())
                        }
                        1 => {
                            ensure!(
                                witness_terminal_masks
                                    .is_none_or(|bits| mask >= u32::BITS as usize
                                        || bits & (1_u32 << mask) != 0),
                                "verified witness uses a terminal recipe excluded by observed opening work"
                            );
                            if let Some(upper) = witness_first_mask.and_then(|first| {
                                cases.final_by_opening.as_ref()?.get(first)?.get(mask)
                            }) {
                                ensure!(
                                    upper.is_some_and(|hi| rank <= hi),
                                    "verified witness exceeds the recipe trajectory bound"
                                );
                            }
                            witness_first_mask.and_then(|first| {
                                cases
                                    .minimum_final_rates
                                    .as_ref()?
                                    .get(first)?
                                    .get(mask)?
                                    .as_ref()
                            })
                        }
                        _ => None,
                    };
                    if let Some(rates) = rates {
                        let pairs = if i == 0 {
                            cases
                                .minimum_first_rates_by_pair
                                .as_ref()
                                .and_then(|rows| rows.get(mask))
                                .map(Vec::as_slice)
                        } else {
                            None
                        };
                        observed_probe = Some((work, mask, rates.as_slice(), pairs));
                        for room in model.rooms.iter().filter(|room| room.kind == "MANUFACTURE") {
                            let Some(need) = work
                                .factory_index(&room.id)
                                .and_then(|index| rates.get(index))
                            else {
                                continue;
                            };
                            if *need <= 0 {
                                continue;
                            }
                            let current = super::room_ids(&mut state.state, &room.id);
                            let team = step
                                .actions
                                .iter()
                                .find_map(|action| match action {
                                    Action::Assign(id, members) if id == &room.id => {
                                        Some(members.as_slice())
                                    }
                                    _ => None,
                                })
                                .unwrap_or(&current);
                            ensure!(
                                work.opening_crew_peak(
                                    &mut state.state,
                                    &room.id,
                                    team,
                                    shifts[i].start
                                )
                                .is_none_or(|cap| cap >= *need),
                                "verified witness violates factory work ceiling in period {}",
                                i + 1
                            );
                        }
                    }
                }
            }
            let selection = work::OpeningConstraint {
                actions: &step.actions,
                exact_recipes: true,
                fixed_traders: true,
                fixed_factory_prefix: None,
            };
            let cap = env.ceiling(
                model,
                &state,
                visits[i],
                &shifts[i..],
                seconds[i],
                false,
                Some(selection),
            );
            ensure!(
                cap.possible && rank <= cap.rank,
                "proof action-conditioned bound contradicted by a replayed witness at period {}",
                i + 1
            );
            let mut final_premium = if i == 1 {
                opening_premium.and_then(|prem| {
                    env.required_final_premium_stations(model, prem, &mut state, shifts[i], &pool)
                })
            } else {
                None
            };
            if i == 1 && shifts.len() == 2 {
                let already = final_premium.as_ref().map_or(0, |p| p.1);
                let cash = env.final_premiums_from_real_cash_and_gold(
                    model,
                    &mut state,
                    shifts[i],
                    &pool,
                    cap.qualified_gold_upper,
                    ceiling.as_ref().map(|root| root.qualified_gold_upper),
                    already,
                );
                merge_final_premium(&mut final_premium, cash);
                let score = env.final_premium_stations_for_score(
                    model, &mut state, shifts[i], &pool, &cap, rank,
                );
                merge_final_premium(&mut final_premium, score);
            }
            let premium = if i == 0 {
                opening_premium
                    .filter(|p| p.first_new_required > 0)
                    .map(|prem| (prem.holder, prem.first_new_required))
            } else {
                final_premium
                    .as_ref()
                    .map(|(holder, need, _)| (*holder, *need))
            };
            if let Some(((holder, need), bound)) = premium.zip(env.long_orders.as_ref()) {
                if let Some(clock) = bound.crew_order_clock(
                    &mut state.state,
                    shifts[i].start,
                    shifts[i].end - shifts[i].start,
                ) {
                    for room in model.rooms.iter().filter(|r| r.kind == "TRADING") {
                        let initial = super::room_ids(&mut state.state, &room.id);
                        let chosen = step
                            .actions
                            .iter()
                            .find_map(|a| match a {
                                Action::Assign(slot, ids) if slot == &room.id => {
                                    Some(ids.as_slice())
                                }
                                _ => None,
                            })
                            .unwrap_or(&initial);
                        if !chosen.contains(&holder) {
                            continue;
                        }
                        let old = state
                            .state
                            .get_f64(&["building", "rooms", "TRADING", &room.id, "buff", "speed"]);
                        let cap = old.and_then(|speed| {
                            bound.crew_orders_at_most(
                                &clock,
                                &mut state.state,
                                &room.id,
                                &initial,
                                chosen,
                                speed,
                            )
                        });
                        ensure!(
                            cap.is_none_or(|cap| cap >= need),
                            "verified witness violates fixed trade crew order bound at period {}",
                            i + 1
                        );
                    }
                }
            }
            let before_experience = state.exp;
            let known_trade =
                premium
                    .zip(env.long_orders.as_ref())
                    .and_then(|((holder, need), bound)| {
                        trade_opening::TradeOpening::capture(
                            &mut state.state,
                            holder,
                            need,
                            shifts[i],
                        )
                        .map(|probe| (bound, probe))
                    });
            let frame = Frame::new(model, state, &pool, shifts[i], terminal(i))?;
            let mut would_cut = false;
            let mut would_cut_trade = false;
            let child = if observed_probe.is_some() || known_trade.is_some() {
                let mut observer = |state: &mut PlayerState| {
                    if let Some((work, mask, rates, pairs)) = observed_probe {
                        let observed =
                            work.observed_factory_caps(state, mask, shifts[i].start, rates, pairs);
                        would_cut = !observed.viable;
                        if i == 0 {
                            witness_terminal_masks = observed.terminal_masks;
                        }
                    }
                    would_cut_trade = known_trade
                        .as_ref()
                        .is_some_and(|(bound, probe)| probe.excludes(bound, state));
                    true
                };
                frame.evaluate_with_opening(
                    model,
                    step.clone(),
                    shifts[i],
                    budget,
                    Some(&mut observer),
                )?
            } else {
                frame.evaluate(model, step.clone(), shifts[i], budget)?
            };
            state = child
                .ok_or_else(|| anyhow::anyhow!("witness failed repeated prefix evaluation"))?;
            let quantum = env.experience_quantum(model);
            ensure!(
                quantum <= 0
                    || state
                        .exp
                        .checked_sub(before_experience)
                        .is_some_and(|delta| delta.rem_euclid(quantum) == 0),
                "verified witness contradicts the experience-batch lattice at period {}",
                i + 1
            );
            ensure!(
                !would_cut,
                "verified witness contradicts the measured opening factory limit in period {}",
                i + 1
            );
            ensure!(
                !would_cut_trade,
                "verified witness contradicts the measured opening trade limit in period {}",
                i + 1
            );
            verified_visits += 1;
            if let Some((holder, _, stations)) = final_premium {
                ensure!(
                    stations
                        .iter()
                        .any(|id| super::room_ids(&mut state.state, id).contains(&holder)),
                    "verified witness contradicts the required final premium station"
                );
            }
            if i == 0 {
                repeat_ban = Frame::repeat_premium_ban(opening_gold.as_ref(), &mut state.state);
            } else if i == 1 {
                if let Some((holder, slot)) = &repeat_ban {
                    ensure!(
                        !super::room_ids(&mut state.state, slot).contains(holder),
                        "verified witness contradicts the two-visit premium work bound"
                    );
                }
            }
        }
        if scoped_reference.is_some() && verified_visits == shifts.len() {
            completed_reference_audit = true;
            if let Some(prep) = preparation.as_ref() {
                if let Some(frozen) = prep.replayed_seed.borrow_mut().as_mut() {
                    frozen.checked_bounds = true;
                }
            }
        }
    }
    // Only the real, replayed reference may impose this necessary
    // condition, and only AFTER checking its witness against unconditional
    // bounds. These rates describe strictly better schedules, not its tie.
    let mut used_comparison_work = false;
    if let Some(((reference, env), original)) = scoped_reference
        .filter(|_| completed_reference_audit)
        .zip(envelope.as_ref())
        .zip(ceiling.as_ref())
    {
        let compute = || {
            let quantified = env.ceiling_against(
                model,
                &opening,
                visits[0],
                shifts,
                seconds[0],
                true,
                None,
                Some(reference),
            );
            if quantified.rank != original.rank {
                return None;
            }
            quantified
                .recipe_cases
                .filter(|row| row.minimum_first_rates_by_pair.is_some())
        };
        let compared = if let Some(prep) = preparation.as_ref() {
            let known = prep.compared_recipe_cases.borrow().clone();
            if let Some(value) = known {
                value
            } else {
                let value = compute();
                *prep.compared_recipe_cases.borrow_mut() = Some(value.clone());
                value
            }
        } else {
            compute()
        };
        if let Some(compared) = compared {
            if let Some(prep) = preparation.as_ref() {
                *prep.compared_recipe_diagnostics.borrow_mut() = Some(json!({
                    "minimumOpeningRatesPer10000": compared.minimum_opening_rates,
                    "minimumFirstRatesByPairPer10000": compared.minimum_first_rates_by_pair,
                    "minimumFinalRatesPer10000": compared.minimum_final_rates,
                }));
            }
            if let Some(unconditional) =
                ceiling.as_mut().and_then(|root| root.recipe_cases.as_mut())
            {
                unconditional.minimum_opening_rates = compared.minimum_opening_rates;
                unconditional.minimum_first_rates_by_pair = compared.minimum_first_rates_by_pair;
                unconditional.improvement_pairs = compared.improvement_pairs;
                unconditional.minimum_final_rates = compared.minimum_final_rates;
                used_comparison_work = true;
            }
        }
    }

    let mut per_shift = vec![0usize; shifts.len()];
    let mut warm = None;
    let mut projections = 0;
    let n = pool.len() - 1;
    let single_shift_permutations =
        (0..seat_count.min(n)).fold(1usize, |v, i| v.saturating_mul(n - i));
    let allowance = if scoped {
        0
    } else if limit == 0 {
        512
    } else {
        (limit / 2).min(512)
    };
    let large_search = single_shift_permutations > limit.max(20_000);
    let unique_zero_actions = budget == 0
        && options.orundum.is_none()
        && options.end_gold_reserve.is_none_or(|r| r <= model.reserve);
    let guide_eligible = !resume
        && deadline.is_none()
        && !unpruned
        && !checking
        && large_search
        && cap == usize::MAX
        && shifts.iter().all(|s| s.can_plan())
        && unique_zero_actions;
    let seed_reaches_ceiling = ceiling
        .as_ref()
        .zip(incumbent.best.as_ref())
        .is_some_and(|(bound, best)| bound.rank <= model.rank(best, true));
    let mut first_witness_evaluations = 0;
    let mut zero_action_split = false;
    if !resume
        && (large_search || checking)
        && !seed_reaches_ceiling
        && unique_zero_actions
        && allowance >= shifts.len()
        && ceiling.is_some()
    {
        let mut state = Some(opening.fork());
        let mut zero_resolved = true;
        for (i, &shift) in shifts.iter().enumerate() {
            if expired(deadline) {
                zero_resolved = false;
                break;
            }
            let Some(parent) = state.take() else { break };
            let mut frame = Frame::new(model, parent, &pool, shift, terminal(i))?;
            let Some(first) = frame.next(&pool, cap) else {
                break;
            };
            per_shift[i] += 1;
            first_witness_evaluations += 1;
            state = frame.evaluate(model, first, shift, budget)?;
        }
        // 只有一条零动作路径，其余路径的动作数下界为 1，平分时也适用。
        if zero_resolved {
            let bound = ceiling.as_mut().unwrap();
            let mut upper = bound.rank;
            upper.4 = upper.4.min(-1);
            if let Some(complete) = state {
                if complete.changes == 0
                    && model
                        .targets(&complete)
                        .iter()
                        .all(|(_, goal, got)| got >= goal)
                {
                    let zero = model.rank(&complete, true);
                    ensure!(
                        zero <= bound.rank,
                        "zero-action witness contradicts the resource bound"
                    );
                    upper = upper.max(zero);
                }
                incumbent.consider(model, complete);
            }
            bound.rank = bound.rank.min(upper);
            zero_action_split = true;
            if let (Some(claim), Some(best)) = (claimed_rank, &incumbent.best) {
                ensure!(
                    model.rank(best, true) <= claim,
                    "zero-action counterexample to claimed optimal rank"
                );
            }
        }
    }
    let allowance = allowance - first_witness_evaluations;
    let closed_at_root = ceiling
        .as_ref()
        .zip(incumbent.best.as_ref())
        .is_some_and(|(bound, best)| bound.rank <= model.rank(best, true));
    let mut deletion_trials = 0;
    if !scoped
        && !resume
        && !checking
        && !unpruned
        && time_limit_ms.is_some()
        && seed.is_some()
        && unique_zero_actions
        && cap == usize::MAX
        && shifts.iter().all(|s| s.visit_at_end && s.can_plan())
        && shifts.len() <= 4
        && !closed_at_root
    {
        if let Some(best) = &incumbent.best {
            let profile = envelope
                .as_ref()
                .and_then(|e| e.work.as_ref())
                .map(|w| &w.speed);
            let mut tweaks = guide::Guide::local_witness_search(
                model,
                &opening,
                best,
                shifts[0],
                profile,
                (allowance / shifts.len()).min(32),
            )?;
            while !expired(deadline) {
                let Some(child) =
                    tweaks.next(model, &opening, &pool, shifts, &mut per_shift, deadline)?
                else {
                    break;
                };
                deletion_trials += 1;
                incumbent.consider(model, child);
            }
        }
    }
    if guide_eligible && !closed_at_root && allowance >= shifts.len() {
        let result = search::run(
            model,
            opening.fork(),
            shifts,
            shifts.last().unwrap().end,
            budget,
        );
        let heuristic = result.as_ref().ok().map(|r| &r.best);
        let starting = heuristic
            .into_iter()
            .chain(incumbent.best.as_ref())
            .max_by_key(|node| model.rank(node, true));
        if let Some(starting) = starting {
            let mut hints = guide::Guide::new(
                model,
                &opening,
                starting,
                shifts[0],
                allowance / shifts.len(),
                envelope
                    .as_ref()
                    .and_then(|e| e.work.as_ref())
                    .map(|w| &w.speed),
            )?;
            projections = hints.projections;
            while let Some(child) =
                hints.next(model, &opening, &pool, shifts, &mut per_shift, None)?
            {
                incumbent.consider(model, child);
            }
            if let Some(best) = &incumbent.best {
                let remaining = allowance
                    .saturating_sub(per_shift.iter().sum::<usize>() - first_witness_evaluations);
                hints.refine(model, best, remaining / shifts.len())?;
                while let Some(child) =
                    hints.next(model, &opening, &pool, shifts, &mut per_shift, None)?
                {
                    incumbent.consider(model, child);
                }
            }
        }
        warm = Some(result);
    }
    let mut evaluated: usize = per_shift.iter().sum();
    let guided = evaluated - first_witness_evaluations;
    let mut stack = vec![Frame::with_order(
        model,
        initial,
        &pool,
        shifts[0],
        terminal(0),
        order,
    )?];
    if let Some(scope) = &root_cell {
        stack[0].enter_cell(scope)?;
    }
    let scope_recipe_ceiling = root_cell.as_ref().and_then(|scope| {
        let (work, cases) = envelope
            .as_ref()?
            .work
            .as_ref()
            .zip(ceiling.as_ref()?.recipe_cases.as_ref())?;
        stack[0].scoped_recipe_ceiling(scope, model, work, &cases.ranks)
    });
    let cell_radices = scoped.then(|| stack[0].radix.clone());
    let exact_first = root_cell
        .as_ref()
        .zip(cell_radices.as_ref())
        .is_some_and(|(scope, radices)| scope.is_fixed_vector(radices));
    let mut tail_radices = None;
    if let Some(req) = &opening_gold {
        if let Some(witness) = &incumbent.best {
            let choices = witness.witness.choices();
            ensure!(
                choices
                    .first()
                    .is_some_and(|choice| stack[0].witness_meets_gold_roles(choice, &pool, req)),
                "verified witness contradicts the Gold opening requirement"
            );
        }
        stack[0].opening_gold = Some(req.clone());
        stack[0].require_gold_recipes(model);
    }
    if let Some(requirement) = independent_opening_trade
        .as_ref()
        .filter(|p| p.first_new_required > 0)
    {
        // This station/crew filter is valid in either visit. The bound
        // above has reserved all the other visits' potential premiums.
        if let Some(witness) = &incumbent.best {
            let actions = witness.witness.choices();
            let (holder, sites) = (&requirement.holder, &requirement.stations);
            ensure!(
                actions.first().is_some_and(|first| stack[0]
                    .rooms
                    .iter()
                    .filter(|r| sites.contains(&r.id))
                    .any(|r| {
                        first
                            .actions
                            .iter()
                            .find_map(|a| match a {
                                Action::Assign(slot, crew) if slot == &r.id => {
                                    Some(crew.contains(holder))
                                }
                                _ => None,
                            })
                            .unwrap_or_else(|| {
                                r.current
                                    .iter()
                                    .any(|&digit| pool.get(digit) == Some(holder))
                            })
                    })),
                "verified witness contradicts the first new premium floor"
            );
        }
        stack[0].final_premium = Some((
            requirement.holder,
            requirement.first_new_required,
            requirement.stations.clone(),
        ));
        stack[0].requires_fresh_boundary_lock = requirement.requires_fresh_boundary_lock;
    }
    if order >= 4 && !resume {
        let cases = ceiling.as_ref().and_then(|root| root.recipe_cases.as_ref());
        stack[0].opening_factory_minimums =
            cases.and_then(|cases| cases.minimum_opening_rates.clone());
        stack[0].first_factory_pairs =
            cases.and_then(|cases| cases.minimum_first_rates_by_pair.clone());
        stack[0].improvement_factory_pairs =
            cases.and_then(|cases| cases.improvement_pairs.clone());
    }
    if let Some(progress) = retained {
        for (i, choice) in progress.path.iter().enumerate() {
            let parent = stack.last().unwrap();
            ensure!(
                parent.accepts(choice, &pool, model.staff_limit(&parent.node)),
                "前沿路径第 {} 班不是合法选择",
                i + 1
            );
            let child = parent
                .evaluate(model, choice.clone(), shifts[i], budget)?
                .ok_or_else(|| anyhow::anyhow!("无法重放搜索前沿"))?;
            let mut next =
                Frame::with_order(model, child, &pool, shifts[i + 1], terminal(i + 1), order)?;
            if i == 0 && opening_gold.is_some() {
                next.no_repeat_premium =
                    Frame::repeat_premium_ban(opening_gold.as_ref(), &mut next.node.state);
                next.require_gold_recipes(model);
                next.final_premium = envelope
                    .as_ref()
                    .zip(opening_gold.as_ref().and_then(|g| g.first_premium.as_ref()))
                    .and_then(|(env, prem)| {
                        env.required_final_premium_stations(
                            model,
                            prem,
                            &mut next.node,
                            shifts[i + 1],
                            &pool,
                        )
                    });
            }
            stack.push(next);
        }
        for (frame, cursor) in stack.iter_mut().zip(&progress.cursors) {
            ensure!(
                frame.radix.len() == cursor.digits.len()
                    && frame.radix.iter().zip(&cursor.digits).all(|(n, d)| d < n),
                "搜索前沿游标越界"
            );
            frame.digits.clone_from(&cursor.digits);
            frame.done = cursor.done;
        }
    }
    let mut budget_ceiling = None;
    let mut prunes = Prunes::default();
    let mut first_boundary = FirstTurnBoundary::default();
    let root_recipes = (order >= 4 && !resume)
        .then(|| {
            ceiling
                .as_ref()?
                .recipe_cases
                .as_ref()?
                .final_by_opening
                .as_ref()
                .zip(envelope.as_ref()?.work.as_ref())
        })
        .flatten();
    let mut cutoff = "budget";
    let mut active_root_digits = None;
    while !stack.is_empty() {
        let depth = stack.len() - 1;
        let frame = &mut stack[depth];
        if !frame.done {
            let newly_checked_second = depth == 1 && frame.ceiling.is_none();
            if depth == 0 {
                frame.ceiling = match scope_recipe_ceiling {
                    Some(Some(rank)) => ceiling.as_ref().map(|bound| bound.rank.min(rank)),
                    Some(None) => {
                        frame.done = true;
                        None
                    }
                    None => ceiling.as_ref().map(|bound| bound.rank),
                };
            } else if let (Some(bound), None) = (&envelope, frame.ceiling) {
                let mut top = bound.ceiling(
                    model,
                    &frame.node,
                    visits[depth],
                    &shifts[depth..],
                    seconds[depth],
                    false,
                    None,
                );
                if newly_checked_second && shifts.len() == 2 && !expired(deadline) {
                    if let Some(reduction) = ceiling.as_ref().and_then(|root| {
                        bound.tighten_terminal_cash_after_receipts(
                            model,
                            &frame.node,
                            shifts[depth],
                            root,
                            &mut top,
                        )
                    }) {
                        first_boundary.second_frames_with_gross_cash_caps += 1;
                        first_boundary.greatest_gross_cash_cap_reduction = first_boundary
                            .greatest_gross_cash_cap_reduction
                            .max(reduction);
                    }
                }
                frame.ceiling = Some(top.rank);

                frame.done = !top.possible
                    || model
                        .targets(&top.top)
                        .iter()
                        .any(|(_, goal, got)| got < goal);
                if newly_checked_second && shifts.len() == 2 && !frame.done && !expired(deadline) {
                    let already = frame.final_premium.as_ref().map_or(0, |p| p.1);
                    let cash = bound.final_premiums_from_real_cash_and_gold(
                        model,
                        &mut frame.node,
                        shifts[depth],
                        &pool,
                        top.qualified_gold_upper,
                        ceiling.as_ref().map(|root| root.qualified_gold_upper),
                        already,
                    );
                    if merge_final_premium(&mut frame.final_premium, cash) {
                        first_boundary.second_frames_with_actual_trade_floors += 1;
                    }
                    if let Some(rank) = incumbent.best.as_ref().map(|old| model.rank(old, true)) {
                        if top.rank > rank {
                            let score = bound.final_premium_stations_for_score(
                                model,
                                &mut frame.node,
                                shifts[depth],
                                &pool,
                                &top,
                                rank,
                            );
                            merge_final_premium(&mut frame.final_premium, score);
                        }
                    }
                }
                if newly_checked_second && !frame.done && frame.final_factory_frame {
                    let floors = top
                        .recipe_cases
                        .as_ref()
                        .and_then(|c| c.minimum_opening_rates.as_deref());
                    if floors
                        .is_some_and(|rows| rows.iter().flatten().flatten().any(|&rate| rate > 0))
                    {
                        first_boundary.second_frames_with_actual_factory_floors += 1;
                        frame.opening_factory_minimums =
                            combine_factory_floors(frame.opening_factory_minimums.take(), floors);
                    }
                }
                frame.recipe_cases = top.recipe_cases;
                if newly_checked_second && frame.done && top.top.lmd < model.options.min_lmd {
                    first_boundary.cuts_below_cash_floor += 1;
                    first_boundary.greatest_cash_upper_at_cut = first_boundary
                        .greatest_cash_upper_at_cut
                        .max(Some(top.top.lmd));
                }
            }
            if frame.done
                || frame
                    .remaining_ceiling()
                    .zip(incumbent.best.as_ref())
                    .is_some_and(|(top, old)| top <= model.rank(old, true))
            {
                frame.done = true;
                if newly_checked_second {
                    first_boundary.second_bound_cuts += 1;
                }
                pruned += 1;
            }
        }
        let remaining = frame.remaining_ceiling();
        let remaining_staff = model.staff_limit(&frame.node);
        let at_limit = expired(deadline) || (limit != 0 && evaluated >= limit);
        let saved_cursor = at_limit.then(|| (frame.digits.clone(), frame.done));
        let cases = if depth == 0 {
            ceiling.as_ref().and_then(|n| n.recipe_cases.as_ref())
        } else {
            frame.recipe_cases.as_ref()
        };
        let factory_prefix = if cases.is_some() {
            frame.factory_digits()
        } else {
            Vec::new()
        };
        let production_prefix =
            if cases.is_some() && envelope.as_ref().is_some_and(|e| e.long_orders.is_some()) {
                frame.last_production_digit()
            } else {
                None
            };
        let recipe_prefix = cases.and_then(|_| frame.recipe_prefix_digit());
        let grouped =
            recipe_prefix.is_some() || !factory_prefix.is_empty() || production_prefix.is_some();
        let Some((choice, ticket)) = frame.next_with_cursor(
            &pool,
            remaining_staff,
            grouped || scoped,
            envelope
                .as_ref()
                .and_then(|env| env.long_orders.as_ref())
                .map(|bound| {
                    (
                        bound,
                        shifts[depth].start,
                        shifts[depth].end - shifts[depth].start,
                    )
                }),
            root_recipes.map(|(_, work)| {
                (
                    &*model,
                    work,
                    incumbent.best.as_ref().map(|old| model.rank(old, true)),
                )
            }),
            ceiling
                .as_ref()
                .and_then(|n| (depth == 0).then_some(n.recipe_cases.as_ref()).flatten())
                .map(|c| c.ranks.as_slice()),
            deadline,
        ) else {
            if !frame.done {
                if let Some((digits, done)) = saved_cursor {
                    frame.digits = digits;
                    frame.done = done;
                }
                cutoff = "deadline";
                budget_ceiling = remaining;
                break;
            }
            let completed = stack.pop().unwrap();
            prunes.merge(&completed.prunes, true);
            if !unpruned {
                if cache.len() == 256 {
                    cache.pop_front();
                }
                cache.push_back(Completed {
                    depth,
                    node: completed.node,
                });
            }
            continue;
        };
        if let Some((digits, done)) = saved_cursor {
            frame.digits = digits;
            frame.done = done;
            if expired(deadline) {
                cutoff = "deadline";
            }
            budget_ceiling = remaining;
            break;
        }
        let cases = if depth == 0 {
            ceiling.as_ref().and_then(|n| n.recipe_cases.as_ref())
        } else {
            frame.recipe_cases.as_ref()
        };
        if let Some((cases, work)) = cases.zip(envelope.as_ref().and_then(|env| env.work.as_ref()))
        {
            let mask = work.opening_mask(model, &mut frame.node.state, &choice.actions);
            if mask
                .and_then(|mask| cases.ranks.get(mask))
                .is_some_and(|cap| {
                    cap.is_none_or(|upper| {
                        incumbent
                            .best
                            .as_ref()
                            .is_some_and(|old| upper <= model.rank(old, true))
                    })
                })
            {
                recipe_pruned += 1;
                if let Some((end, before)) = recipe_prefix.zip(ticket.as_deref()) {
                    frame.skip_prefix(before, end);
                    recipe_prefix_pruned += 1;
                }
                continue;
            }
        }
        if let Some(env) = envelope
            .as_ref()
            .filter(|_| cases.is_some() || frame.recipe_cases.is_some())
        {
            let incumbent_rank = incumbent.best.as_ref().map(|old| model.rank(old, true));
            let dominated = |cap: Option<candidates::Rank>| {
                cap.is_none_or(|rank| incumbent_rank.is_some_and(|old| rank <= old))
            };
            let mut project =
                |frame: &mut Frame, fixed: Option<&[String]>, prefix: Option<&[usize]>| {
                    let cache_id = fixed.and_then(|_| prefix.map(|digits| digits.len()));
                    if let Some(key) = prefix {
                        if let Some((_, cap)) = frame
                            .prefix_limits
                            .get(&cache_id)
                            .filter(|(digits, _)| digits.as_slice() == key)
                        {
                            return *cap;
                        }
                    }
                    let selection = work::OpeningConstraint {
                        actions: &choice.actions,
                        exact_recipes: prefix.is_none() || frame.choices_first,
                        fixed_traders: fixed.is_none(),
                        fixed_factory_prefix: fixed,
                    };
                    let group = env.ceiling(
                        model,
                        &frame.node,
                        visits[depth],
                        &shifts[depth..],
                        seconds[depth],
                        false,
                        Some(selection),
                    );
                    if fixed.is_none() {
                        first_boundary.observe_trade(depth, &group);
                    }
                    let cap = group.possible.then_some(group.rank);
                    // 只有配方排在座次前，固定前缀的上界才与未枚举的后缀无关。
                    if let Some(key) = prefix.filter(|_| frame.choices_first) {
                        frame.prefix_limits.insert(cache_id, (key.to_vec(), cap));
                    }
                    cap
                };
            let mut exact_group_checked = false;
            if let Some(before) = ticket.as_deref() {
                let mut fixed = Vec::new();
                let mut empty = false;
                let mut cut = None;
                for (id, end) in &factory_prefix {
                    fixed.push(id.clone());
                    empty |= choice.actions.iter().any(|a| matches!(a, Action::Assign(slot, ids) if slot == id && ids.iter().all(|&id| id <= 0)));
                    if !empty && fixed.len() < factory_prefix.len() {
                        continue;
                    }
                    if dominated(project(frame, Some(&fixed), Some(&before[..=*end]))) {
                        partial_factory_pruned += usize::from(fixed.len() < factory_prefix.len());
                        cut = Some(*end);
                        break;
                    }
                }
                if let Some(end) = cut {
                    frame.skip_prefix(before, end);
                    opening_cohort_pruned += 1;
                    continue;
                }
                if let Some(end) = production_prefix {
                    if dominated(project(frame, None, Some(&before[..=end]))) {
                        frame.skip_prefix(before, end);
                        production_cohort_pruned += 1;
                        continue;
                    }
                    exact_group_checked = frame.choices_first;
                }
            }
            if !exact_group_checked && dominated(project(frame, None, None)) {
                opening_staff_pruned += 1;
                continue;
            }
        }
        evaluated += 1;
        per_shift[depth] += 1;
        if depth == 0 {
            first_boundary.simulated_openings += 1;
        }
        let first_mask = if depth == 0 {
            root_recipes.and_then(|(_, work)| {
                work.opening_mask(model, &mut frame.node.state, &choice.actions)
            })
        } else {
            None
        };
        let mut next_recipe_ranks = first_mask
            .and_then(|mask| root_recipes?.0.get(mask))
            .cloned();
        let next_factory_floors = first_mask
            .and_then(|mask| {
                ceiling
                    .as_ref()?
                    .recipe_cases
                    .as_ref()?
                    .minimum_final_rates
                    .as_ref()?
                    .get(mask)
            })
            .cloned();
        let rate_probe = root_recipes.and_then(|(_, work)| {
            let masks = frame.opening_factory_minimums.as_ref()?;
            let mask = work.opening_mask(model, &mut frame.node.state, &choice.actions)?;
            let rates = masks.get(mask)?.as_deref()?;
            let pairs = frame
                .first_factory_pairs
                .as_ref()
                .and_then(|rows| rows.get(mask))
                .map(Vec::as_slice);
            (pairs.is_some() || rates.iter().any(|need| *need > 0))
                .then_some((work, mask, rates, pairs))
        });
        let trade_cap = envelope.as_ref().and_then(|e| e.long_orders.as_ref());
        let needed_trade = frame.premium_crew();
        let trade_probe = trade_cap
            .zip(needed_trade)
            .and_then(|(bound, (holder, need))| {
                trade_opening::TradeOpening::capture(
                    &mut frame.node.state,
                    holder,
                    need,
                    shifts[depth],
                )
                .map(|probe| (bound, probe))
            });
        let mut opening_cut = false;
        let mut trade_cut = false;
        let mut observed_terminal_masks = None;
        let child = if rate_probe.is_some() || trade_probe.is_some() {
            let mut observer = |state: &mut PlayerState| {
                if let Some((work, mask, rates, pairs)) = rate_probe {
                    let observed =
                        work.observed_factory_caps(state, mask, shifts[depth].start, rates, pairs);
                    opening_cut = !observed.viable;
                    observed_terminal_masks = observed.terminal_masks;
                }
                if !opening_cut {
                    if let Some((bound, probe)) = &trade_probe {
                        if depth == 0 {
                            first_boundary.post_action_trade_checks += 1;
                        }
                        trade_cut = probe.excludes(bound, state);
                        if depth == 0 && trade_cut {
                            first_boundary.post_action_trade_cuts += 1;
                        }
                    }
                }
                !opening_cut && !trade_cut
            };
            frame.evaluate_with_opening(
                model,
                choice,
                shifts[depth],
                budget,
                Some(&mut observer),
            )?
        } else {
            frame.evaluate(model, choice, shifts[depth], budget)?
        };
        let Some(child) = child else {
            if depth == 0 {
                first_boundary.rejected_openings += 1;
            }
            if opening_cut {
                prunes.post_action_factory = prunes.post_action_factory.saturating_add(1);
                pruned += 1;
            } else if trade_cut {
                prunes.premium_crew_order = prunes.premium_crew_order.saturating_add(1);
                pruned += 1;
            } else {
                rejected += 1;
            }
            continue;
        };
        if depth + 1 == shifts.len() {
            incumbent.consider(model, child);
            if let (Some(claim), Some(candidate)) = (claimed_rank, &incumbent.best) {
                let actual = model.rank(candidate, true);
                ensure!(
                    actual <= claim,
                    "counterexample to claimed optimal rank: {actual:?} > {claim:?}"
                );
            }
        } else if cache.iter().any(|done| {
            done.covers(
                depth + 1,
                &child,
                options.max_total_staff_room_changes.is_some(),
            )
        }) {
            merged += 1;
        } else {
            if depth == 0 && scoped {
                active_root_digits = ticket;
            }
            let mut next = Frame::with_order(
                model,
                child,
                &pool,
                shifts[depth + 1],
                terminal(depth + 1),
                order,
            )?;
            if depth == 0 && exact_first && shifts.len() == 2 {
                tail_radices = Some(next.radix.clone());
                if let Some(scope) = &tail_request {
                    next.enter_cell(scope)?;
                }
            }
            if let Some((ranks, allowed)) = next_recipe_ranks.as_mut().zip(observed_terminal_masks)
            {
                if ranks.len() <= u32::BITS as usize {
                    for (i, rank) in ranks.iter_mut().enumerate() {
                        if allowed & (1_u32 << i) == 0 {
                            *rank = None;
                        }
                    }
                }
            }
            next.final_recipe_ranks = next_recipe_ranks;
            next.opening_factory_minimums = next_factory_floors;
            next.final_factory_frame = true;
            if depth == 0 {
                if opening_gold.is_some() {
                    next.no_repeat_premium =
                        Frame::repeat_premium_ban(opening_gold.as_ref(), &mut next.node.state);
                    next.require_gold_recipes(model);
                }
                next.final_premium =
                    envelope
                        .as_ref()
                        .zip(opening_premium)
                        .and_then(|(env, prem)| {
                            env.required_final_premium_stations(
                                model,
                                prem,
                                &mut next.node,
                                shifts[depth + 1],
                                &pool,
                            )
                        });
            }
            if depth == 0 {
                first_boundary.admitted_second_visits += 1;
            }
            stack.push(next);
        }
    }
    let exhausted = stack.is_empty();
    // 未弹出的帧仅从根帧计入初始赤金约束。
    for (depth, frame) in stack.iter().enumerate() {
        prunes.merge(&frame.prunes, depth == 0);
    }
    let complete = exhausted && !resume && !scoped;
    let cell_complete = scoped && exhausted;
    if cell_complete && tail_request.is_some() && tail_radices.is_none() {
        if limit != 0 && evaluated >= limit {
            return Err(UnfinishedCell {
                version: order,
                binding,
                scope: root_cell.expect("scoped frame"),
                radices: cell_radices.expect("scoped frame has radices"),
                tail_radices,
                evaluated,
                first_boundary,
                cutoff: "budget",
                next_unresolved: None,
                prunes,
            }
            .into());
        }
        tail_radices = Some(validate_terminal_shape(
            model,
            &opening,
            &pool,
            root_cell.as_ref().expect("scoped frame"),
            shifts,
            [terminal(0), terminal(1)],
            order,
            budget,
            deadline,
        )?);
        evaluated = evaluated.saturating_add(1);
        per_shift[0] = per_shift[0].saturating_add(1);
    }
    // A scheduling hint only: a verifier must still recheck a complete
    // cover. Never step past the root choice of an unfinished child frame.
    let next_unresolved = if !scoped || exhausted {
        None
    } else if tail_request.is_some() {
        stack.get(1).filter(|f| !f.done).map(|f| f.digits.clone())
    } else if stack.len() > 1 {
        active_root_digits
    } else {
        stack.first().filter(|f| !f.done).map(|f| f.digits.clone())
    };
    let frontier = stack.last().filter(|_| !scoped).map(|last| Frontier {
        version: order,
        binding: binding.clone(),
        unpruned,
        path: last.node.witness.choices().into_iter().cloned().collect(),
        cursors: stack
            .iter()
            .map(|f| Cursor {
                digits: f.digits.clone(),
                done: f.done,
            })
            .collect(),
    });
    if let Some(journal) = journal.as_mut() {
        // Persist before requiring a feasible witness. Unknown target regions
        // can therefore continue without replaying already explored prefixes.
        if let Some(progress) = frontier.as_ref() {
            journal.append_pending(progress)?;
        } else if exhausted {
            journal.append_exhausted(&binding, unpruned)?;
        }
    }
    ensure!(
        !checking || complete,
        "witness replayed, but optimality verification hit the {cutoff} limit after {evaluated} transitions"
    );
    let Incumbent {
        mut best,
        leaves,
        feasible,
    } = incumbent;
    // 限额打断时，深搜可能只动过末班。常规搜索独立补解，动作顺序可能不同，
    // 所以只用于择优输出，不参与证明范围内的上下界或状态合并。
    let lower_rank = best.as_ref().map(|n| model.rank(n, true));
    let certificate = best.as_ref().map(|n| n.certificate(model, &binding));
    let upper_rank = if resume {
        // Imported cursors can order exploration, never certify skipped work.
        ceiling
            .as_ref()
            .map(|top| lower_rank.map_or(top.rank, |lo| lo.max(top.rank)))
    } else if complete || cell_complete {
        lower_rank
    } else {
        // Include the decision intercepted by the limit, even if it was last
        // in its frame. Closed ancestors need no further work.
        budget_ceiling
            .and_then(|start| {
                stack
                    .iter()
                    .filter(|f| !f.done)
                    .try_fold(start, |top, f| Some(top.max(f.remaining_ceiling()?)))
            })
            .map(|upper| lower_rank.map_or(upper, |lower| upper.max(lower)))
    };
    let cell_upper_rank = upper_rank.map(|rank| {
        scope_recipe_ceiling.flatten().map_or(rank, |bound| {
            rank.min(lower_rank.map_or(bound, |lo| lo.max(bound)))
        })
    });
    let upper_rank = if scoped {
        ceiling
            .as_ref()
            .map(|top| lower_rank.map_or(top.rank, |lo| top.rank.max(lo)))
    } else {
        upper_rank
    };
    let bound = lower_rank.map(|r| r.0);
    let mut source = "enumeration";
    let mut fallback = None;
    let mut total =
        evaluated.saturating_add(seed_seat_stats.map_or(0, |(evaluated, _, _, _)| evaluated));
    if !complete && !scoped && !unpruned && !resume && deadline.is_none() {
        let result = warm.unwrap_or_else(|| {
            search::run(model, opening, shifts, shifts.last().unwrap().end, budget)
        });
        match result {
            Ok(beam) => {
                total += beam.evaluated;
                let rank = model.rank(&beam.best, true);
                fallback = Some(json!({"evaluated":beam.evaluated, "objective":rank.0}));
                if best.as_ref().is_none_or(|n| rank > model.rank(n, true)) {
                    source = "beam";
                    best = Some(beam.best);
                }
            }
            Err(err) if best.is_none() => bail!(
                "proof budget exhausted after {evaluated} evaluations without a feasible witness; feasibility unknown; fallback: {err:#}"
            ),
            Err(err) => fallback = Some(json!({"error":format!("{err:#}")})),
        }
    } else if let Some(Ok(seed)) = warm {
        total += seed.evaluated;
    }
    if cell_complete && best.is_none() {
        return Err(EmptyCell {
            version: order,
            binding,
            scope: root_cell.expect("scoped frame"),
            radices: cell_radices.expect("scoped frame has radices"),
            tail_radices,
            evaluated,
            first_boundary,
            prunes,
        }
        .into());
    }
    if scoped && best.is_none() {
        return Err(UnfinishedCell {
            version: order,
            binding,
            scope: root_cell.expect("scoped frame"),
            radices: cell_radices.expect("scoped frame has radices"),
            tail_radices,
            evaluated,
            first_boundary,
            cutoff,
            next_unresolved,
            prunes,
        }
        .into());
    }
    let best = best.ok_or_else(|| {
        if resume && exhausted {
            return anyhow::anyhow!(
                "resumed exploration exhausted its cursor after {evaluated} evaluations without a feasible witness; feasibility unknown"
            );
        }
        if !complete {
            return anyhow::anyhow!(
                "proof stopped at the {cutoff} limit after {evaluated} evaluations without a feasible witness; feasibility unknown{}",
                if prunes.gold_role == 0 { String::new() } else {
                    format!(" ({} opening prefixes excluded by the Gold requirement)", prunes.gold_role)
                }
            );
        }
        anyhow::anyhow!(
        "no feasible joint schedule in the configured decision space after {evaluated} evaluations"
    )
    })?;
    let relaxed = ceiling.as_ref().map(|n| n.rank.0);
    let upper = upper_rank.map(|rank| rank.0);
    ensure!(
        lower_rank
            .zip(ceiling.as_ref().map(|root| root.rank))
            .is_none_or(|(lo, hi)| lo <= hi),
        "proof rank bound contradicted by a feasible schedule"
    );
    let long_orders_report = envelope.as_ref().and_then(|env| env.long_orders.as_ref()).map(|bound| json!({
        "holder":bound.holder,"maxOrders":bound.max_orders,"ratesPer10000":bound.rates,
        "importedClocks":bound.imported_clocks,"fullOrdersByPeriod":bound.full_orders,
        "deferredLegacyStationFullPremiumUpper":bound.legacy_premium_terminal_cap.as_ref().map(|(_, upper, _)| upper),
        "legacyPremiumModeMask":bound.legacy_premium_terminal_cap.as_ref().map(|(_, _, modes)| modes),
        "roleFreeRootPremiumUpper":envelope.as_ref().and_then(|e| e.role_free_root_premium_upper.get()),
        "firstMintCandidates":bound.first_mint_candidates,
        "firstVisitMintCapsAtUncoupledPremiumLimit":bound.first_joint_mint_caps, "firstVisitCrewPremiumLimit":bound.first_crew_premium_cap, "firstVisitSynchronizedMintCount":bound.first_synchronized_ids
    }));
    let mut report = json!({
        "scope":"fixed_layout_joint_staffing_and_configured_production",
        "actionOrder":"mandatory_orundum_then_production_then_staff_by_slot",
        "endOperations":"configured_policy",
        "complete":complete,
        "termination":if cell_complete {"cell_exhausted"} else if resume && exhausted {"resumed_unverified"} else if !complete {cutoff} else if pruned + recipe_pruned + opening_staff_pruned + opening_cohort_pruned + production_cohort_pruned != 0 {"bounded"} else {"exhausted"},
        "evaluationLimit":(limit != 0).then_some(limit),
        "evaluated":evaluated, "selected":source, "fallback":fallback,
        "eligibleStaff":pool.len()-1, "staffRooms":room_ids, "seats":seat_count,
        "experienceCreditQuantum":envelope.as_ref().map_or_else(|| model.experience_quantum(), |bound| bound.experience_quantum(model)),
        "evaluationsByPeriod":per_shift, "rejected":rejected, "merged":merged,
        "visitedLeaves":leaves, "feasibleLeaves":feasible,
        "firstWitnessEvaluations":first_witness_evaluations,
        "guidedEvaluations":guided,"speedProjections":projections,"prunedSubtrees":pruned,
        "capacityRelaxation":ceiling.as_ref().map(|n| n.capacity.clone().unwrap_or_else(||json!({"objective":relaxed,"lmd":n.top.lmd,"exp":n.top.exp,"goldBars":n.top.bars}))),
        "workRelaxation":ceiling.as_ref().and_then(|n| {
            n.capacity.as_ref()?;
            let speed = &envelope.as_ref()?.work.as_ref()?.speed;
            let mut report = json!({"objective":relaxed,"lmd":n.top.lmd,"exp":n.top.exp,"goldBars":n.top.bars,
                "stationFrontier":n.station_frontier,
                "lmdUpperByExperience":n.cash_bands,
                "jointProductWorkPairs":n.product_frontier_size,
                "recipePatternCount":n.recipe_cases.as_ref().map(|x| x.patterns),
                "openingRecipeUpperRanks":n.recipe_cases.as_ref().map(|x| x.ranks.iter().map(|r| r.map(rank_value)).collect::<Vec<_>>()),
                "longOrders":long_orders_report,
                "seconds":seconds[0],"totalRatePer10000":speed.total_rate,
                "goldRatesPer10000":speed.gold_rates,
                "singleRatePer10000":speed.single_rate,"retainedRooms":speed.retained_rooms,"occupancyBoundSources":speed.occupancy_bound_sources});
            report["goldBarsUnderHardTargets"] = json!(n.qualified_gold_upper);
            Some(report)
        }),
        "lowerBound":bound, "upperBound":upper,
        "objectiveGap":upper.zip(bound).map(|(hi,lo)| hi-lo),
    });
    if let Some(cases) = ceiling.as_ref().and_then(|n| n.recipe_cases.as_ref()) {
        report["workRelaxation"]["mixedStaffTightenedRecipePatterns"] =
            json!(cases.mixed_staff_tightened_patterns);
        report["workRelaxation"]["openingStaffFloorCuts"] = json!(cases.opening_staff_floor_cuts);
        report["workRelaxation"]["replayedRecipeHistoryMasks"] =
            json!(cases.replayed_recipe_history_masks);
    }
    if let Some(matrix) = ceiling
        .as_ref()
        .and_then(|n| n.recipe_cases.as_ref())
        .and_then(|cases| cases.final_by_opening.as_ref())
    {
        let values = matrix
            .iter()
            .map(|row| row.iter().map(|r| r.map(rank_value)).collect::<Vec<_>>())
            .collect::<Vec<_>>();
        report["workRelaxation"]["recipeTrajectoryUpperRanks"] = json!(values);
    }
    report["certificate"] = json!(certificate);
    report["explorationFrontier"] = json!(frontier);
    if let Some((radices, scope)) = cell_radices.zip(root_cell) {
        // A globally feasible reference is not in this cell unless local
        // enumeration found something better and replaced its certificate.
        let reference_only = scoped_reference.is_some() && lower_rank == scoped_reference;
        report["rootCell"] = json!({
            "version": order, "binding": binding, "prefix": scope.prefix, "nextDigit": scope.next_digit, "tail": scope.tail,
            "radices": radices, "tailRadices": tail_radices, "nextUnresolved": next_unresolved,
            "complete": cell_complete, "upperRank": cell_upper_rank.map(rank_value),
            "referenceOnly": reference_only, "referenceRank": scoped_reference.map(rank_value),
            "scopeRecipeUpperRank": scope_recipe_ceiling.flatten().map(rank_value),
            "localLowerRank": (!reference_only).then_some(lower_rank).flatten().map(rank_value)
        });
    }
    report["resumedExploration"] = json!(resume);
    report["prunedOpeningRecipes"] = json!(recipe_pruned);
    report["prunedRecipePrefixes"] = json!(recipe_prefix_pruned);
    report["prunedOpeningFactoryTeams"] = json!(opening_staff_pruned);
    report["prunedOpeningFactoryPrefixes"] = json!(opening_cohort_pruned);
    report["prunedPartialFactoryPrefixes"] = json!(partial_factory_pruned);
    report["prunedProductionPrefixes"] = json!(production_cohort_pruned);
    report["firstTurnBoundary"] = json!(first_boundary);
    prunes.write(&mut report);
    report["replayedWitnessAlternatives"] = json!(deletion_trials);
    report["certificateVerified"] = json!(checking && complete);
    report["initialWitnessReplayed"] = json!(seed.is_some() && !checking);
    report["reusedScopedReferenceReplay"] = json!(shared_seed_replay);
    report["policyCandidateReplayed"] = json!(candidate.is_some());
    if let Some((checked, terminal, improved, complete)) = seed_seat_stats {
        report["seedSeatRefinement"] = json!({"evaluated": checked, "terminalAlternativesEvaluated": terminal, "improvedSeats": improved,
            "allRequestedSeatsChecked": complete, "isGlobalProof": false});
    }
    report["usesRelaxations"] = json!(envelope.is_some());
    report["comparisonProductionWork"] = json!(used_comparison_work);
    report["lowerRank"] = json!(lower_rank.map(rank_value));
    report["upperRank"] = json!(upper_rank.map(rank_value));
    report["primaryObjectiveProven"] =
        json!(!scoped && bound.zip(upper).is_some_and(|(lo, hi)| lo == hi));
    report["rootUpperRank"] = json!(ceiling.as_ref().map(|root| rank_value(root.rank)));
    report["zeroActionSplit"] = json!(zero_action_split);
    report["timeLimitMs"] = json!(time_limit_ms);
    report["openingGoldRequirement"] = opening_gold_diagnostic;
    report["proofElapsedMs"] = json!(started.elapsed().as_millis() as u64);
    if let Some(bounds) = &envelope {
        report["workUnavailableReason"] = json!(bounds.work_unavailable);
    }
    Ok((
        search::SearchResult {
            baseline,
            best,
            evaluated: total,
        },
        Proof { complete, report },
    ))
}
