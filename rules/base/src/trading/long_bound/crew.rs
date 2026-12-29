use super::packing::{earliest_premium, fit_long_orders_with_tail};
use super::premium::for_each_mint;
use super::*;

/// 估算时另两个工位可取同一份上界，实际排班仍须区分干员。
#[derive(Clone, Copy, Default, Eq, PartialEq, Ord, PartialOrd)]
pub(super) struct WarmSeat {
    pub(super) roles: u8,
    pub(super) gain: i64,
    pub(super) stock_gain: [i64; 2],
    pub(super) head: i64,
}

/// 保留实际干员 ID，已占用的工位可据此排除相应暖机组合。
pub struct CrewSeatCatalog {
    pub(super) slot: String,
    pub(super) clock: CrewOrderClock,
    pub(super) saved_rate: i64,
    historical_rate: Option<i64>,
    initial_stock_gain: [i64; 2],
    by_profile: [BTreeMap<WarmSeat, Vec<i64>>; 3],
    pub(super) by_staff: [BTreeMap<i64, WarmSeat>; 3],
    // Memoize only this station's fixed nominal rate/warmup theorem,
    // never a search state or proof about operators' identities.
    job_caps: std::cell::RefCell<BTreeMap<(i64, i64, [i64; 2], i64, [i64; 2], bool), Option<i64>>>,
}

impl WarmSeat {
    pub(super) fn coverage(self, other: Self) -> bool {
        self.roles == other.roles && self.gain >= other.gain && self.head >= other.head
            && self.stock_gain.into_iter().zip(other.stock_gain).all(|(a, b)| a >= b)
    }

    pub(super) fn windows(team: [Self; 3]) -> ([i64; 2], i64) {
        let mut alpha = team.map(|mate| if mate.roles & 1 == 0 { i64::MAX }
            else { WARMUP_ALPHA_SECONDS.saturating_sub(mate.head).max(0) });
        alpha.sort_unstable();
        let beta = team.into_iter().filter(|mate| mate.roles & 2 != 0)
            .map(|mate| WARMUP_BETA_SECONDS.saturating_sub(mate.head).max(0)).min().unwrap_or(i64::MAX);
        ([alpha[0], alpha[1]], beta)
    }
}

#[derive(Clone, Eq, PartialEq)]
pub struct CrewOrderClock {
    pub(super) uid: i64,
    pub(super) opening_max: i64,
    mint_cap: usize,
    pub(super) limit: usize,
    pub(super) start: i64,
    pub(super) seconds: i64,
    pub(super) stations: std::collections::BTreeMap<String, (usize, i64)>,
    pub(super) synchronized: Option<Vec<i64>>,
    pub(super) required_legacy_mode: Option<(String, u8)>,
}

/// 仅在已确认自然同步时使用。每站首单按剩余工时计，后续至少支付最短单工时。
/// 同秒完成的订单并列，不为编号指定所属站。
fn synchronized_mint_times(first: &[i64], cycle: i64, seconds: i64) -> Option<Vec<i64>> {
    if seconds <= 0 || first.is_empty() { return None; }
    let mut schedule = Vec::new();
    for_each_mint(first, cycle, seconds, |at| schedule.push(at))?;
    schedule.sort_unstable();
    Some(schedule)
}

/// 各站时间下界合并排序后仅限制全局订单号，不能推断归属或同秒顺序。
fn fixed_staff_mint_times(lanes: &[(i64, i64)], seconds: i64, prior: &[i64]) -> Option<Vec<i64>> {
    if lanes.is_empty() || seconds <= 0 || prior.len() > 512 { return None; }
    let mut candidates = Vec::new();
    for &(first, cycle) in lanes {
        if first < 0 || cycle <= 0 { return None; }
        let mut at = first;
        for _ in 0..prior.len() {
            if at > seconds { break; }
            candidates.push(at);
            at = at.checked_add(cycle)?;
        }
    }
    candidates.sort_unstable();
    Some(prior.iter().zip(candidates).map(|(&old, crew)| old.max(crew)).collect())
}

