mod activation;

use dtnext_rules_core::some_or;
use std::collections::HashMap;
use std::sync::Arc;

use anyhow::Result;
use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::{next_daily_boundary, BuildingConstants, ClueConstants, ManufactFormula, TradingConstants};
use crate::manufacture::path as slot_field;
use crate::trading::{tr_next_path, tr_path};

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
    let favor_before = crate::report::assist_report_favor_snapshot(player);
    player.mark_partition_whole("building");
    crate::accrue::advance_building(
        player, package, constants, formulas, trading, clue, ts,
    )?;
    activation.after_advance(player, ts)?;
    if activation.refresh_scales(clock == Some(ts)) {
        crate::recompute_char_scales_at(player, package, ts)?;
    }
    let favor_after = crate::report::assist_report_favor_snapshot(player);
    crate::report::assist_report_record_favor(player, ts, &favor_before, &favor_after)?;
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
                "MEETING" => {
                    if !crate::clue::ELAPSED_IDLE.enabled(player) {
                        continue;
                    }
                    let Some(package) = package else { continue };
                    let next = crate::clue::refresh_collection(player, package, &slot, ts)?;
                    if let Some((_, complete)) = next.filter(|(_, complete)| *complete > ts) {
                        target = target.min(complete);
                    }
                    let display = next.map_or(NO_COUNTDOWN, |(display, _)| display);
                    if player.get_i64(&path) != Some(display) {
                        updates.push((rtype.clone(), slot, display));
                    }
                    continue;
                }
                "RECYCLE" if crate::recycle::enabled(player) => {
                    if let Some(next) = player.get_i64(&path).filter(|next| *next > ts) {
                        target = target.min(next);
                    }
                    continue;
                }
                "MANUFACTURE" => tick_manufacture(player, formulas, &slot, ts)?.map(|(next, _)| next),
                "TRADING" if player.get_i64(&tr_path(&slot, "state")) == Some(1) => {
                    let Some(trading) = trading else { continue };
                    let (_, limit) = trading.station_level_and_limit(player, &slot);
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
        let left = formula.work_left(1, process_point).max(0.0);
        let seconds = crate::room::speed::work_ratio(left, speed).ceil().max(1.0) as i64;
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
                    let seconds = crate::trading::countdown_seconds(&next, point);
                    return ts.saturating_add(seconds.min(MAX_REFRESH_SECONDS));
                }
            }
            ts.saturating_add(FALLBACK_REFRESH_SECONDS)
        }
        "HIRE" => next_daily_boundary(ts),
        _ => ts.saturating_add(FALLBACK_REFRESH_SECONDS),
    }
}
