//! 固定贸易站、无无人机、每次上线每站只派驻一次时，唯一长单技能的溢价笔数上限。
use super::*;
use std::collections::BTreeSet;

const SCALE: i64 = 10_000;

// Staffing, stock limits and projection refreshes do not reset a positive
// partial job. A fully unworked next order and a due clock are different.
fn committed_opening_work(clock: Option<i64>, last: Option<i64>, start: i64, remaining: f64, max: i64) -> bool {
    // A future room anchor only postpones its work; staffing never moves
    // that anchor earlier. A pre-opening anchor is not covered here.
    clock == Some(start) && last.is_some_and(|last| last >= start) && remaining > 0.0 && remaining < max as f64
}

/// Earliest warmup eligibility of each potentially minted premium ID.
/// Calendar completion bounds only the total mint count over the visit.
/// Inside a segment, a later-iterated station may use IDs written by an
/// earlier station at a later simulated instant. Grant all potential IDs
/// at opening; only pre-segment warmup can delay their eligibility.
fn premium_release_times(
    uid: i64, opening_max: i64, first_ready: &[i64], cycle: i64,
    seconds: i64, alpha_at: i64, beta_at: i64,
) -> Option<Vec<i64>> {
    if opening_max < 0 || cycle <= 0 || seconds < 0 { return None; }
    let mut minted = 0_usize;
    for &ready in first_ready {
        let mut t = ready.max(0);
        while t <= seconds {
            if minted == 512 { return None; }
            minted += 1;
            t = t.checked_add(cycle)?;
        }
    }
    let mut locks = Vec::with_capacity(minted.saturating_add(1));
    for i in 0..minted {
        let id = opening_max.checked_add(i as i64 + 1)?;
        let value = roll(uid, id);
        let bases = (1..=3).any(|rarity| pick_count(rarity, 0, 0, value) == 4);
        let alpha = (1..=2).any(|n| pick_count(3, n, 0, value) == 4);
        let beta = pick_count(3, 0, 1, value) == 4;
        let ready = if bases { 0 } else {
            (if alpha { alpha_at } else { i64::MAX }).min(if beta { beta_at } else { i64::MAX })
        };
        locks.push(ready);
    }
    locks.sort_unstable();
    locks.insert(0, 0);
    Some(locks)
}

fn possible_warmup_headstart(state: &mut PlayerState, key: &str, start: i64) -> i64 {
    let saved = state.get_i64(&["building", "chars", key, "warmupSec"]).unwrap_or(0).max(0);
    let anchor = state.get_i64(&["building", "chars", key, "warmupTs"]).unwrap_or(start);
    saved.saturating_add(start.saturating_sub(anchor).max(0))
}

/// Start from an optimistic completion time for the incoming job, then ask which mixes of
/// short and long newly started orders could actually fit before the visit.
/// Stock only grows within the interval. Each transition uses the fastest
/// possible team at that stock (even if that means changing team for free),
/// and rounds its duration down. That is a relaxation, not a sampled order mix.
fn fit_long_orders(
    curve: &[(i64, i64)],
    opening_stock_max: usize,
    opening_times: Option<&[i64]>,
    seconds: i64,
    shortest: i64,
    long: i64,
    release_times: Option<&[i64]>,
) -> Option<i64> {
    let width = curve.len();
    if width == 0 || width > 257 || opening_stock_max >= width {
        return None;
    }
    let mut earliest = vec![vec![i64::MAX; width]; width];
    for (stock, row) in earliest.iter_mut().enumerate().take(opening_stock_max + 1) {
        row[0] = opening_times.map_or(0, |times| times[stock]);
    }
    let mut best = 0;
    for (stock, &(any_rate, long_rate)) in curve.iter().enumerate().take(width - 1) {
        let short_seconds = shortest.checked_div(any_rate)?;
        let long_seconds = long.checked_div(long_rate)?;
        for added in 0..=stock {
            let start = earliest[stock][added];
            if start > seconds {
                continue;
            }
            let short_end = start.checked_add(short_seconds)?;
            earliest[stock + 1][added] = earliest[stock + 1][added].min(short_end);
            let release = release_times.map_or(0, |times| *times.get(added + 1).unwrap_or(&i64::MAX));
            let long_start = start.max(release);
            if long_start <= seconds {
                let long_end = long_start.checked_add(long_seconds)?;
                earliest[stock + 1][added + 1] = earliest[stock + 1][added + 1].min(long_end);
                if long_end <= seconds { best = best.max(added + 1); }
            }
        }
    }
    Some(best as i64)
}

