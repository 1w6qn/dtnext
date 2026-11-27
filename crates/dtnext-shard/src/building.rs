//! 基建时间线 tick（M2 /building/sync）。
//!
//! 维护客户端用来调度下一次 sync 的"未来时刻"字段：
//! - MANUFACTURE：先累计生产（processPoint/outputSolutionCnt，见 dtnext_rules::manufacture），
//!   再按剩余计划与有效速度重算 completeWorkTime；
//! - TRADING：满单时暂停倒计时，有空位后按当前进度恢复；
//! - MEETING/HIRE：过去/缺失的 completeWorkTime 推进到未来；
//! - event.building 指向下一个最近事件（min(04:00/16:00 重置边界, 最小未来 completeWorkTime)）。
//!
//! 配方表缺失时 MANUFACTURE 退回"剩余时间保持不变"的旧行为（生产暂停但界面倒计时正常）。
//! 本切片**不**结算产物（客户端调用结算端点时才入包）。

use std::collections::HashMap;

use anyhow::Result;
use dtnext_data::Package;
use dtnext_rules::{
    accrue_manufacture, next_daily_boundary,
    BuildingConstants, CharNameIndex, ClueConstants, ItemCatalog, ManufactFormula,
    SynthesisOutcome, TradingConstants, WorkshopFormula, WorkshopRng,
};
use dtnext_state::PlayerState;

/// 缺少可推导进度时的兜底前移秒数。
const FALLBACK_REFRESH_SECONDS: i64 = 600;
/// 单次 tick 允许的最大前移（防止损坏存档里的荒谬值）。
const MAX_REFRESH_SECONDS: i64 = 7 * 24 * 3600;

pub(super) struct BuildingTickResources<'a> {
    pub(super) formulas: &'a HashMap<String, ManufactFormula>,
    pub(super) constants: &'a BuildingConstants,
    pub(super) trading: &'a TradingConstants,
    pub(super) clue: &'a ClueConstants,
    pub(super) package: Option<&'a Package>,
}

/// 实时和 WAL 共享随机计划、产出和任务事件；旧记录不额外推进基建时钟。
#[allow(clippy::too_many_arguments)]
pub(super) fn apply_workshop(
    state: &mut PlayerState,
    formulas: &HashMap<String, WorkshopFormula>,
    bonus: &HashMap<String, Vec<String>>,
    items: &ItemCatalog,
    names: &CharNameIndex,
    package: &Package,
    now: i64,
    formula_id: &str,
    times: i64,
    rng: &mut impl WorkshopRng,
    version: i64,
) -> Result<SynthesisOutcome, dtnext_rules::RuleError> {
    let event_time = now;
    let clock = if version >= 2 {
        dtnext_rules::accrue::building_clock(state)
    } else {
        None
    };
    let now = now.max(clock.unwrap_or(now));
    if clock.is_some() {
        dtnext_rules::accrue::accrue_building_outputs_to(state, Some(package), now)?;
    }
    let Some(plan) = dtnext_rules::plan_workshop_synthesis(
        state,
        formulas,
        bonus,
        items,
        names,
        package,
        formula_id,
        times,
        rng,
        version,
    )? else {
        return Ok(SynthesisOutcome::default());
    };
    let outcome = dtnext_rules::apply_workshop_synthesis(state, package, event_time, &plan)?;
    if version >= 4 {
        dtnext_rules::workshop_synth::enable_fixed_workshop_charge(state, now)?;
        dtnext_rules::workshop::apply_workshop_projection(state, package)?;
    }
    let produced = plan.item_count.saturating_mul(plan.applied);
    if produced > 0 {
        let _ = dtnext_rules::mission_on_workshop_synthesis(state, package, &plan.item_id, produced);
    }
    if !plan.bonus.is_empty() {
        let _ = dtnext_rules::mission_on_workshop_ex_bonus(state, package);
    }
    if plan.applied > 0 {
        dtnext_rules::medal_progress::settle_event_counter_medals(
            state, package, now, "BuildingWorkshopSynthesisGroupByID",
        )?;
        if clock.is_some() {
            dtnext_rules::recompute_char_scales_at(state, Some(package), now)?;
        }
    }
    Ok(outcome)
}

