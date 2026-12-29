//! 同批次的启用条件必须在修改状态前统一读取。

use anyhow::Result;
use dtnext_rules_core::prelude::*;
use Phase::{AfterAdvance, BeforeAdvance};
use Projection::{KeepScales, RefreshAtSameTime, RefreshScales};

const BUILDING_ELAPSED_CLUE_GUARANTEE: u8 = 1;
const BUILDING_ELAPSED_WAREHOUSE: u8 = 2;
const BUILDING_ELAPSED_FIXED_ORDERS: u8 = 3;
const BUILDING_ELAPSED_DORM_LOCK: u8 = 4;
const BUILDING_ELAPSED_TRADE_INIT: u8 = 5;
const BUILDING_ELAPSED_TRAIN_ASSIST: u8 = 6;
const BUILDING_ELAPSED_TRAIN_WISDOM: u8 = 7;
const BUILDING_ELAPSED_CONTROL_EXPANSION: u8 = 8;
const BUILDING_ELAPSED_CONTROL_FACTION_MOOD: u8 = 9;
const BUILDING_ELAPSED_CLUE_IDLE: u8 = 10;
const BUILDING_ELAPSED_HIRE_IDLE_MOOD: u8 = 11;
const BUILDING_ELAPSED_CONTROL_TRADE_THRESHOLD: u8 = 12;
const BUILDING_ELAPSED_LOCAL_DORM_POINTS: u8 = 13;
const BUILDING_ELAPSED_CLUE_TENDENCY: u8 = 14;
const BUILDING_ELAPSED_RECYCLE_COMPLETION: u8 = 15;
const BUILDING_ELAPSED_DORM_SKILL_SCOPES: u8 = 16;
const BUILDING_ELAPSED_PRECISE_AP: u8 = 17;
const BUILDING_ELAPSED_TIMED_AUTO_PRESET: u8 = 18;
const BUILDING_ELAPSED_DORM_ENTRY_ORDER: u8 = 19;
const BUILDING_ELAPSED_WORKSHOP_AP_COST: u8 = 20;
const BUILDING_ELAPSED_DORM_MEASURE_SCOPE: u8 = 21;
const BUILDING_ELAPSED_TRADE_LONG_MOOD: u8 = 22;
const BUILDING_ELAPSED_TRADE_PARTNER_PRESENCE: u8 = 23;
const BUILDING_ELAPSED_MANUFACTURE_PARTNER_PRESENCE: u8 = 24;
const BUILDING_ELAPSED_DORM_SELF_COUNT: u8 = 25;
const BUILDING_ELAPSED_WORKSHOP_DORM_THRESHOLD: u8 = 26;
const BUILDING_ELAPSED_RECYCLE_MOOD_COST: u8 = 27;
const BUILDING_ELAPSED_TRADE_GOLD_LINE_GLOBAL: u8 = 28;
const BUILDING_ELAPSED_MULTI_RESOURCE_SPEED: u8 = 29;
const BUILDING_ELAPSED_MANUFACTURE_TRADE_GOLD_SCOPE: u8 = 30;
const BUILDING_ELAPSED_MANUFACTURE_FORMULA_SPEED_SCOPE: u8 = 31;
const BUILDING_ELAPSED_MANUFACTURE_SELF_COST_SCOPE: u8 = 32;
const BUILDING_ELAPSED_FACILITY_LEVEL_SCOPE: u8 = 33;
const BUILDING_ELAPSED_CONTROL_TRAINING_SCOPE: u8 = 34;
const BUILDING_ELAPSED_CLUE_TENDENCY_SCOPE: u8 = 35;
const BUILDING_ELAPSED_TRADE_ORDER_RARITY: u8 = 36;
const BUILDING_ELAPSED_ACTIVITY_ROOM_EXCLUSION: u8 = 37;
pub const BUILDING_ELAPSED_CONTROL_STATIC_SKILL_SCOPE: u8 = 39;
const BUILDING_ELAPSED_FAVOR_BUBBLES: u8 = 40;
const BUILDING_ELAPSED_WORKSHOP_FORMULA_WIRE: u8 = 41;
pub const BUILDING_ELAPSED_CONTROL_FACTION_ROSTER: u8 = 42;
pub const BUILDING_ELAPSED_SKILL_DATA_FIXES: u8 = 43;
const BUILDING_ELAPSED_CONSTRUCTION_WAREHOUSE: u8 = 44;
const BUILDING_ELAPSED_HIRE_TIRED_WORK: u8 = 45;
const BUILDING_ELAPSED_MANUFACTURE_STAFFING: u8 = 46;
const BUILDING_ELAPSED_PRODUCTION_IDLE: u8 = 47;
const BUILDING_ELAPSED_MEETING_REMAINING: u8 = 48;
const BUILDING_ELAPSED_MANUFACTURE_TOTAL_CAPACITY: u8 = 49;
const BUILDING_ELAPSED_TRAINING_REMAINING: u8 = 50;