/// Maximize gross payout under relaxed work, but keep orders indivisible.
/// Starting/inherited orders are accounted outside this budget.
fn packed_order_cash(work: i128, jobs: &[(i128, i128); 3]) -> Option<i128> {
    let [(unit, base), (middle, middle_pay), (large, large_pay)] = *jobs;
    if work < 0 || jobs.iter().any(|&(cost, pay)| cost <= 0 || pay < 0) {
        return None;
    }
    let mut linear = 0_i128;
    for &(cost, pay) in jobs {
        linear = linear.max(work.checked_mul(pay)?.checked_div(cost)?);
    }
    // Beyond the small station domain, retain the continuous envelope.
    // The product also caps work for caller-supplied very long shifts.
    if (work / middle).checked_add(1)?.checked_mul((work / large).checked_add(1)?)? > 4096 {
        return Some(linear);
    }
    let mut packed = 0_i128;
    for n in 0..=work / large {
        let after_large = work - n * large;
        for m in 0..=after_large / middle {
            let rem = after_large - m * middle;
            let cash = n.checked_mul(large_pay)?
                .checked_add(m.checked_mul(middle_pay)?)?
                .checked_add((rem / unit).checked_mul(base)?)?;
            packed = packed.max(cash);
        }
    }
    Some(packed.min(linear))
}

pub struct LongOrderBound {
    pub holder: i64,
    /// 每班持有人所在站的平均速度上界，含基础速度，单位为万分之一。
    pub rates: Vec<i64>,
    /// 仅靠本班工时能从头完成的长单数，不含跨班锁单。
    pub full_orders: Vec<i64>,
    pub imported_clocks: i64,
    pub first_mint_candidates: Option<usize>,
    pub max_orders: i64,
    speed: crate::room_speed::TradeRates,
    traits: std::collections::BTreeMap<i64, TradeOrderTraits>,
    shortest: i64,
    long: i64,
}

impl LongOrderBound {
    /// Upper bound for new premiums on the known last-shift holder station.
    /// Existing and inherited jobs must still be accounted separately.
    pub fn new_in_station(&self, state: &mut PlayerState, slot: &str, start: i64, duration: i64) -> Option<i64> {
        let room = state.get(&["building", "rooms", "TRADING", slot])?;
        if room["lastUpdateTime"].as_i64()? < start || room["strategy"].as_str() != Some("O_GOLD") {
            return None;
        }
        let stock = room["stock"].as_array()?.len();
        let current = room["next"]["order"].as_i64()?;
        if current < 0 { return None; }
        let max = room["next"]["maxPoint"].as_i64()?;
        if max <= 0 { return None; }
        let remaining = stored_trading_remaining(room["next"]["processPoint"].as_f64()?, max);
        let pending = crate::ext::ext_get(state, &pending_path(slot));
        if pending.as_ref().is_some_and(|o| o["instId"].as_i64() != Some(current)) { return None; }
        let mut opening = vec![i64::MAX; self.speed.curve.len()];
        // Allow the stock level to stay unchanged or increase by one when
        // a nonempty queue can be relocked at the staffing boundary.
        let highest = if pending.is_some() || remaining < max as f64 {
            let next = (stock + 1).min(self.speed.curve.len() - 1);
            if stock == 0 || committed_opening_work(crate::accrue::building_clock(state),
                room["lastUpdateTime"].as_i64(), start, remaining, max)
            {
                opening[next] = (remaining.floor() as i64).checked_mul(SCALE)?.checked_div(self.speed.curve.first()?.0)?;
            } else {
                *opening.get_mut(stock)? = 0;
                opening[next] = 0;
            }
            next
        } else {
            *opening.get_mut(stock)? = 0;
            stock
        };
        fit_long_orders(&self.speed.curve, highest, Some(&opening), duration, self.shortest, self.long, None)
    }

