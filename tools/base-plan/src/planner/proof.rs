//! 固定布局的联合排班证明。迭代遍历决策树，不预先展开人员排列或跨班笛卡尔积。

mod ceiling;
mod cell;
mod certificate;
mod cursor;
mod envelope;
mod failure;
mod filters;
mod frame;
mod gold_requirement;
mod guide;
mod journal;
mod seed_seat;
mod session;
mod trade_opening;
mod work;

pub(crate) use failure::{EmptyCell, UnfinishedCell};
use filters::{
    changes_upper, combine_factory_floors, FactoryPairs, gold_recipe_at_start, GoldRecipeFilter,
    recipe_trajectory_blocked,
};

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
