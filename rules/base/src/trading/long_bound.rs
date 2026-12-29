//! 固定贸易站、无无人机、每次上线每站只派驻一次时，唯一长单技能的溢价笔数上限。

mod crew;
mod limits;
mod packing;
mod premium;

use crew::WarmSeat;
pub use crew::{CrewOrderClock, CrewSeatCatalog};
use packing::{
    fit_future_orders_with_history, fit_long_orders, future_whole_order_upper,
    history_stock_after_visit, possible_warmup_headstart, stock_rate_prefix,
};
use premium::{
    boxed_visit_mint_cap, eligibility_for_mints, joint_trade_rate, max_mints_with_premiums,
    premium_modes, premium_release_times,
};

use super::*;
use std::collections::BTreeSet;

const SCALE: i64 = 10_000;

fn assigned_crew(state: &mut PlayerState, slot: &str) -> Option<(Vec<i64>, Option<f64>)> {
    let seats = state.get(&["building", "roomSlots", slot, "charInstIds"])?;
    let crew = crate::room::exact_seats(&seats)?;
    let speed = state.get_f64(&["building", "rooms", "TRADING", slot, "buff", "speed"]);
    Some((crew, speed))
}

fn stored_rate(bonus: f64) -> Option<i64> {
    bonus.is_finite().then(|| ((1.0 + bonus.max(0.0)) * SCALE as f64).ceil() as i64)
}

fn crew_rate(rates: &crate::room::speed::TradeRates, members: &[i64], base: i64) -> Option<i64> {
    if members.len() > 3 { return None; }
    members.iter().copied().filter(|&id| id > 0).try_fold(base, |sum, id| {
        sum.checked_add(*rates.members.get(&id)?)
    })
}

fn opening_orders(
    room: &Value, start: i64, ids: Option<&mut BTreeSet<i64>>,
) -> Option<(usize, i64, GoldOpeningWork)> {
    let (id, work) = GoldOpeningWork::read_order(room, start)?;
    let stock = room["stock"].as_array()?;
    if let Some(ids) = ids {
        if !ids.insert(id) { return None; }
        for order in stock {
            if !ids.insert(order["instId"].as_i64()?) { return None; }
        }
    }
    Some((stock.len(), id, work))
}

fn scaled_work(remaining: f64) -> Option<i64> {
    (remaining.floor() as i64).checked_mul(SCALE)
}

pub struct LongOrderBound {
    pub holder: i64,
    /// 每班持有人所在站的平均速度上界，含基础速度，单位为万分之一。
    pub rates: Vec<i64>,
    /// 仅靠本班工时能从头完成的长单数，不含跨班锁单。
    pub full_orders: Vec<i64>,
    pub imported_clocks: i64,
    /// Unique root legacy premium and terminal full-premium ceiling if
    /// that same room has not generated any order before the final visit.
    pub legacy_premium_terminal_cap: Option<(String, i64, u8)>,
    legacy_order_and_terminal_window: Option<(i64, i64, i64)>,
    pub first_mint_candidates: Option<usize>,
    pub first_joint_mint_caps: Option<[usize; 2]>,
    pub first_crew_premium_cap: Option<i64>,
    pub first_synchronized_ids: Option<usize>,
    first_rate_total: Option<i128>,
    total_trade_rooms: usize,
    widest_historical_rate: Option<i64>,
    pub max_orders: i64,
    speed: crate::room::speed::TradeRates,
    traits: std::collections::BTreeMap<i64, TradeOrderTraits>,
    warmup_roles: std::collections::BTreeMap<i64, u8>,
    shortest: i64,
    long: i64,
}

impl LongOrderBound {
    pub fn new_in_station(&self, state: &mut PlayerState, slot: &str, start: i64, duration: i64) -> Option<i64> {
        if duration < 0 { return None; }
        let clock = crate::accrue::building_clock(state);
        let station = opening::Station::read(state, slot, start, clock, None)?;
        let stock = station.stock;
        // The incoming job can run at a nonzero-stock rate. After a
        // previous settlement the still-stored rate may also have been
        // written at a higher stock, or before assigning the new holder.
        // Grant the greatest possible projection or the actual stored
        // rate throughout. Do not force a fresh holder-rate projection.
        let old_rate = stored_rate(station.stored_speed.unwrap_or_default())?;
        let peak = self.speed.curve.iter().map(|&(any, long)| any.max(long)).max()?;
        let retained = old_rate.max(peak).checked_add(1)?;
        let curve = vec![(retained, retained); self.speed.curve.len()];
        let mut opening = vec![i64::MAX; curve.len()];
        // Allow the stock level to stay unchanged or increase by one when
        // a nonempty queue can be relocked at the staffing boundary.
        let highest = if station.incoming() {
            let next = (stock + 1).min(self.speed.curve.len() - 1);
            if let Some(remaining) = station.required_work() {
                let work = scaled_work(remaining)?.saturating_sub(1).max(0);
                opening[next] = work.checked_div(retained)?;
            } else {
                *opening.get_mut(stock)? = 0;
                opening[next] = 0;
            }
            next
        } else {
            *opening.get_mut(stock)? = 0;
            stock
        };
        fit_long_orders(&curve, highest, Some(&opening), duration,
            self.shortest.checked_sub(1)?, self.long.checked_sub(1)?, None)
    }
}