pub const CURRENT_VERSION: u8 = BUILDING_ELAPSED_TRAINING_REMAINING;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    BeforeAdvance,
    AfterAdvance,
}

#[derive(Clone, Copy)]
enum Projection {
    KeepScales,
    RefreshScales,
    RefreshAtSameTime,
}

struct Milestone {
    version: u8,
    phase: Phase,
    projection: Projection,
    enabled: fn(&mut PlayerState) -> bool,
    activate: fn(&mut PlayerState, &Package, i64) -> Result<()>,
}

pub struct ActivationFlag(pub(crate) &'static [&'static str]);

impl ActivationFlag {
    pub fn enabled_at(&self, player: &mut PlayerState) -> Option<i64> {
        crate::ext::ext_get_i64(player, self.0)
    }

    pub fn enabled(&self, player: &mut PlayerState) -> bool {
        self.enabled_at(player).is_some()
    }

    pub fn activate(&self, player: &mut PlayerState, ts: i64) -> RuleResult {
        crate::ext::ext_set_i64(player, self.0, ts)?;
        Ok(())
    }
}

macro_rules! step {
    ($version:expr, $phase:ident, $projection:ident, $flag:path) => {
        Milestone {
            version: $version,
            phase: $phase,
            projection: $projection,
            enabled: |player| $flag.enabled(player),
            activate: |player, _, ts| Ok($flag.activate(player, ts)?),
        }
    };
    ($version:expr, $phase:ident, $projection:ident, $enabled:path => $activate:path) => {
        Milestone {
            version: $version,
            phase: $phase,
            projection: $projection,
            enabled: |player| $enabled(player),
            activate: |player, _, ts| {
                $activate(player, ts)?;
                Ok(())
            },
        }
    };
}

