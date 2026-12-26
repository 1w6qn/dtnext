use dtnext_rules_core::some_or;
use std::collections::HashMap;
use std::sync::Arc;

use anyhow::Result;
use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::{next_daily_boundary, BuildingConstants, ClueConstants, ManufactFormula, TradingConstants};
use crate::manufacture::path as slot_field;
use crate::trading::{tr_next_path, tr_path};

mod activation {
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
    const BUILDING_ELAPSED_TRADE_ORDER_DURATION_SCOPE: u8 = 38;
    pub const BUILDING_ELAPSED_CONTROL_STATIC_SKILL_SCOPE: u8 = 39;
    const BUILDING_ELAPSED_FAVOR_BUBBLES: u8 = 40;
    const BUILDING_ELAPSED_WORKSHOP_FORMULA_WIRE: u8 = 41;
    pub const BUILDING_ELAPSED_CONTROL_FACTION_ROSTER: u8 = 42;
    pub const BUILDING_ELAPSED_SKILL_DATA_FIXES: u8 = 43;
    const BUILDING_ELAPSED_CONSTRUCTION_WAREHOUSE: u8 = 44;
    const BUILDING_ELAPSED_HIRE_TIRED_WORK: u8 = 45;
    const BUILDING_ELAPSED_MANUFACTURE_STAFFING: u8 = 46;
    const BUILDING_ELAPSED_PRODUCTION_IDLE: u8 = 47;