    /// If all first/second full premiums and one boundary carry are
    /// required, can the same station pay that entire work plus its
    /// already-started order? All other potential gains are separate.
    pub fn cannot_keep_first_premium_station(
        &self, state: &mut PlayerState, slot: &str, start: i64, durations: [i64; 2],
    ) -> bool {
        let [a, b] = durations;
        let ([first_rate, last_rate], [first_orders, last_orders]) =
            (self.rates.as_slice(), self.full_orders.as_slice()) else { return false; };
        if a <= 0 || b <= 0 { return false; }
        let Some(room) = state.get(&["building", "rooms", "TRADING", slot]) else { return false; };
        if room["strategy"].as_str() != Some("O_GOLD") { return false; }
        let Some(max) = room["next"]["maxPoint"].as_i64().filter(|&m| m > 0) else { return false; };
        let Some(remaining) = room["next"]["processPoint"].as_f64() else { return false; };
        if !committed_opening_work(crate::accrue::building_clock(state),
            room["lastUpdateTime"].as_i64(), start, remaining, max)
        {
            return false;
        }
        let count = i128::from(*first_orders) + i128::from(*last_orders) + 1;
        let need = count * i128::from(self.long) + i128::from(remaining.floor() as i64) * i128::from(SCALE);
        // Give a whole scaled unit per second for numeric error, in
        // addition to granting both periods their full independent peaks.
        let available = i128::from(a) * (i128::from(*first_rate) + 1)
            + i128::from(b) * (i128::from(*last_rate) + 1);
        need > available
    }

    fn crew_peak(&self, initial: &[i64], chosen: &[i64], old: f64) -> Option<i64> {
        if !old.is_finite() || initial.len() > 3 || chosen.len() > 3 { return None; }
        let speed = |ids: &[i64]| ids.iter().copied().filter(|&id| id > 0).try_fold(self.speed.base, |sum, id| {
            sum.checked_add(*self.speed.members.get(&id)?)
        });
        // At a planning timestamp a complete station assignment changes its
        // team once. Earlier writes may be retained, so grant the peak for
        // either roster, and any already stored speed, throughout the visit.
        Some(speed(initial)?.max(speed(chosen)?).max(((1.0 + old.max(0.0)) * SCALE as f64).ceil() as i64))
    }

    /// Deliberately ignore the remaining staffing restrictions: this team
    /// maximizes the sum of additive per-member upper bounds, not actual rate.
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

    /// Number of full new long jobs affordable by the entire crew work budget.
    /// Incoming work, warmup and ordinary orders are waived in this relaxation.
    pub fn crew_new_long_cap(&self, initial: &[i64], chosen: &[i64], old: f64, seconds: i64) -> Option<i64> {
        self.crew_new_long_cap_after_incoming(initial, chosen, old, seconds, 0)
    }

    /// A uniquely matched partially worked lock cannot be replaced while
    /// positively remaining. Bounds apply only within the anchored visit.
    pub fn required_locked_opening_work(&self, state: &mut PlayerState, slot: &str, start: i64) -> i64 {
        if crate::accrue::building_clock(state) != Some(start) || !has_blocking_opening_lock(state, slot, start) {
            return 0;
        }
        let Some(room) = state.get(&["building", "rooms", "TRADING", slot]) else { return 0; };
        let Some(max) = room["next"]["maxPoint"].as_i64() else { return 0; };
        room["next"]["processPoint"].as_f64().filter(|point| *point < max as f64)
            .map(|point| point.floor() as i64).unwrap_or(0)
    }