impl LongOrderBound {
    pub(super) fn ready_for_seat(&self, state: &mut PlayerState, slot: &str, seat: usize,
        initial: &[i64], id: i64, start: i64) -> Option<WarmSeat>
    {
        if id <= 0 { return Some(WarmSeat::default()); }
        let &roles = self.warmup_roles.get(&id)?;
        let &gain = self.speed.members.get(&id)?;
        if gain < 0 { return None; }
        let head = if roles == 0 { 0 } else {
            let key = id.to_string();
            let anchored = state.get_i64(&["building","chars",&key,"warmupTs"]).unwrap_or(start);
            let slot_matches = state.get_str(&["building","chars",&key,"warmupSlot"]).as_deref() == Some(slot);
            let seat_matches = crate::ext::ext_get_i64(state, &["building","warmupSeat",&key])
                .is_none_or(|tracked| tracked == seat as i64);
            if anchored > start || (slot_matches && seat_matches) || initial.get(seat).copied() == Some(id) {
                possible_warmup_headstart(state, &key, start).min(WARMUP_BETA_SECONDS)
            } else { 0 }
        };
        let stock_gain = self.speed.member_stock.get(&id).copied().unwrap_or([gain, 0]);
        Some(WarmSeat { roles, gain, stock_gain, head })
    }

    pub(super) fn orders_for_windows(&self, clock: &CrewOrderClock, slot: &str, rate: i64,
        warmup: ([i64; 2], i64)) -> Option<i64>
    {
        self.orders_for_stock_windows(clock, slot, rate, None, None, warmup, false)
    }

    fn orders_for_stock_windows(&self, clock: &CrewOrderClock, slot: &str, rate: i64,
        saved: Option<i64>, stock_teams: Option<(i64, [i64; 2], [i64; 2])>, warmup: ([i64; 2], i64), carry: bool) -> Option<i64>
    {
        let &(stock, incoming) = clock.stations.get(slot)?;
        if rate <= 0 { return None; }
        if stock >= clock.limit { return Some(0); }
        let (alpha, beta) = warmup;
        let ready = eligibility_for_mints(
            clock.uid, clock.opening_max, clock.mint_cap, alpha, beta, clock.synchronized.as_deref(),
        )?;
        let mut times = vec![i64::MAX; clock.limit + 1];
        let ready_to_complete = clock.required_legacy_mode.as_ref()
            .filter(|(legacy, _)| legacy == slot)
            .map_or(0, |(_, modes)| earliest_premium(*modes, alpha, beta));
        if ready_to_complete > clock.seconds { return Some(0); }
        times[stock + 1] = incoming.checked_div(rate)?.max(ready_to_complete);
        // Stock only increases before the next delivery. A retained earlier
        // same-visit projection therefore used no greater stock. The rate
        // saved before this visit can have been written at high stock, so
        // allow that room-specific value at every index (not the root's
        // global saved projection alone). Incoming work still gets the full
        // crew peak to keep its estimate conservative.
        let rates = if let Some(saved) = saved {
            if self.speed.curve.len() != clock.limit + 1 { return None; }
            let limit = i64::try_from(clock.limit).ok()?;
            self.speed.curve.iter().enumerate().map(|(stock, &(any, _))| {
                let upper_with_history = any.max(saved);
                let actual_crew = if let Some((base, before, chosen)) = stock_teams {
                    let stock = i64::try_from(stock).ok()?;
                    // For cap L >= 1 and stock n >= 0, n + |L-n| is
                    // at most max(L,2*n-1), hence max(Lmax,2*n-1).
                    let exposure = limit.max(2 * stock - 1);
                    let at_stock = |profile: [i64; 2]| base.checked_add(profile[0])?
                        .checked_add(profile[1].checked_mul(exposure)?);
                    upper_with_history.min(saved.max(at_stock(before)?).max(at_stock(chosen)?))
                } else { upper_with_history };
                let bounded = rate.min(actual_crew.saturating_add(1));
                Some((bounded, bounded))
            }).collect::<Option<Vec<_>>>()?
        } else { vec![(rate, rate); clock.limit + 1] };
        fit_long_orders_with_tail(&rates, stock + 1, Some(&times), clock.seconds,
            self.shortest.checked_sub(1)?, self.long.checked_sub(1)?, Some(&ready), carry)
    }

    pub fn crew_seat_catalog(&self, clock: &CrewOrderClock, state: &mut PlayerState, slot: &str) -> Option<CrewSeatCatalog> {
        clock.stations.get(slot)?;
        let (initial, old) = assigned_crew(state, slot)?;
        let saved_rate = self.crew_peak(&initial, &[], old.unwrap_or_default())?;
        let historical_rate = old.and_then(stored_rate);
        let mut by_staff: [BTreeMap<i64, WarmSeat>; 3] = Default::default();
        let mut by_profile: [BTreeMap<WarmSeat, Vec<i64>>; 3] = Default::default();
        for &id in self.speed.members.keys().filter(|&&id| id > 0) {
            for seat in 0..3 {
                let profile = self.ready_for_seat(state, slot, seat, &initial, id, clock.start)?;
                by_staff[seat].insert(id, profile);
                if id != self.holder { by_profile[seat].entry(profile).or_default().push(id); }
            }
        }
        let initial_stock_gain = self.stock_gains(&initial)?;
        Some(CrewSeatCatalog { slot: slot.to_owned(), clock: clock.clone(), saved_rate, historical_rate, initial_stock_gain, by_profile, by_staff, job_caps: Default::default() })
    }