pub(super) fn tick_elapsed(
    player: &mut PlayerState,
    resources: BuildingTickResources<'_>,
    ts: i64,
    enable_recycle: bool,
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
    let clock = dtnext_rules::accrue::building_clock(player);
    let activate_recycle =
        enable_recycle && package.is_some() && !dtnext_rules::recycle::enabled(player);
    let activate_clue = version >= crate::persist::BUILDING_ELAPSED_CLUE_GUARANTEE
        && package.is_some()
        && !dtnext_rules::clue::guarantee_enabled(player);
    let activate_warehouse = version >= crate::persist::BUILDING_ELAPSED_WAREHOUSE
        && package.is_some()
        && !dtnext_rules::manufacture::warehouse_enabled(player);
    let activate_trade = version >= crate::persist::BUILDING_ELAPSED_FIXED_ORDERS
        && package.is_some()
        && !dtnext_rules::trading::fixed_orders_enabled(player);
    let activate_dorm = version >= crate::persist::BUILDING_ELAPSED_DORM_LOCK
        && package.is_some()
        && !dtnext_rules::mood::dorm_lock_enabled(player);
    let activate_trade_init = version >= crate::persist::BUILDING_ELAPSED_TRADE_INIT
        && package.is_some()
        && !dtnext_rules::trading::trade_init_enabled(player);
    let activate_training = version >= crate::persist::BUILDING_ELAPSED_TRAIN_ASSIST
        && package.is_some()
        && !dtnext_rules::specialization::training_assist_enabled(player);
    let activate_wisdom = version >= crate::persist::BUILDING_ELAPSED_TRAIN_WISDOM
        && package.is_some()
        && !dtnext_rules::specialization::training_wisdom_enabled(player);
    let activate_control_expansion = version >= crate::persist::BUILDING_ELAPSED_CONTROL_EXPANSION
        && package.is_some()
        && !dtnext_rules::mood::control_expansion_enabled(player);
    let activate_control_faction = version >= crate::persist::BUILDING_ELAPSED_CONTROL_FACTION_MOOD
        && package.is_some()
        && !dtnext_rules::mood::control_faction_mood_enabled(player);
    let activate_clue_idle = version >= crate::persist::BUILDING_ELAPSED_CLUE_IDLE
        && package.is_some()
        && !dtnext_rules::clue::elapsed_idle_enabled(player);
    let activate_hire_idle = version >= crate::persist::BUILDING_ELAPSED_HIRE_IDLE_MOOD
        && package.is_some()
        && !dtnext_rules::accrue::hire_idle_mood_enabled(player);
    let activate_trade_threshold = version >= crate::persist::BUILDING_ELAPSED_CONTROL_TRADE_THRESHOLD
        && package.is_some()
        && !dtnext_rules::mood::control_trade_threshold_enabled(player);
    let activate_dorm_points = version >= crate::persist::BUILDING_ELAPSED_LOCAL_DORM_POINTS
        && package.is_some()
        && !dtnext_rules::resource_points::local_dorm_points_enabled(player);
    let activate_tendency = version >= crate::persist::BUILDING_ELAPSED_CLUE_TENDENCY
        && package.is_some()
        && !dtnext_rules::clue::tendency_enabled(player);
    let activate_recycle_completion = version >= crate::persist::BUILDING_ELAPSED_RECYCLE_COMPLETION
        && package.is_some()
        && !dtnext_rules::recycle::completion_fix_enabled(player);
    let activate_dorm_skill_scopes = version >= crate::persist::BUILDING_ELAPSED_DORM_SKILL_SCOPES
        && package.is_some()
        && !dtnext_rules::mood::dorm_skill_scope_fix_enabled(player);
    let activate_precise_ap = version >= crate::persist::BUILDING_ELAPSED_PRECISE_AP
        && package.is_some()
        && !dtnext_rules::mood::building_ap_fix_enabled(player);
    let activate_timed_auto_preset = version >= crate::persist::BUILDING_ELAPSED_TIMED_AUTO_PRESET
        && package.is_some()
        && !dtnext_rules::room::timed_auto_preset_enabled(player);
    let activate_dorm_entry_order = version >= crate::persist::BUILDING_ELAPSED_DORM_ENTRY_ORDER
        && package.is_some()
        && !dtnext_rules::room::dorm_entry_order_enabled(player);
    let activate_workshop_ap_cost = version >= crate::persist::BUILDING_ELAPSED_WORKSHOP_AP_COST
        && package.is_some()
        && !dtnext_rules::workshop_synth::fixed_workshop_ap_cost_enabled(player);
    let activate_dorm_measure_scope = version >= crate::persist::BUILDING_ELAPSED_DORM_MEASURE_SCOPE
        && package.is_some()
        && !dtnext_rules::mood::dorm_measure_scope_enabled(player);
    let activate_trade_long_mood = version >= crate::persist::BUILDING_ELAPSED_TRADE_LONG_MOOD
        && package.is_some()
        && !dtnext_rules::trading::long_order_mood_enabled(player);
    let activate_trade_partner_presence = version >= crate::persist::BUILDING_ELAPSED_TRADE_PARTNER_PRESENCE
        && package.is_some()
        && !dtnext_rules::room_speed::trade_partner_presence_enabled(player);
    let activate_manufacture_partner_presence =
        version >= crate::persist::BUILDING_ELAPSED_MANUFACTURE_PARTNER_PRESENCE
            && package.is_some()
            && dtnext_rules::ext::ext_get_i64(
                player,
                &["building", "manufacturePartnerPresence"],
            )
            .is_none();
    let activate_dorm_self_count = version >= crate::persist::BUILDING_ELAPSED_DORM_SELF_COUNT
        && package.is_some()
        && !dtnext_rules::mood::dorm_self_count_fix_enabled(player);
    let activate_workshop_dorm_threshold =
        version >= crate::persist::BUILDING_ELAPSED_WORKSHOP_DORM_THRESHOLD
            && package.is_some()
            && !dtnext_rules::workshop_synth::workshop_dorm_threshold_fix_enabled(player);
    let activate_recycle_mood_cost =
        version >= crate::persist::BUILDING_ELAPSED_RECYCLE_MOOD_COST
            && package.is_some()
            && !dtnext_rules::recycle::mood_cost_projection_enabled(player);
    let activate_trade_gold_line_global =
        version >= crate::persist::BUILDING_ELAPSED_TRADE_GOLD_LINE_GLOBAL
            && package.is_some()
            && !dtnext_rules::room_speed::trade_gold_line_global_enabled(player);
    let activate_multi_resource_speed =
        version >= crate::persist::BUILDING_ELAPSED_MULTI_RESOURCE_SPEED
            && package.is_some()
            && !dtnext_rules::room_speed::multi_resource_speed_enabled(player);
    let activate_manufacture_trade_gold_scope =
        version >= crate::persist::BUILDING_ELAPSED_MANUFACTURE_TRADE_GOLD_SCOPE
            && package.is_some()
            && !dtnext_rules::room_speed::manufacture_trade_gold_scope_enabled(player);
    let activate_manufacture_formula_speed_scope =
        version >= crate::persist::BUILDING_ELAPSED_MANUFACTURE_FORMULA_SPEED_SCOPE
            && package.is_some()
            && !dtnext_rules::room_speed::manufacture_formula_speed_scope_enabled(player);
    let activate_manufacture_self_cost_scope =
        version >= crate::persist::BUILDING_ELAPSED_MANUFACTURE_SELF_COST_SCOPE
            && package.is_some()
            && !dtnext_rules::mood::manufacture_self_cost_elimination_fix_enabled(player);
    let activate_facility_level_scope =
        version >= crate::persist::BUILDING_ELAPSED_FACILITY_LEVEL_SCOPE
            && package.is_some()
            && !dtnext_rules::resource_points::facility_level_scope_enabled(player);
    let activate_control_training_scope =
        version >= crate::persist::BUILDING_ELAPSED_CONTROL_TRAINING_SCOPE
            && package.is_some()
            && !dtnext_rules::mood::control_training_scope_enabled(player);
    let activate_clue_tendency_scope =
        version >= crate::persist::BUILDING_ELAPSED_CLUE_TENDENCY_SCOPE
            && package.is_some()
            && (activate_tendency || dtnext_rules::clue::tendency_enabled(player))
            && !dtnext_rules::clue::tendency_scope_enabled(player);
    let activate_trade_order_rarity = version >= crate::persist::BUILDING_ELAPSED_TRADE_ORDER_RARITY
        && package.is_some()
        && !dtnext_rules::trading::order_rarity_enabled(player);
    let activate_activity_room_exclusion =
        version >= crate::persist::BUILDING_ELAPSED_ACTIVITY_ROOM_EXCLUSION
            && package.is_some()
            && !dtnext_rules::building_skills::activity_room_exclusion_enabled(player);
    let activate_trade_order_duration_scope =
        version >= crate::persist::BUILDING_ELAPSED_TRADE_ORDER_DURATION_SCOPE
            && package.is_some()
            && !dtnext_rules::trading::order_duration_scope_enabled(player);
    let activate_control_static_skill_scope =
        version >= crate::persist::BUILDING_ELAPSED_CONTROL_STATIC_SKILL_SCOPE
            && package.is_some()
            && !dtnext_rules::mood::control_static_skill_scope_enabled(player);
    let activate_favor_bubbles = version >= crate::persist::BUILDING_ELAPSED_FAVOR_BUBBLES
        && package.is_some()
        && !dtnext_rules::intimacy::favor_bubbles_enabled(player);
    let activate_workshop_formula_wire = version >= crate::persist::BUILDING_ELAPSED_WORKSHOP_FORMULA_WIRE
        && package.is_some()
        && !dtnext_rules::workshop::formula_wire_enabled(player);
    if !activate_recycle
        && !activate_clue
        && !activate_warehouse
        && !activate_trade
        && !activate_dorm
        && !activate_trade_init
        && !activate_training
        && !activate_wisdom
        && !activate_control_expansion
        && !activate_control_faction
        && !activate_clue_idle
        && !activate_hire_idle
        && !activate_trade_threshold
        && !activate_dorm_points
        && !activate_tendency
        && !activate_recycle_completion
        && !activate_dorm_skill_scopes
        && !activate_precise_ap
        && !activate_timed_auto_preset
        && !activate_dorm_entry_order
        && !activate_workshop_ap_cost
        && !activate_dorm_measure_scope
        && !activate_trade_long_mood
        && !activate_trade_partner_presence
        && !activate_manufacture_partner_presence
        && !activate_dorm_self_count
        && !activate_workshop_dorm_threshold
        && !activate_recycle_mood_cost
        && !activate_trade_gold_line_global
        && !activate_multi_resource_speed
        && !activate_manufacture_trade_gold_scope
        && !activate_manufacture_formula_speed_scope
        && !activate_manufacture_self_cost_scope
        && !activate_facility_level_scope
        && !activate_control_training_scope
        && !activate_clue_tendency_scope
        && !activate_trade_order_rarity
        && !activate_activity_room_exclusion
        && !activate_trade_order_duration_scope
        && !activate_control_static_skill_scope
        && !activate_favor_bubbles
        && !activate_workshop_formula_wire
        && clock.is_some_and(|last| last >= ts)
    {
        return Ok(false);
    }
    let ts = ts.max(clock.unwrap_or(ts));
    if activate_recycle {
        dtnext_rules::recycle::enable(player, ts)?;
    }
    if activate_clue {
        dtnext_rules::clue::enable_guarantee(player, ts)?;
    }
    if activate_favor_bubbles {
        dtnext_rules::intimacy::enable_favor_bubbles(player, ts)?;
    }
    let favor_before = crate::building_report::assist_report_favor_snapshot(player);
    player.mark_partition_whole("building");
    dtnext_rules::accrue::advance_building(
        player, package, constants, formulas, trading, clue, ts,
    )?;
    if activate_activity_room_exclusion {
        dtnext_rules::building_skills::enable_activity_room_exclusion(player, ts)?;
    }
    if activate_trade_order_duration_scope {
        dtnext_rules::trading::enable_order_duration_scope(player, ts)?;
    }
    if activate_control_static_skill_scope {
        dtnext_rules::mood::enable_control_static_skill_scope(player, ts)?;
    }
    if activate_warehouse {
        dtnext_rules::manufacture::enable_warehouse(player, ts)?;
    }
    if let Some(package) = package.filter(|_| activate_trade) {
        dtnext_rules::trading::enable_fixed_orders(player, ts)?;
        dtnext_rules::trading::prepare_fixed_orders(player, package, ts)?;
    }
    if activate_dorm {
        dtnext_rules::mood::enable_dorm_lock(player, ts)?;
    }
    if activate_trade_init {
        dtnext_rules::trading::enable_trade_init(player, ts)?;
    }
    if activate_training {
        dtnext_rules::specialization::enable_training_assist(player, ts)?;
    }
    if let Some(package) = package.filter(|_| activate_wisdom) {
        dtnext_rules::specialization::enable_training_wisdom(player, package, ts)?;
    }
    if activate_control_expansion {
        dtnext_rules::mood::enable_control_expansion(player, ts)?;
    }
    if activate_control_faction {
        dtnext_rules::mood::enable_control_faction_mood(player, ts)?;
    }
    if activate_clue_idle {
        dtnext_rules::clue::enable_elapsed_idle(player, ts)?;
    }
    if activate_hire_idle {
        dtnext_rules::accrue::enable_hire_idle_mood(player, ts)?;
    }
    if activate_trade_threshold {
        dtnext_rules::mood::enable_control_trade_threshold(player, ts)?;
    }
    if activate_dorm_points {
        dtnext_rules::resource_points::enable_local_dorm_points(player, ts)?;
    }
    if activate_tendency {
        dtnext_rules::clue::enable_tendency(player, ts)?;
    }
    if activate_recycle_completion {
        dtnext_rules::recycle::enable_completion_fix(player, ts)?;
    }
    if activate_dorm_skill_scopes {
        dtnext_rules::mood::enable_dorm_skill_scope_fix(player, ts)?;
    }
    if activate_precise_ap {
        dtnext_rules::mood::enable_building_ap_fix(player, ts)?;
    }
    if activate_timed_auto_preset {
        dtnext_rules::room::enable_timed_auto_preset(player, ts)?;
    }
    if activate_dorm_entry_order {
        dtnext_rules::room::enable_dorm_entry_order(player, ts)?;
    }
    if activate_workshop_ap_cost {
        dtnext_rules::workshop_synth::enable_fixed_workshop_ap_cost(player, ts)?;
    }
    if activate_workshop_formula_wire {
        dtnext_rules::workshop::enable_formula_wire(player, ts)?;
    }
    if activate_dorm_measure_scope {
        dtnext_rules::mood::enable_dorm_measure_scope(player, ts)?;
    }
    if activate_trade_long_mood {
        dtnext_rules::trading::enable_long_order_mood(player, ts)?;
    }
    if activate_trade_partner_presence {
        dtnext_rules::room_speed::enable_trade_partner_presence(player, ts)?;
    }
    if activate_manufacture_partner_presence {
        dtnext_rules::ext::ext_set_i64(
            player,
            &["building", "manufacturePartnerPresence"],
            ts,
        )?;
    }
    if activate_dorm_self_count {
        dtnext_rules::mood::enable_dorm_self_count_fix(player, ts)?;
    }
    if activate_workshop_dorm_threshold {
        dtnext_rules::workshop_synth::enable_workshop_dorm_threshold_fix(player, ts)?;
    }
    if activate_recycle_mood_cost {
        dtnext_rules::recycle::enable_mood_cost_projection(player, ts)?;
    }
    if activate_trade_gold_line_global {
        dtnext_rules::room_speed::enable_trade_gold_line_global(player, ts)?;
    }
    if activate_multi_resource_speed {
        dtnext_rules::room_speed::enable_multi_resource_speed(player, ts)?;
    }
    if activate_manufacture_trade_gold_scope {
        dtnext_rules::room_speed::enable_manufacture_trade_gold_scope(player, ts)?;
    }
    if activate_manufacture_formula_speed_scope {
        dtnext_rules::room_speed::enable_manufacture_formula_speed_scope(player, ts)?;
    }
    if activate_manufacture_self_cost_scope {
        dtnext_rules::mood::enable_manufacture_self_cost_elimination_fix(player, ts)?;
    }
    if activate_facility_level_scope {
        dtnext_rules::resource_points::enable_facility_level_scope(player, ts)?;
    }
    if activate_control_training_scope {
        dtnext_rules::mood::enable_control_training_scope(player, ts)?;
    }
    if activate_clue_tendency_scope {
        dtnext_rules::clue::enable_tendency_scope(player, ts)?;
    }
    if activate_trade_order_rarity {
        dtnext_rules::trading::enable_order_rarity(player, ts)?;
    }
    if activate_dorm
        || activate_trade_init
        || activate_training
        || activate_wisdom
        || activate_control_expansion
        || activate_control_faction
        || activate_hire_idle
        || activate_trade_threshold
        || activate_dorm_points
        || activate_tendency
        || activate_recycle_completion
        || activate_dorm_skill_scopes
        || activate_precise_ap
        || activate_workshop_ap_cost
        || activate_workshop_formula_wire
        || activate_dorm_measure_scope
        || activate_trade_long_mood
        || activate_trade_partner_presence
        || activate_manufacture_partner_presence
        || activate_dorm_self_count
        || activate_recycle_mood_cost
        || activate_trade_gold_line_global
        || activate_multi_resource_speed
        || activate_manufacture_trade_gold_scope
        || activate_manufacture_formula_speed_scope
        || activate_manufacture_self_cost_scope
        || activate_facility_level_scope
        || activate_control_training_scope
        || activate_clue_tendency_scope
        || activate_activity_room_exclusion
        || activate_trade_order_duration_scope
        || activate_control_static_skill_scope
        || (activate_recycle && clock == Some(ts))
    {
        dtnext_rules::recompute_char_scales_at(player, package, ts)?;
    }
    let favor_after = crate::building_report::assist_report_favor_snapshot(player);
    crate::building_report::assist_report_record_favor(player, ts, &favor_before, &favor_after);
    refresh_events(player, formulas, trading, ts, true, package)?;
    Ok(true)
}