    /// Charge only proven work on the incoming job, rounded in the plan's
    /// favor, and still give every other second to full new long jobs.
    pub fn crew_new_long_cap_after_incoming(
        &self, initial: &[i64], chosen: &[i64], old: f64, seconds: i64, incoming: i64,
    ) -> Option<i64> {
        let cap = self.crew_peak(initial, chosen, old)?.checked_add(1)?;
        if seconds < 0 || cap <= 0 || self.long <= 0 || incoming < 0 { return None; }
        let paid = (i128::from(incoming) * i128::from(SCALE) / i128::from(cap)).min(i128::from(seconds));
        let remaining = seconds - i64::try_from(paid).ok()?;
        remaining.checked_div(self.long.checked_div(cap)?)
    }

    /// 分数上界，不改排单。进口和开场锁单由调用者另计；额外放宽一次免费完成。
    pub fn pending_crew_cash_ceiling(&self, initial: &[i64], chosen: &[i64], old: f64, seconds: i64, price: i64) -> Option<i64> {
        if seconds < 0 || price <= 0 { return None; }
        let cap = self.crew_peak(initial, chosen, old)?;
        let mut law = false;
        let (mut extra, mut long) = (0_i64, 0_i64);
        for &id in chosen.iter().filter(|&&id| id > 0) {
            let traits = self.traits.get(&id)?;
            law |= traits.law;
            extra = extra.max(traits.against_extra);
            long = long.max(traits.long_bonus);
        }
        let available = i128::from(seconds) * i128::from(cap.checked_add(1)?);
        let mut jobs = [(0_i128, 0_i128); 3];
        let order_types: &[(i64, i64); 3] = &ORDER_SECONDS;
        for (job, &(gold, work)) in jobs.iter_mut().zip(order_types) {
            let pay = if gold == 4 { gold.checked_mul(price)?.checked_add(long)? }
                else { gold.checked_add(if law { extra } else { 0 })?.checked_mul(price)? };
            *job = (i128::from(work * SCALE), i128::from(pay));
        }
        let cash = packed_order_cash(available, &jobs)?;
        let mut startup = 4_i64.checked_mul(price)?;
        for t in self.traits.values() {
            startup = startup.max(3_i64.checked_add(t.against_extra)?.checked_mul(price)?)
                .max(4_i64.checked_mul(price)?.checked_add(t.long_bonus)?);
        }
        i64::try_from(cash + i128::from(startup)).ok()
    }