    pub fn partial_warm_holder_cap(
        &self, clock: &CrewOrderClock, slot: &str, catalog: &CrewSeatCatalog,
        chosen: &[i64], need: i64, available: impl Fn(i64) -> bool,
    ) -> Option<i64> {
        self.partial_warm_holder_cap_using(clock, slot, catalog, chosen, need, available, self.speed.base, false)
    }

    pub(super) fn partial_warm_holder_cap_using(
        &self, clock: &CrewOrderClock, slot: &str, catalog: &CrewSeatCatalog,
        chosen: &[i64], need: i64, available: impl Fn(i64) -> bool, base: i64, carry: bool,
    ) -> Option<i64> {
        if chosen.len() > 3 || catalog.slot != slot || &catalog.clock != clock { return None; }
        let base = base.min(self.speed.base);
        let fixed_holder = chosen.iter().position(|&id| id == self.holder);
        if fixed_holder.is_none() && !available(self.holder) { return Some(0); }
        let profiles = |seat: usize| -> Option<Vec<WarmSeat>> {
            if let Some(&fixed) = chosen.get(seat) {
                let profile = if fixed > 0 { *catalog.by_staff[seat].get(&fixed)? } else { WarmSeat::default() };
                return Some(vec![profile]);
            }
            let mut skyline = vec![WarmSeat::default()];
            for (profile, peers) in &catalog.by_profile[seat] {
                if skyline.iter().any(|&other| other.coverage(*profile))
                    || !peers.iter().copied().any(&available)
                { continue; }
                skyline.retain(|&other| !profile.coverage(other));
                skyline.push(*profile);
                if skyline.len() > 32 { return None; }
            }
            Some(skyline)
        };
        let mut best = 0;
        for holder_seat in 0..3 {
            if fixed_holder.is_some_and(|seat| seat != holder_seat)
                || (fixed_holder.is_none() && holder_seat < chosen.len())
            { continue; }
            let holder = *catalog.by_staff[holder_seat].get(&self.holder)?;
            let a = profiles((holder_seat + 1) % 3)?;
            let b = profiles((holder_seat + 2) % 3)?;
            for x in a {
                for &y in &b {
                    let rate = base.checked_add(holder.gain)?.checked_add(x.gain)?
                        .checked_add(y.gain)?.max(catalog.saved_rate).checked_add(1)?;
                    let (alpha, beta) = WarmSeat::windows([holder, x, y]);
                    let stock_gain = [holder, x, y].iter().try_fold([0_i64; 2], |s, seat|
                        Some([s[0].checked_add(seat.stock_gain[0])?, s[1].checked_add(seat.stock_gain[1])?]))?;
                    let key = (base, rate, alpha, beta, stock_gain, carry);
                    let cached = catalog.job_caps.borrow().get(&key).copied();
                    let cap = if let Some(known) = cached { known } else {
                        let cap = self.orders_for_stock_windows(clock, slot, rate, catalog.historical_rate,
                            Some((base, catalog.initial_stock_gain, stock_gain)), (alpha, beta), carry);
                        let mut memo = catalog.job_caps.borrow_mut();
                        if memo.len() >= 2048 { memo.clear(); }
                        memo.insert(key, cap);
                        cap
                    };
                    best = best.max(cap?);
                    if best >= need { return Some(need); }
                }
            }
        }
        Some(best)
    }

    pub(super) fn all_station_crew_ceiling(&self, state: &mut PlayerState, start: i64, seconds: i64, old_cap: i64,
        conditional_mints: Option<usize>) -> Option<i64> {
        let mut clock = self.crew_order_clock(state, start, seconds)?;
        if let Some(maximum) = conditional_mints { clock.mint_cap = clock.mint_cap.min(maximum); }
        let rooms = state.object_keys(&["building", "rooms", "TRADING"])?;
        if clock.stations.len() != rooms.len() { return None; }
        let mut best = 0;
        for slot in rooms {
            best = best.max(self.possible_station_new_premiums(&clock, state, &slot, old_cap, |_| true)?);
            if best >= old_cap { return Some(old_cap); }
        }
        Some(best)
    }