// 线索倾向必须先于作用域启用，不能按版本号重排。
const MILESTONES: &[Milestone; 50] = &[
    step!(0, BeforeAdvance, RefreshAtSameTime, crate::recycle::enabled => crate::recycle::enable),
    step!(BUILDING_ELAPSED_CLUE_GUARANTEE, BeforeAdvance, KeepScales, crate::clue::guarantee_enabled => crate::clue::enable_guarantee),
    step!(BUILDING_ELAPSED_FAVOR_BUBBLES, BeforeAdvance, KeepScales, crate::intimacy::favor_bubbles_enabled => crate::intimacy::enable_favor_bubbles),
    step!(BUILDING_ELAPSED_ACTIVITY_ROOM_EXCLUSION, AfterAdvance, RefreshScales, crate::skills::ACTIVITY_ROOM_EXCLUSION),
    step!(BUILDING_ELAPSED_CONTROL_STATIC_SKILL_SCOPE, AfterAdvance, RefreshScales, crate::mood::control_static_skill_scope_enabled => crate::mood::enable_control_static_skill_scope),
    step!(BUILDING_ELAPSED_WAREHOUSE, AfterAdvance, KeepScales, crate::manufacture::warehouse_enabled => crate::manufacture::enable_warehouse),
    Milestone {
        version: BUILDING_ELAPSED_FIXED_ORDERS,
        phase: AfterAdvance,
        projection: KeepScales,
        enabled: |player| crate::trading::fixed_orders_enabled(player),
        activate: |player, package, ts| {
            crate::trading::enable_fixed_orders(player, ts)?;
            crate::trading::prepare_fixed_orders(player, package, ts)?;
            Ok(())
        },
    },
    step!(BUILDING_ELAPSED_DORM_LOCK, AfterAdvance, RefreshScales, crate::mood::dorm_lock_enabled => crate::mood::enable_dorm_lock),
    step!(BUILDING_ELAPSED_TRADE_INIT, AfterAdvance, RefreshScales, crate::trading::TRADE_INIT),
    step!(BUILDING_ELAPSED_TRAIN_ASSIST, AfterAdvance, RefreshScales, crate::specialization::TRAINING_ASSIST),
    Milestone {
        version: BUILDING_ELAPSED_TRAIN_WISDOM,
        phase: AfterAdvance,
        projection: RefreshScales,
        enabled: |player| crate::specialization::training_wisdom_enabled(player),
        activate: |player, package, ts| {
            crate::specialization::enable_training_wisdom(player, package, ts)?;
            Ok(())
        },
    },
    step!(BUILDING_ELAPSED_CONTROL_EXPANSION, AfterAdvance, RefreshScales, crate::mood::CONTROL_EXPANSION),
    step!(BUILDING_ELAPSED_CONTROL_FACTION_MOOD, AfterAdvance, RefreshScales, crate::mood::CONTROL_FACTION_MOOD),
    step!(BUILDING_ELAPSED_CLUE_IDLE, AfterAdvance, KeepScales, crate::clue::ELAPSED_IDLE),
    step!(BUILDING_ELAPSED_HIRE_IDLE_MOOD, AfterAdvance, RefreshScales, crate::accrue::HIRE_IDLE_MOOD),
    step!(BUILDING_ELAPSED_CONTROL_TRADE_THRESHOLD, AfterAdvance, RefreshScales, crate::mood::CONTROL_TRADE_THRESHOLD),
    step!(BUILDING_ELAPSED_LOCAL_DORM_POINTS, AfterAdvance, RefreshScales, crate::resource_points::LOCAL_DORM_POINTS),
    step!(BUILDING_ELAPSED_CLUE_TENDENCY, AfterAdvance, RefreshScales, crate::clue::tendency_enabled => crate::clue::enable_tendency),
    step!(BUILDING_ELAPSED_RECYCLE_COMPLETION, AfterAdvance, RefreshScales, crate::recycle::COMPLETION_FIX),
    step!(BUILDING_ELAPSED_DORM_SKILL_SCOPES, AfterAdvance, RefreshScales, crate::mood::DORM_SCOPE_FIX),
    step!(BUILDING_ELAPSED_PRECISE_AP, AfterAdvance, RefreshScales, crate::mood::BUILDING_AP_FIX),
    step!(BUILDING_ELAPSED_TIMED_AUTO_PRESET, AfterAdvance, KeepScales, crate::room::TIMED_AUTO_PRESET),
    step!(BUILDING_ELAPSED_DORM_ENTRY_ORDER, AfterAdvance, KeepScales, crate::room::DORM_ENTRY_ORDER),
    step!(BUILDING_ELAPSED_WORKSHOP_AP_COST, AfterAdvance, RefreshScales, crate::workshop::synthesis::fixed_workshop_ap_cost_enabled => crate::workshop::synthesis::enable_fixed_workshop_ap_cost),
    step!(BUILDING_ELAPSED_WORKSHOP_FORMULA_WIRE, AfterAdvance, RefreshScales, crate::workshop::FORMULA_WIRE),
    step!(BUILDING_ELAPSED_DORM_MEASURE_SCOPE, AfterAdvance, RefreshScales, crate::mood::DORM_MEASURE_SCOPE),
    step!(BUILDING_ELAPSED_TRADE_LONG_MOOD, AfterAdvance, RefreshScales, crate::trading::LONG_ORDER_MOOD),
    step!(BUILDING_ELAPSED_TRADE_PARTNER_PRESENCE, AfterAdvance, RefreshScales, crate::room::speed::TRADE_PARTNER_PRESENCE),
    step!(BUILDING_ELAPSED_MANUFACTURE_PARTNER_PRESENCE, AfterAdvance, RefreshScales, crate::room::speed::MANUFACTURE_PARTNER_PRESENCE),
    step!(BUILDING_ELAPSED_DORM_SELF_COUNT, AfterAdvance, RefreshScales, crate::mood::DORM_SELF_COUNT_FIX),
    step!(BUILDING_ELAPSED_WORKSHOP_DORM_THRESHOLD, AfterAdvance, KeepScales, crate::workshop::synthesis::workshop_dorm_threshold_fix_enabled => crate::workshop::synthesis::enable_workshop_dorm_threshold_fix),
    step!(BUILDING_ELAPSED_RECYCLE_MOOD_COST, AfterAdvance, RefreshScales, crate::recycle::mood_cost_projection_enabled => crate::recycle::enable_mood_cost_projection),
    step!(BUILDING_ELAPSED_TRADE_GOLD_LINE_GLOBAL, AfterAdvance, RefreshScales, crate::room::speed::trade_gold_line_global_enabled => crate::room::speed::enable_trade_gold_line_global),
    step!(BUILDING_ELAPSED_MULTI_RESOURCE_SPEED, AfterAdvance, RefreshScales, crate::room::speed::multi_resource_speed_enabled => crate::room::speed::enable_multi_resource_speed),
    step!(BUILDING_ELAPSED_MANUFACTURE_TRADE_GOLD_SCOPE, AfterAdvance, RefreshScales, crate::room::speed::manufacture_trade_gold_scope_enabled => crate::room::speed::enable_manufacture_trade_gold_scope),
    step!(BUILDING_ELAPSED_MANUFACTURE_FORMULA_SPEED_SCOPE, AfterAdvance, RefreshScales, crate::room::speed::manufacture_formula_speed_scope_enabled => crate::room::speed::enable_manufacture_formula_speed_scope),
    step!(BUILDING_ELAPSED_MANUFACTURE_SELF_COST_SCOPE, AfterAdvance, RefreshScales, crate::mood::manufacture_self_cost_elimination_fix_enabled => crate::mood::enable_manufacture_self_cost_elimination_fix),
    step!(BUILDING_ELAPSED_FACILITY_LEVEL_SCOPE, AfterAdvance, RefreshScales, crate::resource_points::facility_level_scope_enabled => crate::resource_points::enable_facility_level_scope),
    step!(BUILDING_ELAPSED_CONTROL_TRAINING_SCOPE, AfterAdvance, RefreshScales, crate::mood::control_training_scope_enabled => crate::mood::enable_control_training_scope),
    step!(BUILDING_ELAPSED_CLUE_TENDENCY_SCOPE, AfterAdvance, RefreshScales, crate::clue::TENDENCY_SCOPE),
    step!(BUILDING_ELAPSED_TRADE_ORDER_RARITY, AfterAdvance, KeepScales, crate::trading::TRADE_ORDER_RARITY),
    step!(BUILDING_ELAPSED_CONTROL_FACTION_ROSTER, AfterAdvance, RefreshScales, crate::mood::CONTROL_FACTION_ROSTER),
    Milestone {
        version: BUILDING_ELAPSED_SKILL_DATA_FIXES,
        phase: AfterAdvance,
        projection: RefreshScales,
        enabled: |player| crate::skills::SKILL_DATA_FIXES.enabled(player),
        activate: |player, package, ts| {
            crate::manufacture::backfill_warehouse_capacity(player, package)?;
            crate::skills::SKILL_DATA_FIXES.activate(player, ts)?;
            Ok(())
        },
    },
    Milestone {
        version: BUILDING_ELAPSED_CONSTRUCTION_WAREHOUSE,
        phase: AfterAdvance,
        projection: KeepScales,
        enabled: crate::manufacture::construction_warehouse_enabled,
        activate: |player, package, ts| {
            crate::manufacture::enable_construction_warehouse(player, package, ts)?;
            Ok(())
        },
    },
    step!(BUILDING_ELAPSED_HIRE_TIRED_WORK, AfterAdvance, RefreshScales, crate::accrue::HIRE_TIRED_WORK),
    step!(BUILDING_ELAPSED_MANUFACTURE_STAFFING, BeforeAdvance, RefreshScales, crate::manufacture::staffing_timeline_enabled => crate::manufacture::enable_staffing_timeline),
    step!(BUILDING_ELAPSED_PRODUCTION_IDLE, BeforeAdvance, RefreshScales, crate::trading::PRODUCTION_IDLE),
    Milestone {
        version: BUILDING_ELAPSED_TRAINING_REMAINING,
        phase: BeforeAdvance,
        projection: RefreshScales,
        enabled: |player| crate::specialization::REMAINING_TRAINING.enabled(player),
        activate: |player, _, ts| Ok(crate::specialization::enable_remaining_training(player, ts)?),
    },
    Milestone {
        version: BUILDING_ELAPSED_MEETING_REMAINING,
        phase: BeforeAdvance,
        projection: RefreshScales,
        enabled: |player| crate::clue::REMAINING_POINTS.enabled(player),
        activate: |player, package, ts| {
            crate::clue::enable_remaining_points(player, package, ts)?;
            Ok(())
        },
    },
    Milestone {
        version: BUILDING_ELAPSED_MANUFACTURE_TOTAL_CAPACITY,
        phase: BeforeAdvance,
        projection: RefreshAtSameTime,
        enabled: |player| crate::manufacture::TOTAL_CAPACITY.enabled(player),
        activate: |player, package, ts| {
            crate::manufacture::enable_total_capacity(player, package, ts)?;
            Ok(())
        },
    },
];