mod opening;
mod visits;

struct VisitPlan<'a> {
    start: i64,
    opening_clock: i64,
    durations: &'a [i64],
    limit: i64,
    consecutive_anchored_visits: bool,
}

impl VisitPlan<'_> {
    fn anchored(&self) -> bool {
        self.consecutive_anchored_visits && self.opening_clock == self.start
    }
}

impl LongOrderBound {
    /// durations 只包括能够在计划结束前交单的时段。调用者给出全布局的库存上限。
    pub fn new(
        package: &Package,
        state: &mut PlayerState,
        start: i64,
        durations: &[i64],
        limit: i64,
        consecutive_anchored_visits: bool,
    ) -> Option<Self> {
        if !fixed_orders_enabled(state)
            || !PRODUCTION_IDLE.enabled(state)
            || durations.is_empty()
            || limit <= 0
        {
            return None;
        }
        let plan = VisitPlan {
            start,
            opening_clock: crate::accrue::building_clock(state)?,
            durations,
            limit,
            consecutive_anchored_visits,
        };
        let roster = opening::Roster::read(package, state)?;
        let uid = state.get_i64(&status_path("uid")).unwrap_or_default();
        let slots = RoomSlot::registered(state);
        let mut opening = opening::Opening::read(state, uid, &slots, &roster, &plan)?;
        let speed =
            crate::room::speed::long_order_rate_bound(package, state, &slots, roster.holder, limit)?;
        let shortest = ORDER_SECONDS
            .iter()
            .map(|p| p.1)
            .min()?
            .checked_mul(SCALE)?;
        let long = order_seconds(4).checked_mul(SCALE)?;
        let visits = plan.project(state, &opening, &speed, shortest, long)?;
        let (legacy_premium_terminal_cap, legacy_order_and_terminal_window) = opening
            .legacy_terminal(&plan, &speed.curve, shortest, long)
            .unzip();
        let mut result = Self {
            holder: roster.holder,
            rates: visits.rates,
            full_orders: visits.full_orders,
            imported_clocks: opening.imported_clocks,
            legacy_premium_terminal_cap,
            legacy_order_and_terminal_window,
            first_mint_candidates: visits.releases.as_ref().map(|times| times.len() - 1),
            first_joint_mint_caps: visits.first_joint_mint_caps,
            first_crew_premium_cap: None,
            first_synchronized_ids: None,
            first_rate_total: visits.first_joint_rate,
            total_trade_rooms: opening.room_count(),
            widest_historical_rate: visits
                .first_histories
                .as_ref()
                .and_then(|room| room.iter().copied().max()),
            max_orders: visits.max_orders,
            speed,
            traits: roster.traits,
            warmup_roles: roster.warmup_roles,
            shortest,
            long,
        };
        result.tighten_first_crew_cap(state, start, durations[0], visits.last_mint_test);
        Some(result)
    }

    fn tighten_first_crew_cap(
        &mut self,
        state: &mut PlayerState,
        start: i64,
        seconds: i64,
        last_mint_test: Option<(i64, usize)>,
    ) {
        let Some(&old_full) = self.full_orders.first().filter(|&&full| full > 0) else {
            return;
        };
        self.first_synchronized_ids = self
            .crew_order_clock(state, start, seconds)
            .and_then(|clock| clock.synchronized)
            .map(|times| times.len());
        let conditional = last_mint_test
            .filter(|&(tested, _)| tested == old_full)
            .map(|(_, cap)| cap);
        let Some(crew_cap) =
            self.all_station_crew_ceiling(state, start, seconds, old_full, conditional)
        else {
            return;
        };
        // 以达到 old_full 为前提计算的上界未达标时，只能排除 old_full 本身。
        let reduced = if conditional.is_some() && crew_cap < old_full {
            old_full - 1
        } else {
            old_full.min(crew_cap)
        };
        self.first_crew_premium_cap = Some(reduced);
        self.full_orders[0] = reduced;
        self.max_orders -= old_full - reduced;
    }
}