    /// 分段内不能从时钟推断订单号的分配时刻，按班组能使用最有利抽取分布的时刻放开整段编号。
    pub fn crew_order_clock(&self, state: &mut PlayerState, start: i64, seconds: i64) -> Option<CrewOrderClock> {
        if !fixed_orders_enabled(state) || !PRODUCTION_IDLE.enabled(state)
            || crate::accrue::building_clock(state) != Some(start) || seconds <= 0 || self.speed.curve.len() < 2
        { return None; }
        let limit = self.speed.curve.len() - 1;
        let fastest = self.speed.curve.iter().map(|&(r, _)| r).max()?.checked_add(1)?;
        let cycle = self.shortest.checked_sub(1)?.checked_div(fastest)?;
        if cycle <= 0 { return None; }
        let room_keys = state.object_keys(&["building", "rooms", "TRADING"])?;
        if !(1..=8).contains(&room_keys.len()) { return None; }
        let mut ids = BTreeSet::new();
        let mut stations = std::collections::BTreeMap::new();
        let mut mint_cap = 0_usize;
        // On the natural timeline, end-of-segment mood reprojection always
        // prepares the next unlocked order if these two tables exist. The
        // synchronized guard is deliberately disabled for raw unknown clocks.
        let mut may_synchronize = state.object_len(&["building", "chars"]).is_some()
            && state.object_len(&["building", "roomSlots"]).is_some()
            && fastest < self.shortest;
        let mut first_mints = Vec::new();
        for slot in room_keys {
            may_synchronize &= state.get_str(&["building","roomSlots",&slot,"roomId"]).as_deref() == Some("TRADING");
            let room = state.get(&["building","rooms","TRADING",&slot])?;
            let (stock, _, work) = opening_orders(&room, start, Some(&mut ids))?;
            if !work.point.is_finite() { return None; }
            // The first completion in each room is free, even with an old
            // long order or no eligible workers. Later numbers need time
            // for another ordinary full order, and an empty stock position.
            mint_cap = mint_cap.checked_add((usize::try_from(seconds / cycle).ok()?.saturating_add(1))
                .min(limit.saturating_sub(stock)))?;
            // Restrict both the imported and future jobs to the standard
            // normal-scale path where stable_points snaps tiny residuals to
            // zero before work_ratio could round a positive duration to zero.
            may_synchronize &= work.standard_partial();
            let remaining = scaled_work(work.point)?;
            first_mints.push(remaining.min(self.shortest)
                .checked_div(fastest)?.saturating_sub(1).max(0));
            // A uniquely numbered positive remainder blocks replacement
            // even for a legacy unlocked job. prepare_fixed_orders only
            // creates a lock when progress exactly equals its max; changing
            // staffing doesn't reset positive work, and no time has elapsed.
            if work.partial() {
                stations.insert(slot, (stock, remaining.saturating_sub(1).max(0)));
            }
        }
        if mint_cap > 512 || stations.is_empty() || *ids.first()? < 0 { return None; }
        let opening_max = *ids.last()?;
        opening_max.checked_add(i64::try_from(mint_cap).ok()?)?;
        let uid = state.get_i64(&status_path("uid")).unwrap_or_default();
        // The earliest-order boundary makes every working station advance
        // at most ceil(remaining / speed) seconds. That same positive
        // number is subtracted on completion, so no successor job receives
        // elapsed work from the previous segment. Slice ordering is not a
        // physical event order; all IDs at the same boundary are available.
        let synchronized = may_synchronize.then(|| synchronized_mint_times(&first_mints, cycle.saturating_sub(1), seconds)).flatten();
        Some(CrewOrderClock { uid, opening_max, mint_cap, limit, start, seconds, stations, synchronized, required_legacy_mode: None })
    }