pub(super) fn refresh_events(
    player: &mut PlayerState,
    formulas: &HashMap<String, ManufactFormula>,
    trading: &TradingConstants,
    ts: i64,
    elapsed: bool,
    package: Option<&Package>,
) -> Result<bool> {
    let mut changed = false;
    // 只遍历键，再按标量叶子逐个读房间字段：不克隆 building.rooms（真实存档 32 KB，
    // 每次 tick 克隆一次约占 0.3-0.5 ms）。
    let Some(room_types) = player.object_keys(&["building", "rooms"]) else {
        return Ok(changed);
    };
    let mut updates: Vec<(Vec<String>, i64)> = Vec::new();
    let mut future_cwts: Vec<i64> = Vec::new();
    for rtype in room_types {
        let Some(slot_keys) = player.object_keys(&["building", "rooms", rtype.as_str()]) else {
            continue;
        };
        for slot_id in slot_keys {
            if rtype == "RECYCLE" && elapsed && dtnext_rules::recycle::enabled(player) {
                if let Some(next) = player
                    .get_i64(&["building", "rooms", "RECYCLE", &slot_id, "completeWorkTime"])
                    .filter(|next| *next > ts)
                {
                    future_cwts.push(next);
                }
                continue;
            }
            if rtype == "MANUFACTURE" {
                if let Some((next, did_change)) = tick_manufacture(player, formulas, &slot_id, ts)?
                {
                    changed |= did_change;
                    if player.get_i64(&slot_field(&slot_id, "completeWorkTime")) != Some(next) {
                        updates.push((cwt_path(&rtype, &slot_id), next));
                    }
                    if next > ts {
                        future_cwts.push(next);
                    }
                    continue;
                }
            }
            if rtype == "TRADING"
                && player.get_i64(&["building", "rooms", "TRADING", &slot_id, "state"]) == Some(1)
            {
                let level = player
                    .get_i64(&["building", "roomSlots", &slot_id, "level"])
                    .unwrap_or(1);
                let limit = player
                    .get_i64(&["building", "rooms", "TRADING", &slot_id, "stockLimit"])
                    .unwrap_or_else(|| trading.order_limit(level))
                    .max(1);
                let full = player
                    .array_len(&["building", "rooms", "TRADING", &slot_id, "stock"])
                    .is_some_and(|len| len as i64 >= limit);
                // 满单时没有可交付的新生产事件；保留订单/进度，只停倒计时。
                // 每次都按当前库存重算，交付腾出空位后可从 -1 恢复。
                let timeline_exists = player
                    .get_i64(&["building", "rooms", "TRADING", &slot_id, "next", "maxPoint"])
                    .is_some_and(|max| max > 0);
                if elapsed && timeline_exists {
                    let speed = 1.0
                        + player
                            .get_f64(&["building", "rooms", "TRADING", &slot_id, "buff", "speed"])
                            .unwrap_or(0.0);
                    let speed =
                        dtnext_rules::trading::current_order_rate(player, &slot_id, speed - 1.0);
                    player.set_f64(
                        &["building", "rooms", "TRADING", &slot_id, "next", "speed"],
                        speed,
                    )?;
                }
                let next = if full {
                    -1
                } else {
                    refreshed_cwt(player, &rtype, &slot_id, ts)
                };
                if player.get_i64(&["building", "rooms", "TRADING", &slot_id, "completeWorkTime"])
                    != Some(next)
                {
                    updates.push((cwt_path(&rtype, &slot_id), next));
                }
                if next > ts {
                    future_cwts.push(next);
                }
                continue;
            }
            let cwt = player.get_i64(&[
                "building",
                "rooms",
                rtype.as_str(),
                slot_id.as_str(),
                "completeWorkTime",
            ]);
            let Some(cwt) = cwt else {
                continue;
            };
            if cwt == -1 {
                // 官方语义：-1 = 无倒计时（待收取/停摆），保持原值。
                continue;
            }
            if cwt > ts {
                future_cwts.push(cwt);
                continue;
            }
            let next = refreshed_cwt(player, &rtype, &slot_id, ts);
            updates.push((cwt_path(&rtype, &slot_id), next));
            if next > ts {
                future_cwts.push(next);
            }
        }
    }

    for (path, value) in &updates {
        let path_refs: Vec<&str> = path.iter().map(String::as_str).collect();
        if player.set_i64(&path_refs, *value)? {
            changed = true;
        }
    }

    // event.building = min(下一个 04:00/16:00 边界, 最小未来 completeWorkTime)
    // —— 客户端在 event.building 时刻触发下一次 /building/sync。
    let boundary = next_daily_boundary(ts);
    let earliest = future_cwts.iter().copied().min().unwrap_or(boundary);
    let mut target = boundary.min(earliest);
    if elapsed {
        if let Some(next) = dtnext_rules::accrue::next_skill_boundary(player, ts, package) {
            target = target.min(next);
        }
        if dtnext_rules::clue::elapsed_idle_enabled(player) {
            if let Some(package) = package {
                let constants = dtnext_rules::clue::load_clue_constants(package);
                if let Some(next) =
                    dtnext_rules::clue::next_clue_completion(player, package, &constants, ts)?
                {
                    target = target.min(next);
                }
            }
        }
    }
    if player.get_i64(&["event", "building"]) != Some(target) {
        player.set_i64(&["event", "building"], target)?;
        changed = true;
    }

    Ok(changed)
}