    pub const CURRENT_VERSION: u8 = BUILDING_ELAPSED_PRODUCTION_IDLE;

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
    const MILESTONES: &[Milestone; 48] = &[
        step!(0, BeforeAdvance, RefreshAtSameTime, crate::recycle::enabled => crate::recycle::enable),
        step!(BUILDING_ELAPSED_CLUE_GUARANTEE, BeforeAdvance, KeepScales, crate::clue::guarantee_enabled => crate::clue::enable_guarantee),
        step!(BUILDING_ELAPSED_FAVOR_BUBBLES, BeforeAdvance, KeepScales, crate::intimacy::favor_bubbles_enabled => crate::intimacy::enable_favor_bubbles),
        step!(BUILDING_ELAPSED_ACTIVITY_ROOM_EXCLUSION, AfterAdvance, RefreshScales, crate::building_skills::ACTIVITY_ROOM_EXCLUSION),
        step!(BUILDING_ELAPSED_TRADE_ORDER_DURATION_SCOPE, AfterAdvance, RefreshScales, crate::trading::TRADE_ORDER_DURATION_SCOPE),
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
        step!(BUILDING_ELAPSED_WORKSHOP_AP_COST, AfterAdvance, RefreshScales, crate::workshop_synth::fixed_workshop_ap_cost_enabled => crate::workshop_synth::enable_fixed_workshop_ap_cost),
        step!(BUILDING_ELAPSED_WORKSHOP_FORMULA_WIRE, AfterAdvance, RefreshScales, crate::workshop::FORMULA_WIRE),
        step!(BUILDING_ELAPSED_DORM_MEASURE_SCOPE, AfterAdvance, RefreshScales, crate::mood::DORM_MEASURE_SCOPE),
        step!(BUILDING_ELAPSED_TRADE_LONG_MOOD, AfterAdvance, RefreshScales, crate::trading::LONG_ORDER_MOOD),
        step!(BUILDING_ELAPSED_TRADE_PARTNER_PRESENCE, AfterAdvance, RefreshScales, crate::room_speed::TRADE_PARTNER_PRESENCE),
        step!(BUILDING_ELAPSED_MANUFACTURE_PARTNER_PRESENCE, AfterAdvance, RefreshScales, crate::room_speed::MANUFACTURE_PARTNER_PRESENCE),
        step!(BUILDING_ELAPSED_DORM_SELF_COUNT, AfterAdvance, RefreshScales, crate::mood::DORM_SELF_COUNT_FIX),
        step!(BUILDING_ELAPSED_WORKSHOP_DORM_THRESHOLD, AfterAdvance, KeepScales, crate::workshop_synth::workshop_dorm_threshold_fix_enabled => crate::workshop_synth::enable_workshop_dorm_threshold_fix),
        step!(BUILDING_ELAPSED_RECYCLE_MOOD_COST, AfterAdvance, RefreshScales, crate::recycle::mood_cost_projection_enabled => crate::recycle::enable_mood_cost_projection),
        step!(BUILDING_ELAPSED_TRADE_GOLD_LINE_GLOBAL, AfterAdvance, RefreshScales, crate::room_speed::trade_gold_line_global_enabled => crate::room_speed::enable_trade_gold_line_global),
        step!(BUILDING_ELAPSED_MULTI_RESOURCE_SPEED, AfterAdvance, RefreshScales, crate::room_speed::multi_resource_speed_enabled => crate::room_speed::enable_multi_resource_speed),
        step!(BUILDING_ELAPSED_MANUFACTURE_TRADE_GOLD_SCOPE, AfterAdvance, RefreshScales, crate::room_speed::manufacture_trade_gold_scope_enabled => crate::room_speed::enable_manufacture_trade_gold_scope),
        step!(BUILDING_ELAPSED_MANUFACTURE_FORMULA_SPEED_SCOPE, AfterAdvance, RefreshScales, crate::room_speed::manufacture_formula_speed_scope_enabled => crate::room_speed::enable_manufacture_formula_speed_scope),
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
            enabled: |player| crate::building_skills::SKILL_DATA_FIXES.enabled(player),
            activate: |player, package, ts| {
                crate::manufacture::backfill_warehouse_capacity(player, package)?;
                crate::building_skills::SKILL_DATA_FIXES.activate(player, ts)?;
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
        step!(BUILDING_ELAPSED_MANUFACTURE_STAFFING, AfterAdvance, RefreshScales, crate::manufacture::staffing_timeline_enabled => crate::manufacture::enable_staffing_timeline),
        step!(BUILDING_ELAPSED_PRODUCTION_IDLE, BeforeAdvance, RefreshScales, crate::trading::PRODUCTION_IDLE),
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
}

pub use activation::{ActivationFlag, CURRENT_VERSION, BUILDING_ELAPSED_CONTROL_STATIC_SKILL_SCOPE, BUILDING_ELAPSED_CONTROL_FACTION_ROSTER, BUILDING_ELAPSED_SKILL_DATA_FIXES};

const NO_COUNTDOWN: i64 = -1;
const FALLBACK_REFRESH_SECONDS: i64 = 600;
const MAX_REFRESH_SECONDS: i64 = 7 * 24 * 3600;

#[derive(Default)]
pub struct ProductionTables {
    pub formulas: HashMap<String, ManufactFormula>,
    pub constants: Option<BuildingConstants>,
    pub trading: Option<TradingConstants>,
    pub input_capacity: Option<i64>,
    pub reduce_time_unit: Option<i64>,
}

impl ProductionTables {
    pub fn load(package: &Package) -> Arc<Self> {
        package.cached_projection(|| Self {
            formulas: crate::manufacture::load_manufact_formulas(package),
            constants: crate::accrue::load_building_constants(package),
            trading: crate::trading::load_trading_constants(package),
            input_capacity: crate::manufacture::manufact_input_capacity(package),
            reduce_time_unit: crate::manufacture::manufact_reduce_time_unit(package),
        })
    }

    pub fn tick<'a>(
        &'a self,
        package: Option<&'a Package>,
        clue: Option<&'a ClueConstants>,
    ) -> BuildingTickResources<'a> {
        BuildingTickResources {
            formulas: &self.formulas,
            constants: self.constants.as_ref(),
            trading: self.trading.as_ref(),
            clue,
            package,
        }
    }
}

#[derive(Clone, Copy)]
pub struct BuildingTickResources<'a> {
    pub formulas: &'a HashMap<String, ManufactFormula>,
    pub constants: Option<&'a BuildingConstants>,
    pub trading: Option<&'a TradingConstants>,
    pub clue: Option<&'a ClueConstants>,
    pub package: Option<&'a Package>,
}