const _: () = assert!(MILESTONES.len() <= u64::BITS as usize);

pub(super) struct ActivationPlan<'a> {
    pending: u64,
    package: Option<&'a Package>,
}

impl<'a> ActivationPlan<'a> {
    pub(super) fn collect(
        player: &mut PlayerState,
        package: Option<&'a Package>,
        version: u8,
    ) -> Self {
        let mut pending = 0;
        if package.is_some() {
            for (i, step) in MILESTONES.iter().enumerate() {
                if version >= step.version && !(step.enabled)(player) {
                    pending |= 1 << i;
                }
            }
        }
        Self { pending, package }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.pending == 0
    }

    pub(super) fn refresh_scales(&self, same_time: bool) -> bool {
        self.steps().any(|step| match step.projection {
            KeepScales => false,
            RefreshScales => true,
            RefreshAtSameTime => same_time,
        })
    }

    pub(super) fn before_advance(&self, player: &mut PlayerState, ts: i64) -> Result<()> {
        self.apply(BeforeAdvance, player, ts)
    }

    pub(super) fn after_advance(&self, player: &mut PlayerState, ts: i64) -> Result<()> {
        self.apply(AfterAdvance, player, ts)
    }

    fn steps(&self) -> impl Iterator<Item = &'static Milestone> + '_ {
        MILESTONES
            .iter()
            .enumerate()
            .filter_map(move |(i, step)| (self.pending & (1 << i) != 0).then_some(step))
    }

    fn apply(&self, phase: Phase, player: &mut PlayerState, ts: i64) -> Result<()> {
        if let Some(package) = self.package {
            for step in self.steps().filter(|step| step.phase == phase) {
                (step.activate)(player, package, ts)?;
            }
        }
        Ok(())
    }
}