/// 制造站：累计生产并重算倒计时。
///
/// 返回 `None` 表示该槽位不适用新逻辑（非运行中/配方未知），调用方退回旧的前移行为；
/// 返回 `Some((next_cwt, changed))`，即使倒计时未改也必须计入下一事件候选。
pub(super) fn tick_manufacture(
    player: &mut PlayerState,
    formulas: &HashMap<String, ManufactFormula>,
    slot_id: &str,
    ts: i64,
) -> Result<Option<(i64, bool)>> {
    if player.get_i64(&slot_field(slot_id, "state")).unwrap_or(0) != 1 {
        return Ok(None);
    }
    let Some(formula_id) = player.get_str(&slot_field(slot_id, "formulaId")) else {
        return Ok(None);
    };
    let Some(formula) = formulas.get(&formula_id) else {
        return Ok(None);
    };
    let last_update = player.get_i64(&slot_field(slot_id, "lastUpdateTime"));
    let accrual = accrue_manufacture(player, formulas, slot_id, ts)?;
    // accrue_manufacture 在做了推进时一定会刷新 lastUpdateTime。
    let changed = last_update != player.get_i64(&slot_field(slot_id, "lastUpdateTime"));
    let remain = player
        .get_i64(&slot_field(slot_id, "remainSolutionCnt"))
        .unwrap_or(accrual.remain_solution_cnt);
    let has_space =
        dtnext_rules::manufacture::warehouse_available(player, formula, slot_id, ts) != Some(0);
    let next = if remain > 0 && has_space {
        let process_point = player
            .get_f64(&slot_field(slot_id, "processPoint"))
            .unwrap_or(accrual.process_point);
        // buff 由技能投影按标量写回，但存档初始可能是嵌套对象：整体读小子对象更稳。
        let speed_bonus = player
            .get(&["building", "rooms", "MANUFACTURE", slot_id, "buff"])
            .and_then(|buff| buff.get("speed").and_then(serde_json::Value::as_f64))
            .unwrap_or(0.0);
        let speed = (1.0 + speed_bonus).max(f64::EPSILON);
        let left = (formula.cost_point as f64 - process_point).max(0.0);
        let seconds = (left / speed).ceil().max(1.0) as i64;
        ts.saturating_add(seconds.clamp(1, MAX_REFRESH_SECONDS))
    } else {
        // 计划耗尽：-1 = 待收取，客户端不会因过期事件无限 sync。
        -1
    };
    Ok(Some((next, changed)))
}