pub fn tick_elapsed(
    player: &mut PlayerState,
    resources: BuildingTickResources<'_>,
    ts: i64,
    version: u8,
) -> Result<bool> {
    let BuildingTickResources {
        formulas,
        constants,
        trading,
        clue,
        package,
    } = resources;
    if !player.contains(&["building"]) {
        return Ok(false);
    }
    let clock = crate::accrue::building_clock(player);
    let activation = activation::ActivationPlan::collect(player, package, version);
    if activation.is_empty() && clock.is_some_and(|last| last >= ts) {
        return Ok(false);
    }
    let ts = ts.max(clock.unwrap_or(ts));
    activation.before_advance(player, ts)?;
    let favor_before = crate::building_report::assist_report_favor_snapshot(player);
    player.mark_partition_whole("building");
    crate::accrue::advance_building(
        player, package, constants, formulas, trading, clue, ts,
    )?;
    activation.after_advance(player, ts)?;
    if activation.refresh_scales(clock == Some(ts)) {
        crate::recompute_char_scales_at(player, package, ts)?;
    }
    let favor_after = crate::building_report::assist_report_favor_snapshot(player);
    crate::building_report::assist_report_record_favor(player, ts, &favor_before, &favor_after)?;
    refresh_events(player, formulas, trading, ts, package)?;
    Ok(true)
}

/// Run the same timeline as a natural sync, without leaving a future cursor or client event.
pub fn fast_forward(
    state: &mut PlayerState,
    resources: BuildingTickResources<'_>,
    now: i64,
    seconds: i64,
) -> Result<()> {
    let package = resources.package.ok_or_else(|| anyhow::anyhow!("基建快进需要内容包"))?;
    tick_elapsed(state, resources, now, CURRENT_VERSION)?;
    crate::accrue::fast_forward_work(
        state, package, resources.constants, resources.formulas, resources.trading, resources.clue,
        now, seconds,
    )?;
    refresh_events(state, resources.formulas, resources.trading, now, Some(package))
}

pub fn refresh_events(
    player: &mut PlayerState,
    formulas: &HashMap<String, ManufactFormula>,
    trading: Option<&TradingConstants>,
    ts: i64,
    package: Option<&Package>,
) -> Result<()> {
    let room_types = some_or!(player.object_keys(&["building", "rooms"]), return Ok(()));
    let mut updates = Vec::new();
    let mut target = next_daily_boundary(ts);
    for rtype in room_types {
        for slot in player.object_keys(&["building", "rooms", &rtype]).unwrap_or_default() {
            let path = ["building", "rooms", &rtype, &slot, "completeWorkTime"];
            let projected = match rtype.as_str() {
                "RECYCLE" if crate::recycle::enabled(player) => {
                    if let Some(next) = player.get_i64(&path).filter(|next| *next > ts) {
                        target = target.min(next);
                    }
                    continue;
                }
                "MANUFACTURE" => tick_manufacture(player, formulas, &slot, ts)?.map(|(next, _)| next),
                "TRADING" if player.get_i64(&tr_path(&slot, "state")) == Some(1) => {
                    let Some(trading) = trading else { continue };
                    let level = player.get_i64(&["building", "roomSlots", &slot, "level"]).unwrap_or(1);
                    let limit = player.get_i64(&tr_path(&slot, "stockLimit"))
                        .unwrap_or_else(|| trading.order_limit(level)).max(1);
                    let full = player.array_len(&tr_path(&slot, "stock")).is_some_and(|len| len as i64 >= limit);
                    if player.get_i64(&tr_next_path(&slot, "maxPoint")).is_some_and(|max| max > 0) {
                        let speed = 1.0 + player.get_f64(&["building", "rooms", "TRADING", &slot, "buff", "speed"])
                            .unwrap_or_default();
                        let speed = crate::trading::current_order_rate(player, &slot, speed - 1.0);
                        player.set_f64(&tr_next_path(&slot, "speed"), speed)?;
                    }
                    // 满单只停倒计时，腾出空位后仍从原有订单进度继续。
                    Some(if full { NO_COUNTDOWN } else { refreshed_cwt(player, &rtype, &slot, ts) })
                }
                _ => None,
            };
            let current = player.get_i64(&path);
            let next = match (projected, current) {
                (Some(next), _) => next,
                (None, None | Some(NO_COUNTDOWN)) => continue,
                (None, Some(old)) if old > ts => old,
                _ => refreshed_cwt(player, &rtype, &slot, ts),
            };
            if next > ts {
                target = target.min(next);
            }
            if current != Some(next) {
                updates.push((rtype.clone(), slot, next));
            }
        }
    }
    for (room, slot, value) in updates {
        player.set_i64(&["building", "rooms", &room, &slot, "completeWorkTime"], value)?;
    }

    if let Some(next) = crate::accrue::next_skill_boundary(player, ts, package)? {
        target = target.min(next);
    }
    if crate::clue::ELAPSED_IDLE.enabled(player) {
        if let Some(package) = package {
            let constants = crate::clue::load_clue_constants(package)?;
            if let Some(next) =
                crate::clue::next_clue_completion(player, package, &constants, ts)?
            {
                target = target.min(next);
            }
        }
    }
    if player.get_i64(&["event", "building"]) != Some(target) {
        player.set_i64(&["event", "building"], target)?;
    }

    Ok(())
}