    /// 已完成的溢价笔数只能限制新增编号数量，不能确定编号的时刻或归属。
    pub fn crew_order_clock_after_paying_premiums(
        &self, state: &mut PlayerState, start: i64, seconds: i64, premiums: i64,
        control_base: Option<i64>, can_use_fresh: impl Fn(i64) -> bool,
    ) -> Option<CrewOrderClock> {
        let mut clock = self.crew_order_clock(state, start, seconds)?;
        if premiums <= 0 { return Some(clock); }
        let tightened = (|| {
            let slots = state.object_keys(&["building", "rooms", "TRADING"])?;
            if slots.len() != self.total_trade_rooms || slots.len() != clock.stations.len() {
                return None;
            }
            let mut boxes = Vec::with_capacity(slots.len());
            let mut historical = Vec::with_capacity(slots.len());
            for slot in &slots {
                let &(stock, incoming) = clock.stations.get(slot)?;
                let (initial, saved) = assigned_crew(state, slot)?;
                let retained = self.crew_peak(&initial, &[], saved?)?;
                historical.push(retained);
                boxes.push((retained, incoming.min(self.shortest.saturating_sub(1)), clock.limit.saturating_sub(stock)));
            }
            // Give full historical projections even for now unavailable
            // workers. Only the simultaneous fresh crews compete for the
            // identities left after mandatory center and factory seats.
            let fresh = crate::room::speed::TradeRates {
                curve: self.speed.curve.clone(),
                base: control_base.unwrap_or(self.speed.base).min(self.speed.base),
                members: self.speed.members.iter().filter(|&(&id, _)| can_use_fresh(id))
                    .map(|(&id, &gain)| (id, gain)).collect(),
                member_stock: Default::default(), fresh_team_caps: self.speed.fresh_team_caps,
            };
            let rate = joint_trade_rate(&fresh, &historical)?;
            let cap = max_mints_with_premiums(seconds, rate, slots.len(), self.shortest, self.long,
                premiums, clock.mint_cap)?;
            Some(boxed_visit_mint_cap(&fresh, &boxes, seconds, self.shortest, self.long,
                premiums, cap).unwrap_or(cap))
        })();
        if let Some(cap) = tightened { clock.mint_cap = clock.mint_cap.min(cap); }
        Some(clock)
    }

    /// 同一时刻的换班全部完成且已确认同步后，才能用最终班组收紧编号时刻。
    pub fn crew_order_clock_for_fixed_current_staff(
        &self, state: &mut PlayerState, start: i64, seconds: i64,
    ) -> Option<CrewOrderClock> {
        self.crew_order_clock_with_trade_rosters(state, start, seconds, None)
    }

    /// 每站只派驻一次，其他房间只能调走成员，因此换班中只会出现原班组或最终班组的子集。
    /// 独立速度上界已经允许任意中枢排班。
    pub fn crew_order_clock_with_trade_rosters(
        &self, state: &mut PlayerState, start: i64, seconds: i64,
        fixed: Option<&[(String, Vec<i64>)]>,
    ) -> Option<CrewOrderClock> {
        let mut clock = self.crew_order_clock(state, start, seconds)?;
        let better = (|| {
            let prior = clock.synchronized.as_ref()?;
            if clock.stations.len() != self.total_trade_rooms { return None; }
            let mut lanes = Vec::new();
            for (slot, &(_, incoming)) in &clock.stations {
                let (crew, raw) = assigned_crew(state, slot)?;
                let chosen = match fixed {
                    Some(teams) => teams.iter().find(|(room, _)| room == slot)?.1.as_slice(),
                    None => &crew,
                };
                let rate = self.crew_peak(&crew, chosen, raw?)?.checked_add(1)?;
                if rate <= 0 { return None; }
                let first = incoming.min(self.shortest).checked_div(rate)?.saturating_sub(1).max(0);
                let cycle = self.shortest.checked_sub(1)?.checked_div(rate)?.saturating_sub(1);
                lanes.push((first, cycle));
            }
            fixed_staff_mint_times(&lanes, seconds, prior)
        })();
        if let Some(times) = better { clock.synchronized = Some(times); }
        Some(clock)
    }

    /// 只计本班成员的暖机技能。除非时间戳和旧座位能证明重置，否则保留既有暖机。跨班订单另计。
    pub fn crew_orders_at_most(&self, clock: &CrewOrderClock, state: &mut PlayerState, slot: &str,
        initial: &[i64], chosen: &[i64], old: f64) -> Option<i64>
    {
        self.crew_orders_at_most_with_boundary(clock, state, slot, initial, chosen, old, false)
    }

    pub fn crew_orders_at_most_with_boundary(&self, clock: &CrewOrderClock, state: &mut PlayerState, slot: &str,
        initial: &[i64], chosen: &[i64], old: f64, needs_boundary_lock: bool) -> Option<i64>
    {
        self.crew_orders_with_control_base(clock, state, slot, initial, chosen, old, self.speed.base, needs_boundary_lock)
    }