fn slot_field<'a>(slot_id: &'a str, field: &'a str) -> [&'a str; 5] {
    ["building", "rooms", "MANUFACTURE", slot_id, field]
}

fn cwt_path(rtype: &str, slot_id: &str) -> Vec<String> {
    vec![
        "building".to_owned(),
        "rooms".to_owned(),
        rtype.to_owned(),
        slot_id.to_owned(),
        "completeWorkTime".to_owned(),
    ]
}

/// 计算一个过去/缺失的 completeWorkTime 应前移到哪个未来时刻（配方缺失时的旧行为）。
fn refreshed_cwt(player: &mut PlayerState, rtype: &str, slot_id: &str, ts: i64) -> i64 {
    match rtype {
        "MANUFACTURE" => {
            let remain = player
                .get_i64(&["building", "rooms", rtype, slot_id, "remainSolutionCnt"])
                .unwrap_or(0);
            if remain <= 0 {
                return -1;
            }
            // 无配方数据 → 不结算生产，让剩余时间保持不变。
            let remaining = player
                .get_i64(&["building", "rooms", rtype, slot_id, "completeWorkTime"])
                .zip(player.get_i64(&["building", "rooms", rtype, slot_id, "lastUpdateTime"]))
                .map(|(cwt, last)| cwt - last)
                .filter(|remaining| *remaining > 0)
                .unwrap_or(FALLBACK_REFRESH_SECONDS);
            ts.saturating_add(remaining.clamp(1, MAX_REFRESH_SECONDS))
        }
        "TRADING" => {
            // 下一订单刷新时刻：now + (maxPoint - processPoint) / speed。
            // next 由 accrue_trading 整体写回（Value::Object → 原始字节叶子，其下的
            // maxPoint/processPoint 不能再按路径读），所以这里克隆这个小对象。
            let next = player
                .get(&["building", "rooms", rtype, slot_id, "next"])
                .and_then(|value| value.as_object().cloned());
            if let Some(next) = next {
                let max_point = next.get("maxPoint").and_then(serde_json::Value::as_i64);
                // processPoint 是浮点（如 775.46），按整数读会永远落到兜底分支。
                let process_point = next.get("processPoint").and_then(serde_json::Value::as_f64);
                if let (Some(_), Some(process_point)) = (max_point, process_point) {
                    let speed = next
                        .get("speed")
                        .and_then(serde_json::Value::as_f64)
                        .filter(|speed| *speed > 0.0)
                        .unwrap_or(1.0);
                    // 贸易站 processPoint 与制造站不同：原生客户端以它作为剩余工作量。
                    let left = process_point.max(0.0);
                    let seconds = (left / speed).ceil().max(1.0) as i64;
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