    /// durations 只包括能够在计划结束前交单的时段。调用者给出全布局的库存上限。
    pub fn new(
        package: &Package,
        state: &mut PlayerState,
        start: i64,
        durations: &[i64],
        limit: i64,
    ) -> Option<Self> {
        if !fixed_orders_enabled(state)
            || !production_idle_enabled(state)
            || durations.is_empty()
            || limit <= 0
        {
            return None;
        }
        let opening_clock = crate::accrue::building_clock(state)?;
        let mut holder = None;
        let mut beta = false;
        let mut traits = std::collections::BTreeMap::new();
        for key in state.object_keys(&["troop", "chars"])? {
            let path = |field| ["troop", "chars", key.as_str(), field];
            let id = state.get_str(&path("charId"))?;
            let level = state.get_i64(&path("level")).unwrap_or(1);
            let phase = state.get_i64(&path("evolvePhase")).unwrap_or(0);
            let mut possible = TradeOrderTraits::default();
            for buff in
                active_buffs_with_slot_selection(package, &id, level, phase, "TRADING", false, true)
            {
                possible.apply_gain_buff(&buff);
                possible.law |= buff.buff_id.starts_with("trade_ord_law");
                let b = buff.buff_id.as_str();
                if b.starts_with("trade_ord_pepe") || b.starts_with("trade_ord_closure") {
                    return None;
                }
                if b.starts_with("trade_ord_long")
                    && holder.replace(key.parse::<i64>().ok()?).is_some()
                {
                    return None;
                }
                beta |= b.starts_with("trade_ord_wt&cost") && b.contains("[01");
            }
            traits.insert(key.parse::<i64>().ok()?, possible);
        }
        let holder = holder?;
        let uid = state.get_i64(&status_path("uid")).unwrap_or_default();
        let mut initial = 0;
        let mut imported_clocks = 0;
        let mut staffed = false;
        let mut first_orders = Vec::new();
        let mut first_mint_work = Vec::new();
        let mut ids = BTreeSet::new();
        let slots = crate::room_speed::room_slots_of(state);
        let trade: Vec<_> = slots.iter().filter(|s| s.1 == "TRADING").collect();
        if trade.len() != state.object_len(&["building", "rooms", "TRADING"])? {
            return None;
        }
        for (slot, _, level, members) in &trade {
            let room = state.get(&["building", "rooms", "TRADING", slot])?;
            let stock = room["stock"].as_array()?;
            initial = initial.max(stock.len() as i64);
            staffed |= members.contains(&holder);
            if room["strategy"].as_str() != Some("O_GOLD")
                || room["lastUpdateTime"].as_i64()? < start
                || !(1..=3).contains(level)
            {
                return None;
            }
            let pending = room["next"]["order"].as_i64()?;
            let max = room["next"]["maxPoint"].as_i64()?;
            if pending < 0 || max <= 0 || !ids.insert(pending) {
                return None;
            }
            for order in stock {
                if !ids.insert(order["instId"].as_i64()?) {
                    return None;
                }
            }
            // 已成单和已锁单由调用方按导入收益另计。旧计时没有锁定内容，
            // 结算按非固定分支走站级分布，允许所有可用的暖机档位。
            let remaining = stored_trading_remaining(room["next"]["processPoint"].as_f64()?, max);
            let order = crate::ext::ext_get(state, &pending_path(slot));
            first_mint_work.push(remaining);
            // A due or unworked opening clock may be reset when a
            // nonempty queue becomes temporarily full. Already consumed
            // work at the exact boundary instead keeps its positive remainder.
            let must_pay_incoming = stock.is_empty() || committed_opening_work(Some(opening_clock),
                room["lastUpdateTime"].as_i64(), start, remaining, max);
            first_orders.push((stock.len(), order.is_some() || remaining < max as f64,
                if must_pay_incoming { remaining } else { 0.0 }));
            if let Some(order) = order {
                if order["instId"].as_i64() != Some(pending) {
                    return None;
                }
            } else if remaining < max as f64 {
                let value = roll(uid, pending);
                if (0..=2).any(|alpha| pick_count(*level, alpha, 0, value) > 3)
                    || (beta && pick_count(*level, 0, 1, value) > 3)
                {
                    imported_clocks += 1;
                }
            }
        }
        // 每班每站至多装满一次，交付后才可继续生产。排除订单号饱和及旧号冲突。
        let room_count = i64::try_from(trade.len()).ok()?;
        let growth = limit
            .checked_mul(room_count)?
            .checked_mul(durations.len() as i64)?;
        ids.last()?.checked_add(growth)?.checked_add(room_count)?;
        let speed = crate::room_speed::long_order_rate_bound(package, state, holder, limit)?;
        let curve = &speed.curve;
        let shortest = ORDER_SECONDS
            .iter()
            .map(|p| p.1)
            .min()?
            .checked_mul(SCALE)?;
        let long = order_seconds(4).checked_mul(SCALE)?;
        // The first period has known queues. A partly completed job cannot be
        // replaced by a different job without first finishing it. Its premium
        // is already accounted separately; charge its optimistic completion
        // time before starting the sequence of entirely new long orders.
        let mut opening_times = vec![i64::MAX; curve.len()];
        for &(stock, incoming, remaining) in &first_orders {
            let (index, ready) = if incoming {
                let rate = curve.get(stock)?.0;
                let points = (remaining.floor() as i64).checked_mul(SCALE)?;
                ((stock + 1).min(curve.len() - 1), points.checked_div(rate)?)
            } else {
                (stock, 0)
            };
            opening_times[index] = opening_times[index].min(ready);
        }
        // Faster rates and shorter durations overcount possible visit mints.
        // ID availability inside one station-ordered segment is not in
        // calendar order. Only the visit-wide minted count constrains IDs.
        let releases = (|| {
            // A fresh, unlocked opening job may use its existing ID for a
            // full premium. Do not impose a minted-ID clock on that model.
            if *ids.first()? < 0 || first_orders.iter().any(|&(_, incoming, _)| !incoming) {
                return None;
            }
            let fastest = curve.iter().map(|&(rate, _)| rate).max()?;
            let first: Vec<_> = first_mint_work.iter().map(|&work| {
                // Full queues only stall (or reset a due clock), never make
                // positive opening work disappear. Even a replacement cannot
                // complete before the shortest new gold order.
                let remaining = (work.floor() as i64).checked_mul(SCALE)?;
                remaining.min(shortest).checked_div(fastest)
            }).collect::<Option<_>>()?;
            // Grant the largest saved warmup to every possible skill mode.
            // This also covers a same-timestamp lock during reassignment.
            let warmup = state.object_keys(&["building", "chars"])?.into_iter()
                .map(|key| possible_warmup_headstart(state, &key, start)).max().unwrap_or(0);
            premium_release_times(uid, *ids.last()?, &first,
                shortest.checked_div(fastest)?, durations[0],
                WARMUP_ALPHA_SECONDS.saturating_sub(warmup).max(0),
                WARMUP_BETA_SECONDS.saturating_sub(warmup).max(0))
        })();
        let mut rates = Vec::new();
        let mut full_orders = Vec::new();
        // 想象一座不交单的站，开场免费完工一单，以后只做最短单，每单都能
        // 换成该库存下最快的队伍。每次提速向前取整到秒，跨班延续剩余秒数。
        // 任何真实站历史上到达同样库存都不会更早，故也覆盖保留的旧投影。
        let mut stock = (initial + 1).min(limit) as usize;
        let delay = |n: usize| {
            if n + 1 == curve.len() {
                i64::MAX
            } else {
                shortest / curve[n].0
            }
        };
        let mut left = delay(stock);
        let mut max_orders = imported_clocks + i64::from(staffed);
        for (i, &duration) in durations.iter().enumerate() {
            if duration <= 0 {
                return None;
            }
            // The optimistic shortest-order clock is carried between periods.
            // A delivery can only lower stock. Allow another free incoming
            // completion before fitting the newly started premium orders.
            let opening_max = if i == 0 {
                stock
            } else {
                stock.saturating_add(1).min(limit as usize)
            };
            let mut remaining = duration;
            let mut work = 0_i64;
            while remaining > 0 {
                let seconds = remaining.min(left);
                work = work.checked_add(curve[stock].1.checked_mul(seconds)?)?;
                remaining -= seconds;
                left -= seconds;
                if left == 0 && stock + 1 < curve.len() {
                    stock += 1;
                    left = delay(stock);
                }
            }
            rates.push((work - 1) / duration + 1);
            let continuous = work / long;
            let full = continuous.min(
                fit_long_orders(curve, opening_max, (i == 0).then_some(opening_times.as_slice()), duration, shortest, long,
                    if i == 0 { releases.as_deref() } else { None })
                    .unwrap_or(continuous),
            );
            full_orders.push(full);
            // 除了每次换班前可能留在原站的一笔未完锁单，其余新增溢价单都要在
            // 同一站完成全部工时。最后一次收货后锁定的单不再产生收益。
            max_orders = max_orders
                .checked_add(full)?
                .checked_add(i64::from(i + 1 < durations.len()))?;
        }
        Some(Self {
            holder,
            rates,
            full_orders,
            imported_clocks,
            first_mint_candidates: releases.as_ref().map(|times| times.len() - 1),
            max_orders,
            speed,
            traits,
            shortest,
            long,
        })
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_premium_waits_for_an_eligible_warmup() {
        let curve = [(1, 1); 3];
        assert_eq!(fit_long_orders(&curve, 0, None, 6, 2, 3, None), Some(2));
        assert_eq!(fit_long_orders(&curve, 0, None, 6, 2, 3, Some(&[0, 4, 8])), Some(0));
        let barriers = premium_release_times(91, 5, &[0, 2], 4, 10, 4, 7).unwrap();
        for t in 0..=10 {
            let minted = (0..=10/4).count() + (0..=(10-2)/4).count();
            let brute = (6..6 + minted as i64).filter(|&id| {
                let x = roll(91, id);
                (1..=3).any(|r| pick_count(r, 0, 0, x) == 4)
                    || t >= 4 && (1..=2).any(|a| pick_count(3, a, 0, x) == 4)
                    || t >= 7 && pick_count(3, 0, 1, x) == 4
            }).count();
            assert_eq!(barriers.iter().skip(1).filter(|&&at| at <= t).count(), brute);
        }
    }

    #[test]
    fn segment_order_can_expose_an_id_before_cartesian_completion_time() {
        // The first room is iterated before the holder room in one segment.
        // Its ID may already be visible even though its simulated completion
        // is later than the second room's leftover production start.
        let max = 5;
        let uid = (1..2000)
            .find(|&uid| (1..=3).any(|rarity| pick_count(rarity, 0, 0, roll(uid, max + 1)) == 4))
            .expect("deterministic eligible fixture");
        let release = premium_release_times(uid, max, &[6], 10, 9, 20, 20).unwrap();
        assert_eq!(release, vec![0, 0]);
        assert_eq!(fit_long_orders(&[(1, 1); 2], 0, None, 9, 2, 5, Some(&release)), Some(1));
        assert_eq!(fit_long_orders(&[(1, 1); 2], 0, None, 9, 2, 5, Some(&[0, 6])), Some(0));
    }

    #[test]
    fn only_positive_partial_work_at_the_anchored_opening_is_committed() {
        assert!(committed_opening_work(Some(12), Some(12), 12, 3.5, 8));
        assert!(committed_opening_work(Some(12), Some(17), 12, 3.5, 8));
        assert!(!committed_opening_work(Some(12), Some(12), 12, 0.0, 8));
        assert!(!committed_opening_work(Some(12), Some(12), 12, 8.0, 8));
        assert!(!committed_opening_work(Some(11), Some(12), 12, 3.5, 8));
        assert!(!committed_opening_work(Some(12), Some(11), 12, 3.5, 8));
    }

    #[test]
    fn two_visits_cannot_share_a_holder_if_the_opening_job_uses_the_slack() {
        let mut state = PlayerState::from_save_str(r#"{"building":{"rooms":{"TRADING":{"station":{
            "strategy":"O_GOLD","lastUpdateTime":10,"next":{"maxPoint":16560,"processPoint":7958.05}
        }}}}}"#).unwrap();
        crate::ext::ext_set_i64(&mut state, &["building", "elapsedThrough"], 10).unwrap();
        let bound = LongOrderBound {
            holder: 1,
            rates: vec![33302, 37597],
            full_orders: vec![5, 6],
            imported_clocks: 1,
            first_mint_candidates: None,
            max_orders: 13,
            speed: crate::room_speed::TradeRates { curve: vec![], base: 0, members: Default::default() },
            traits: Default::default(),
            shortest: 8640 * SCALE,
            long: 16560 * SCALE,
        };
        assert!(bound.cannot_keep_first_premium_station(&mut state, "station", 10, [28800; 2]));
        state.set_f64(&["building", "rooms", "TRADING", "station", "next", "processPoint"], 2779.25).unwrap();
        assert!(!bound.cannot_keep_first_premium_station(&mut state, "station", 10, [28800; 2]));
    }

    #[test]
    fn final_station_cap_counts_new_orders_separately_from_incoming_work() {
        let mut state = PlayerState::from_save_str(r#"{"building":{"rooms":{"TRADING":{"station":{
            "strategy":"O_GOLD","lastUpdateTime":10,"stock":[],
            "next":{"order":21,"maxPoint":20,"processPoint":10}
        }}}}}"#).unwrap();
        crate::ext::ext_set_i64(&mut state, &["building", "elapsedThrough"], 10).unwrap();
        let bound = LongOrderBound {
            holder: 1, rates: vec![SCALE; 2], full_orders: vec![2; 2],
            imported_clocks: 1, first_mint_candidates: None, max_orders: 6,
            speed: crate::room_speed::TradeRates {
                curve: vec![(SCALE, SCALE); 6], base: SCALE, members: Default::default(),
            },
            traits: Default::default(), shortest: 50 * SCALE, long: 100 * SCALE,
        };
        crate::ext::ext_set(&mut state, &pending_path("station"), json!({"instId":21})).unwrap();
        assert_eq!(bound.new_in_station(&mut state, "station", 10, 200), Some(1));
        assert_eq!(bound.new_in_station(&mut state, "station", 10, 210), Some(2));
        enable_fixed_orders(&mut state, 10).unwrap();
        crate::ext::ext_set(&mut state, &pending_path("station"), json!({"instId":21,"type":"O_GOLD"})).unwrap();
        assert_eq!(bound.required_locked_opening_work(&mut state, "station", 10), 10);
        assert_eq!(bound.required_locked_opening_work(&mut state, "station", 9), 0);
        state.set_i64(&["building","rooms","TRADING","station","next","processPoint"], 20).unwrap();
        assert_eq!(bound.required_locked_opening_work(&mut state, "station", 10), 0);
        state.set_i64(&["building","rooms","TRADING","station","next","processPoint"], 10).unwrap();
        crate::ext::ext_set(&mut state, &pending_path("station"), json!({"instId":22,"type":"O_GOLD"})).unwrap();
        assert_eq!(bound.required_locked_opening_work(&mut state, "station", 10), 0);
        assert_eq!(bound.new_in_station(&mut state, "station", 10, 200), None);
        let mut bound = bound;
        bound.speed.members = [(1, 0), (2, SCALE), (3, 0)].into();
        assert_eq!(bound.crew_new_long_cap(&[1], &[1, 3], 0.0, 150), Some(1));
        assert_eq!(bound.crew_new_long_cap(&[1, 2], &[1, 3], 0.0, 150), Some(3));
        assert_eq!(bound.crew_new_long_cap(&[1], &[1, 2], 0.0, 150), Some(3));
        assert_eq!(bound.crew_new_long_cap(&[1], &[1, 3], 1.0, 150), Some(3));
        assert_eq!(bound.crew_new_long_cap(&[1], &[99], 0.0, 150), None);
        assert_eq!(bound.crew_new_long_cap_after_incoming(&[1], &[1, 3], 0.0, 150, 60), Some(0));
        assert_eq!(bound.crew_new_long_cap_after_incoming(&[1], &[1, 3], 0.0, 150, 10), Some(1));
        assert_eq!(bound.crew_new_long_cap_after_incoming(&[1, 2], &[1, 3], 0.0, 150, 60), Some(2));
        assert_eq!(bound.strongest_relaxed_holder_crew([1, 2, 2, 3]), Some(vec![1,2,3]));
        assert_eq!(bound.strongest_relaxed_holder_crew([1, 3]), Some(vec![1,3]));
        assert_eq!(bound.strongest_relaxed_holder_crew([2, 3]), None);
        assert_eq!(bound.strongest_relaxed_holder_crew([1, 99]), None);
    }

    #[test]
    fn gross_trade_work_keeps_whole_jobs() {
        let jobs = [(8, 1000), (12, 2000), (16, 2250)];
        for work in 0..180 {
            let mut reference = 0;
            for a in 0..=work/8 {
                for b in 0..=work/12 {
                    for c in 0..=work/16 {
                        if a*8+b*12+c*16 <= work {
                            reference = reference.max(a*1000+b*2000+c*2250);
                        }
                    }
                }
            }
            assert_eq!(packed_order_cash(work, &jobs), Some(reference), "work={work}");
        }
        assert_eq!(packed_order_cash(11, &jobs), Some(1000)); // fractional bound: 1833
        assert_eq!(packed_order_cash(1_200_000, &jobs), Some(200_000_000));
        assert_eq!(packed_order_cash(-1, &jobs), None);
    }
}