/// 倒计时未变也要计入下一事件，只有 None 才回退到通用前移。
pub fn tick_manufacture(
    player: &mut PlayerState,
    formulas: &HashMap<String, ManufactFormula>,
    slot_id: &str,
    ts: i64,
) -> Result<Option<(i64, bool)>> {
    let staffing_changed = crate::manufacture::refresh_staffing_state(player, slot_id, ts)?;
    if crate::manufacture::paused_for_staffing(player, slot_id) {
        return Ok(Some((NO_COUNTDOWN, staffing_changed)));
    }
    if player.get_i64(&slot_field(slot_id, "state")).unwrap_or(0) != 1 {
        return Ok(None);
    }
    let formula = some_or!(crate::manufacture::formula_for(player, formulas, slot_id)?, return Ok(None));
    let last_update = player.get_i64(&slot_field(slot_id, "lastUpdateTime"));
    let accrual = crate::manufacture::accrue_manufacture_with(player, &formula, slot_id, ts)?;
    let changed = last_update != player.get_i64(&slot_field(slot_id, "lastUpdateTime"));
    let remain = player
        .get_i64(&slot_field(slot_id, "remainSolutionCnt"))
        .unwrap_or(accrual.remain_solution_cnt);
    let has_space =
        crate::manufacture::warehouse_available(player, &formula, slot_id, ts) != Some(0);
    let next = if remain > 0 && has_space {
        let process_point = player
            .get_f64(&slot_field(slot_id, "processPoint"))
            .unwrap_or(accrual.process_point);
        let speed = crate::manufacture::production_speed(player, slot_id).max(f64::EPSILON);
        let points = formula.cost_point as f64;
        let left = crate::room_speed::stable_points(points - process_point, points).max(0.0);
        let seconds = crate::room_speed::work_ratio(left, speed).ceil().max(1.0) as i64;
        ts.saturating_add(seconds.clamp(1, MAX_REFRESH_SECONDS))
    } else {
        NO_COUNTDOWN
    };
    Ok(Some((next, changed || staffing_changed)))
}

fn refreshed_cwt(player: &mut PlayerState, rtype: &str, slot_id: &str, ts: i64) -> i64 {
    match rtype {
        "MANUFACTURE" => {
            let remain = player
                .get_i64(&["building", "rooms", rtype, slot_id, "remainSolutionCnt"])
                .unwrap_or(0);
            if remain <= 0 {
                return NO_COUNTDOWN;
            }
            let remaining = player
                .get_i64(&["building", "rooms", rtype, slot_id, "completeWorkTime"])
                .zip(player.get_i64(&["building", "rooms", rtype, slot_id, "lastUpdateTime"]))
                .map(|(cwt, last)| cwt - last)
                .filter(|remaining| *remaining > 0)
                .unwrap_or(FALLBACK_REFRESH_SECONDS);
            ts.saturating_add(remaining.clamp(1, MAX_REFRESH_SECONDS))
        }
        "TRADING" => {
            if let Some(next) = player.get(&["building", "rooms", rtype, slot_id, "next"]) {
                // 贸易站 processPoint 为剩余工作量，可含小数。
                if let (Some(_), Some(point)) = (next["maxPoint"].as_i64(), next["processPoint"].as_f64()) {
                    let speed = next["speed"].as_f64().filter(|speed| *speed > 0.0).unwrap_or(1.0);
                    let seconds = crate::room_speed::work_ratio(point.max(0.0), speed).ceil() as i64;
                    return ts.saturating_add(seconds.clamp(1, MAX_REFRESH_SECONDS));
                }
            }
            ts.saturating_add(FALLBACK_REFRESH_SECONDS)
        }
        // 会客室/招募：推进到下一个 04:00/16:00 重置边界（官方为分钟级事件，私服无精确阈值）。
        "MEETING" | "HIRE" => next_daily_boundary(ts),
        _ => ts.saturating_add(FALLBACK_REFRESH_SECONDS),
    }
}