    pub fn crew_orders_with_control_base(&self, clock: &CrewOrderClock, state: &mut PlayerState, slot: &str,
        initial: &[i64], chosen: &[i64], old: f64, base: i64, needs_boundary_lock: bool) -> Option<i64>
    {
        let rate = self.crew_peak_using(initial, chosen, old, base.min(self.speed.base))?.checked_add(1)?;
        let mut team = [WarmSeat::default(); 3];
        for (seat, &id) in chosen.iter().enumerate() {
            *team.get_mut(seat)? = self.ready_for_seat(state, slot, seat, initial, id, clock.start)?;
        }
        let saved = stored_rate(old)?;
        let stock_teams = self.stock_gains(initial).zip(self.stock_gains(chosen))
            .map(|(before, after)| (base.min(self.speed.base), before, after));
        self.orders_for_stock_windows(clock, slot, rate, Some(saved), stock_teams, WarmSeat::windows(team), needs_boundary_lock)
    }

    fn stock_gains(&self, team: &[i64]) -> Option<[i64; 2]> {
        team.iter().copied().filter(|&id| id > 0).try_fold([0_i64; 2], |s, id| {
            let pair = self.speed.member_stock.get(&id).copied().or_else(|| self.speed.members.get(&id).map(|&gain| [gain, 0]))?;
            Some([s[0].checked_add(pair[0])?, s[1].checked_add(pair[1])?])
        })
    }

    pub(super) fn crew_peak(&self, initial: &[i64], chosen: &[i64], old: f64) -> Option<i64> {
        self.crew_peak_using(initial, chosen, old, self.speed.base)
    }

    fn crew_peak_using(&self, initial: &[i64], chosen: &[i64], old: f64, base: i64) -> Option<i64> {
        // 同一次换班可沿用原班组、新班组或已写入的历史速度。
        Some(stored_rate(old)?.max(crew_rate(&self.speed, initial, base)?)
            .max(crew_rate(&self.speed, chosen, base)?))
    }

    /// 放宽剩余排班约束后，个人贡献上界之和可能超过实际速率。
    pub fn strongest_relaxed_holder_crew(
        &self, permitted: impl IntoIterator<Item = i64>,
    ) -> Option<Vec<i64>> {
        let mut seen = BTreeSet::new();
        let mut best = [(0_i64, -1_i64); 2];
        let mut holder = false;
        for id in permitted.into_iter().filter(|&id| id > 0) {
            if !seen.insert(id) { continue; }
            let gain = *self.speed.members.get(&id)?;
            if gain < 0 { return None; }
            if id == self.holder { holder = true; continue; }
            let pair = (gain, id);
            if pair > best[0] { best[1] = best[0]; best[0] = pair; }
            else if pair > best[1] { best[1] = pair; }
        }
        holder.then(|| std::iter::once(self.holder)
            .chain(best.into_iter().map(|(_, id)| id).filter(|id| *id > 0)).collect())
    }

    /// 仅用于安排搜索顺序，不能据此排除候选或合并干员。
    pub fn incumbent_candidate_key(&self, id: i64) -> (bool, bool, i64) {
        (id == self.holder, self.warmup_roles.get(&id).is_some_and(|&r| r != 0),
            self.speed.members.get(&id).copied().unwrap_or_default())
    }

    pub fn trade_candidates_known(&self, pool: &[i64]) -> bool {
        pool.iter().all(|id| *id <= 0 || self.speed.members.get(id).is_some_and(|g| *g >= 0))
    }

    /// 班组尚未排满时允许所有剩余候选，个人增益只作估算，实际身份和职责由时间轴验证。
    pub fn optimistic_holder_completion(
        &self, chosen: &[i64], left: usize, available: impl Fn(i64) -> bool,
    ) -> Option<Vec<i64>> {
        if chosen.len().checked_add(left)? > 3 || left > 2 || !chosen.contains(&self.holder) {
            return None;
        }
        let mut best: [(i64, i64); 2] = [(0, -1); 2];
        for (&id, &gain) in self.speed.members.iter().filter(|(id, _)| available(**id)) {
            if id <= 0 || chosen.contains(&id) { continue; }
            if gain < 0 { return None; }
            let pair = (gain, id);
            if pair > best[0] { best[1] = best[0]; best[0] = pair; }
            else if pair > best[1] { best[1] = pair; }
        }
        Some(chosen.iter().copied().chain(best.into_iter().take(left).map(|(_, id)| id)).collect())
    }
}
