//! 按 WAL 版本启用基建规则；同一批的启用条件在修改状态前统一读取。

use anyhow::Result;
use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::persist::*;
use Phase::{AfterAdvance, BeforeAdvance};
use Projection::{KeepScales, RefreshAtSameTime, RefreshScales};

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

fn manufacture_partner_presence_enabled(player: &mut PlayerState) -> bool {
    dtnext_rules::ext::ext_get_i64(player, &["building", "manufacturePartnerPresence"]).is_some()
}

// 普通开关只读自身标记，再调用规则层按时间启用。
macro_rules! step {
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

// 顺序是重放语义的一部分，不按版本号排序。线索作用域的最低版本晚于线索倾向，
// 因而走到作用域启用时，倾向已经启用或会在本轮更早启用。
const MILESTONES: &[Milestone; 45] = &[
    step!(0, BeforeAdvance, RefreshAtSameTime, dtnext_rules::recycle::enabled => dtnext_rules::recycle::enable),
    step!(BUILDING_ELAPSED_CLUE_GUARANTEE, BeforeAdvance, KeepScales, dtnext_rules::clue::guarantee_enabled => dtnext_rules::clue::enable_guarantee),
    step!(BUILDING_ELAPSED_FAVOR_BUBBLES, BeforeAdvance, KeepScales, dtnext_rules::intimacy::favor_bubbles_enabled => dtnext_rules::intimacy::enable_favor_bubbles),
    step!(BUILDING_ELAPSED_ACTIVITY_ROOM_EXCLUSION, AfterAdvance, RefreshScales, dtnext_rules::building_skills::activity_room_exclusion_enabled => dtnext_rules::building_skills::enable_activity_room_exclusion),
    step!(BUILDING_ELAPSED_TRADE_ORDER_DURATION_SCOPE, AfterAdvance, RefreshScales, dtnext_rules::trading::order_duration_scope_enabled => dtnext_rules::trading::enable_order_duration_scope),
    step!(BUILDING_ELAPSED_CONTROL_STATIC_SKILL_SCOPE, AfterAdvance, RefreshScales, dtnext_rules::mood::control_static_skill_scope_enabled => dtnext_rules::mood::enable_control_static_skill_scope),
    step!(BUILDING_ELAPSED_WAREHOUSE, AfterAdvance, KeepScales, dtnext_rules::manufacture::warehouse_enabled => dtnext_rules::manufacture::enable_warehouse),
    Milestone {
        version: BUILDING_ELAPSED_FIXED_ORDERS,
        phase: AfterAdvance,
        projection: KeepScales,
        enabled: |player| dtnext_rules::trading::fixed_orders_enabled(player),
        activate: |player, package, ts| {
            dtnext_rules::trading::enable_fixed_orders(player, ts)?;
            dtnext_rules::trading::prepare_fixed_orders(player, package, ts)?;
            Ok(())
        },
    },
    step!(BUILDING_ELAPSED_DORM_LOCK, AfterAdvance, RefreshScales, dtnext_rules::mood::dorm_lock_enabled => dtnext_rules::mood::enable_dorm_lock),
    step!(BUILDING_ELAPSED_TRADE_INIT, AfterAdvance, RefreshScales, dtnext_rules::trading::trade_init_enabled => dtnext_rules::trading::enable_trade_init),
    step!(BUILDING_ELAPSED_TRAIN_ASSIST, AfterAdvance, RefreshScales, dtnext_rules::specialization::training_assist_enabled => dtnext_rules::specialization::enable_training_assist),
    Milestone {
        version: BUILDING_ELAPSED_TRAIN_WISDOM,
        phase: AfterAdvance,
        projection: RefreshScales,
        enabled: |player| dtnext_rules::specialization::training_wisdom_enabled(player),
        activate: |player, package, ts| {
            dtnext_rules::specialization::enable_training_wisdom(player, package, ts)?;
            Ok(())
        },
    },
    step!(BUILDING_ELAPSED_CONTROL_EXPANSION, AfterAdvance, RefreshScales, dtnext_rules::mood::control_expansion_enabled => dtnext_rules::mood::enable_control_expansion),
    step!(BUILDING_ELAPSED_CONTROL_FACTION_MOOD, AfterAdvance, RefreshScales, dtnext_rules::mood::control_faction_mood_enabled => dtnext_rules::mood::enable_control_faction_mood),
    step!(BUILDING_ELAPSED_CLUE_IDLE, AfterAdvance, KeepScales, dtnext_rules::clue::elapsed_idle_enabled => dtnext_rules::clue::enable_elapsed_idle),
    step!(BUILDING_ELAPSED_HIRE_IDLE_MOOD, AfterAdvance, RefreshScales, dtnext_rules::accrue::hire_idle_mood_enabled => dtnext_rules::accrue::enable_hire_idle_mood),
    step!(BUILDING_ELAPSED_CONTROL_TRADE_THRESHOLD, AfterAdvance, RefreshScales, dtnext_rules::mood::control_trade_threshold_enabled => dtnext_rules::mood::enable_control_trade_threshold),
    step!(BUILDING_ELAPSED_LOCAL_DORM_POINTS, AfterAdvance, RefreshScales, dtnext_rules::resource_points::local_dorm_points_enabled => dtnext_rules::resource_points::enable_local_dorm_points),
    step!(BUILDING_ELAPSED_CLUE_TENDENCY, AfterAdvance, RefreshScales, dtnext_rules::clue::tendency_enabled => dtnext_rules::clue::enable_tendency),
    step!(BUILDING_ELAPSED_RECYCLE_COMPLETION, AfterAdvance, RefreshScales, dtnext_rules::recycle::completion_fix_enabled => dtnext_rules::recycle::enable_completion_fix),
    step!(BUILDING_ELAPSED_DORM_SKILL_SCOPES, AfterAdvance, RefreshScales, dtnext_rules::mood::dorm_skill_scope_fix_enabled => dtnext_rules::mood::enable_dorm_skill_scope_fix),
    step!(BUILDING_ELAPSED_PRECISE_AP, AfterAdvance, RefreshScales, dtnext_rules::mood::building_ap_fix_enabled => dtnext_rules::mood::enable_building_ap_fix),
    step!(BUILDING_ELAPSED_TIMED_AUTO_PRESET, AfterAdvance, KeepScales, dtnext_rules::room::timed_auto_preset_enabled => dtnext_rules::room::enable_timed_auto_preset),
    step!(BUILDING_ELAPSED_DORM_ENTRY_ORDER, AfterAdvance, KeepScales, dtnext_rules::room::dorm_entry_order_enabled => dtnext_rules::room::enable_dorm_entry_order),
    step!(BUILDING_ELAPSED_WORKSHOP_AP_COST, AfterAdvance, RefreshScales, dtnext_rules::workshop_synth::fixed_workshop_ap_cost_enabled => dtnext_rules::workshop_synth::enable_fixed_workshop_ap_cost),
    step!(BUILDING_ELAPSED_WORKSHOP_FORMULA_WIRE, AfterAdvance, RefreshScales, dtnext_rules::workshop::formula_wire_enabled => dtnext_rules::workshop::enable_formula_wire),
    step!(BUILDING_ELAPSED_DORM_MEASURE_SCOPE, AfterAdvance, RefreshScales, dtnext_rules::mood::dorm_measure_scope_enabled => dtnext_rules::mood::enable_dorm_measure_scope),
    step!(BUILDING_ELAPSED_TRADE_LONG_MOOD, AfterAdvance, RefreshScales, dtnext_rules::trading::long_order_mood_enabled => dtnext_rules::trading::enable_long_order_mood),
    step!(BUILDING_ELAPSED_TRADE_PARTNER_PRESENCE, AfterAdvance, RefreshScales, dtnext_rules::room_speed::trade_partner_presence_enabled => dtnext_rules::room_speed::enable_trade_partner_presence),
    Milestone {
        version: BUILDING_ELAPSED_MANUFACTURE_PARTNER_PRESENCE,
        phase: AfterAdvance,
        projection: RefreshScales,
        enabled: manufacture_partner_presence_enabled,
        activate: |player, _, ts| {
            dtnext_rules::ext::ext_set_i64(
                player,
                &["building", "manufacturePartnerPresence"],
                ts,
            )?;
            Ok(())
        },
    },
    step!(BUILDING_ELAPSED_DORM_SELF_COUNT, AfterAdvance, RefreshScales, dtnext_rules::mood::dorm_self_count_fix_enabled => dtnext_rules::mood::enable_dorm_self_count_fix),
    step!(BUILDING_ELAPSED_WORKSHOP_DORM_THRESHOLD, AfterAdvance, KeepScales, dtnext_rules::workshop_synth::workshop_dorm_threshold_fix_enabled => dtnext_rules::workshop_synth::enable_workshop_dorm_threshold_fix),
    step!(BUILDING_ELAPSED_RECYCLE_MOOD_COST, AfterAdvance, RefreshScales, dtnext_rules::recycle::mood_cost_projection_enabled => dtnext_rules::recycle::enable_mood_cost_projection),
    step!(BUILDING_ELAPSED_TRADE_GOLD_LINE_GLOBAL, AfterAdvance, RefreshScales, dtnext_rules::room_speed::trade_gold_line_global_enabled => dtnext_rules::room_speed::enable_trade_gold_line_global),
    step!(BUILDING_ELAPSED_MULTI_RESOURCE_SPEED, AfterAdvance, RefreshScales, dtnext_rules::room_speed::multi_resource_speed_enabled => dtnext_rules::room_speed::enable_multi_resource_speed),
    step!(BUILDING_ELAPSED_MANUFACTURE_TRADE_GOLD_SCOPE, AfterAdvance, RefreshScales, dtnext_rules::room_speed::manufacture_trade_gold_scope_enabled => dtnext_rules::room_speed::enable_manufacture_trade_gold_scope),
    step!(BUILDING_ELAPSED_MANUFACTURE_FORMULA_SPEED_SCOPE, AfterAdvance, RefreshScales, dtnext_rules::room_speed::manufacture_formula_speed_scope_enabled => dtnext_rules::room_speed::enable_manufacture_formula_speed_scope),
    step!(BUILDING_ELAPSED_MANUFACTURE_SELF_COST_SCOPE, AfterAdvance, RefreshScales, dtnext_rules::mood::manufacture_self_cost_elimination_fix_enabled => dtnext_rules::mood::enable_manufacture_self_cost_elimination_fix),
    step!(BUILDING_ELAPSED_FACILITY_LEVEL_SCOPE, AfterAdvance, RefreshScales, dtnext_rules::resource_points::facility_level_scope_enabled => dtnext_rules::resource_points::enable_facility_level_scope),
    step!(BUILDING_ELAPSED_CONTROL_TRAINING_SCOPE, AfterAdvance, RefreshScales, dtnext_rules::mood::control_training_scope_enabled => dtnext_rules::mood::enable_control_training_scope),
    step!(BUILDING_ELAPSED_CLUE_TENDENCY_SCOPE, AfterAdvance, RefreshScales, dtnext_rules::clue::tendency_scope_enabled => dtnext_rules::clue::enable_tendency_scope),
    step!(BUILDING_ELAPSED_TRADE_ORDER_RARITY, AfterAdvance, KeepScales, dtnext_rules::trading::order_rarity_enabled => dtnext_rules::trading::enable_order_rarity),
    step!(BUILDING_ELAPSED_CONTROL_FACTION_ROSTER, AfterAdvance, RefreshScales, dtnext_rules::mood::control_faction_roster_enabled => dtnext_rules::mood::enable_control_faction_roster),
    Milestone {
        version: BUILDING_ELAPSED_SKILL_DATA_FIXES,
        phase: AfterAdvance,
        projection: RefreshScales,
        enabled: dtnext_rules::building_skills::skill_data_fixes_enabled,
        activate: |player, package, ts| {
            dtnext_rules::manufacture::backfill_warehouse_capacity(player, package)?;
            dtnext_rules::building_skills::enable_skill_data_fixes(player, ts)?;
            Ok(())
        },
    },
    Milestone {
        version: BUILDING_ELAPSED_CONSTRUCTION_WAREHOUSE,
        phase: AfterAdvance,
        projection: KeepScales,
        enabled: dtnext_rules::manufacture::construction_warehouse_enabled,
        activate: |player, package, ts| {
            dtnext_rules::manufacture::enable_construction_warehouse(player, package, ts)?;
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
