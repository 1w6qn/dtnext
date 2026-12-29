use super::packing::packed_order_cash;
use super::*;

#[derive(Clone, Copy, Debug)]
struct PaidColumn { bars: usize, cash: usize, points: i64, premium: usize }

fn minimum_delivery_work(
    bars: usize, target: usize, premiums: usize, preexisting: &[Vec<PaidColumn>], repeat: &[PaidColumn],
) -> Option<i64> {
    let width = target.checked_add(1)?;
    let levels = premiums.checked_add(1)?;
    let layers = width.checked_mul(levels)?;
    let slots = bars.checked_add(1)?.checked_mul(layers)?;
    if slots > 1_000_000 || repeat.iter().any(|v| v.bars == 0 || v.points < 0)
        || preexisting.iter().flatten().any(|v| v.points < 0)
    { return None; }
    let mut dp = vec![i64::MAX; slots];
    dp[0] = 0;
    let index = |bars: usize, cash: usize, used: usize| bars * layers + used * width + cash.min(target);
    for choices in preexisting {
        let mut next = dp.clone();
        for (i, &points) in dp.iter().enumerate().filter(|(_, w)| **w != i64::MAX) {
            for col in choices {
                let b = i / layers + col.bars;
                let p = (i / width) % levels + col.premium;
                if b > bars || p > premiums { continue; }
                let out = index(b, (i % width).saturating_add(col.cash), p);
                next[out] = next[out].min(points.saturating_add(col.points));
            }
        }
        dp = next;
    }
    for b in 0..=bars {
        for used in 0..=premiums {
            for cash in 0..=target {
                let points = dp[index(b, cash, used)];
                if points == i64::MAX { continue; }
                for col in repeat {
                    let next_b = b + col.bars;
                    let next_p = used + col.premium;
                    if next_b > bars || next_p > premiums { continue; }
                    let out = index(next_b, cash.saturating_add(col.cash), next_p);
                    dp[out] = dp[out].min(points.saturating_add(col.points));
                }
            }
        }
    }
    Some((0..=bars).flat_map(|b| (0..=premiums).map(move |p| index(b, target, p)))
        .map(|i| dp[i]).min().unwrap_or(i64::MAX))
}

impl LongOrderBound {
    /// 可能同时用于制造的干员必须保留实际 ID。时钟、候选或预算不明时跳过联合限制，以免漏掉可行班组。
    pub fn opening_trade_factory_footprints(
        &self, clock: &CrewOrderClock, slot: &str, catalog: &CrewSeatCatalog,
        need: i64, carry: bool, control_base: Option<i64>, mut deadline_spent: impl FnMut() -> bool,
        available: impl Fn(i64) -> bool, relevant: impl Fn(i64) -> bool,
    ) -> Option<BTreeSet<Vec<i64>>> {
        if need <= 0 || catalog.slot != slot || &catalog.clock != clock { return None; }
        if !available(self.holder) { return Some(BTreeSet::new()); }
        let choices = |seat: usize| -> Vec<(i64, WarmSeat)> {
            let mut exact = Vec::new();
            let mut others = vec![(0, WarmSeat::default())];
            for (&id, &profile) in &catalog.by_staff[seat] {
                if id == self.holder || !available(id) { continue; }
                if relevant(id) {
                    exact.push((id, profile));
                } else {
                    if others.iter().any(|&(_, known)| known.coverage(profile)) { continue; }
                    others.retain(|&(_, known)| !profile.coverage(known));
                    others.push((id, profile));
                }
            }
            exact.extend(others);
            exact
        };
        let seats = [choices(0), choices(1), choices(2)];
        let mut footprints = BTreeSet::new();
        let mut trials = 0_usize;
        for holder_seat in 0..3 {
            let a = (holder_seat + 1) % 3;
            let b = (holder_seat + 2) % 3;
            for &(one, _) in &seats[a] {
                for &(two, _) in &seats[b] {
                    if one > 0 && one == two && relevant(one) { continue; }
                    let mut reserved = [self.holder, one, two].into_iter()
                        .filter(|&id| id > 0 && relevant(id)).collect::<Vec<_>>();
                    reserved.sort_unstable();
                    if footprints.contains(&reserved) { continue; }
                    trials += 1;
                    if trials > 20_000 || deadline_spent() { return None; }
                    let mut team = [self.holder; 3];
                    team[a] = one;
                    team[b] = two;
                    if self.partial_warm_holder_cap_using(clock, slot, catalog, &team, need, &available, control_base.unwrap_or(self.speed.base), carry)? >= need {
                        if reserved.is_empty() {
                            // No manufacturing identity is needed. Other
                            // footprints cannot strengthen this relaxation.
                            return Some([reserved].into_iter().collect());
                        }
                        footprints.insert(reserved);
                    }
                }
            }
        }
        Some(footprints)
    }

    /// 中枢席位约束须保留整站历史速度和换班前的中枢加成。
    pub fn station_new_premiums_with_required_center(
        &self, clock: &CrewOrderClock, state: &mut PlayerState, slot: &str,
        need: i64, permitted: impl Fn(i64) -> bool, base: i64,
    ) -> Option<i64> {
        let catalog = self.crew_seat_catalog(clock, state, slot)?;
        self.partial_warm_holder_cap_using(clock, slot, &catalog, &[], need, permitted, base, false)
    }

    /// 旧班组的干员即使已被调往其他设施，原站仍可保留当天的历史速率。
    pub fn possible_station_new_premiums(&self, clock: &CrewOrderClock, state: &mut PlayerState,
        slot: &str, old_cap: i64, permitted: impl Fn(i64) -> bool,
    ) -> Option<i64> {
        if !permitted(self.holder) { return Some(0); }
        // 无法确认额外的库存限制时保留原上界。
        if let Some(catalog) = self.crew_seat_catalog(clock, state, slot) {
            if let Some(cap) = self.partial_warm_holder_cap(clock, slot, &catalog, &[], old_cap, &permitted) {
                return Some(cap);
            }
        }
        if !clock.stations.contains_key(slot) { return None; }
        let (initial, old) = assigned_crew(state, slot)?;
        let saved_rate = self.crew_peak(&initial, &[], old.unwrap_or_default())?;
        let mut seats: [Vec<WarmSeat>; 3] = std::array::from_fn(|_| vec![WarmSeat::default()]);
        for (&id, _) in self.speed.members.iter().filter(|(id, _)| **id > 0 && **id != self.holder && permitted(**id)) {
            for (seat, skyline) in seats.iter_mut().enumerate() {
                let signature = self.ready_for_seat(state, slot, seat, &initial, id, clock.start)?;
                if skyline.iter().any(|&old| old.coverage(signature)) { continue; }
                skyline.retain(|&old| !signature.coverage(old));
                skyline.push(signature);
                if skyline.len() > 32 { return None; }
            }
        }
        let mut best = 0;
        for holder_seat in 0..3 {
            let holder = self.ready_for_seat(state, slot, holder_seat, &initial, self.holder, clock.start)?;
            let a = (holder_seat + 1) % 3;
            let b = (holder_seat + 2) % 3;
            for &x in &seats[a] {
                for &y in &seats[b] {
                    let rate = self.speed.base.checked_add(holder.gain)?.checked_add(x.gain)?
                        .checked_add(y.gain)?.max(saved_rate).checked_add(1)?;
                    let jobs = self.orders_for_windows(clock, slot, rate, WarmSeat::windows([holder, x, y]))?;
                    best = best.max(jobs);
                    if best >= old_cap { return Some(old_cap); }
                }
            }
        }
        Some(best)
    }

    /// 未锁定的旧单要产生新溢价，本班长单持有者必须在该站。已锁定的收益不受此限制。
    pub fn surviving_legacy_premium_room(
        &self, state: &mut PlayerState, start: i64, end: i64,
    ) -> Option<(&str, i64)> {
        let (id, terminal_start, terminal_end) = self.legacy_order_and_terminal_window?;
        let (slot, cap, _) = self.legacy_premium_terminal_cap.as_ref()?;
        if terminal_start != start || terminal_end != end || crate::accrue::building_clock(state) != Some(start)
            || self.first_synchronized_ids.is_none()
            || !fixed_orders_enabled(state) || !PRODUCTION_IDLE.enabled(state)
        { return None; }
        let (pending, work) = GoldOpeningWork::current_order(state, slot, start)?;
        if pending != id || !work.standard_partial()
            || crate::ext::ext_get(state, &pending_path(slot)).is_some()
        { return None; }
        Some((slot.as_str(), *cap))
    }

    pub fn require_legacy_premium_mode(&self, clock: &mut CrewOrderClock) {
        if clock.synchronized.is_some() {
            if let Some((slot, _, mask)) = &self.legacy_premium_terminal_cap {
                clock.required_legacy_mode = Some((slot.clone(), *mask));
            }
        }
    }

    /// 判断是否必须从首班带入订单时，还要排除末班新开首单取得额外溢价的可能。
    pub fn last_whole_work_cannot_replace_carry(&self, seconds: i64) -> bool {
        let ([_, rate], [_, full]) = (self.rates.as_slice(), self.full_orders.as_slice()) else { return false; };
        if seconds <= 0 || *rate <= 0 || *full < 0 || self.long <= 1 { return false; }
        i128::from(seconds) * (i128::from(*rate) + 1)
            < (i128::from(*full) + 1) * (i128::from(self.long) - 1)
    }

    /// 若两班的全部溢价单和一笔跨班单都必需，同站还须有足够工时完成开场订单。
    pub fn cannot_keep_first_premium_station(
        &self, state: &mut PlayerState, slot: &str, start: i64, durations: [i64; 2],
    ) -> bool {
        let [a, b] = durations;
        let ([first_rate, last_rate], [first_orders, last_orders]) =
            (self.rates.as_slice(), self.full_orders.as_slice()) else { return false; };
        if a <= 0 || b <= 0 { return false; }
        let Some(room) = state.get(&["building", "rooms", "TRADING", slot]) else { return false; };
        let Some(work) = GoldOpeningWork::read(&room, start) else { return false; };
        if crate::accrue::building_clock(state) != Some(start) || !work.partial() { return false; }
        let count = i128::from(*first_orders) + i128::from(*last_orders) + 1;
        let need = count * i128::from(self.long) + i128::from(work.point.floor() as i64) * i128::from(SCALE);
        // Give a whole scaled unit per second for numeric error, in
        // addition to granting both periods their full independent peaks.
        let available = i128::from(a) * (i128::from(*first_rate) + 1)
            + i128::from(b) * (i128::from(*last_rate) + 1);
        need > available
    }

    /// 只有本班起点能唯一匹配且已有部分进度的锁单才不可替换。
    pub fn required_locked_opening_work(&self, state: &mut PlayerState, slot: &str, start: i64) -> i64 {
        if crate::accrue::building_clock(state) != Some(start) { return 0; }
        blocking_opening_order(state, slot, start)
            .filter(GoldOpeningWork::partial)
            .map_or(0, |work| work.point.floor() as i64)
    }

    /// 只扣除可确认的跨班工时，取整偏向放宽新单上界。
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
    pub fn paid_trade_work_lower_bound(
        &self, constants: TradingConstants, bars: i64, target: i64, historical: &[[i64; 3]], unlocked: usize,
    ) -> Option<i64> {
        // Locked ordinary, accelerated forced-two, legally enlarged breach,
        // and long orders all use this same fixed-order tariff. No Pepe,
        // Closure, changing strategies or non-gold proceeds are supported.
        if constants.gold_rate <= 0 || target <= 0 { return None; }
        let unit = (|| {
            let mut all = constants.gold_rate;
            for trait_ in self.traits.values() {
                let mut b = trait_.long_bonus.max(0);
                while b != 0 { (all, b) = (b, all % b); }
            }
            (all > 0).then_some(all)
        })()?;
        let column = |bars, cash: i64, work, premium| -> Option<PaidColumn> {
            if cash < 0 { return None; }
            // New tariff columns are exact multiples. Imported cash can
            // break that gcd; round such individual credits UP to the same
            // monetary unit, which only enlarges the relaxation.
            let cash = cash.checked_add(unit - 1)? / unit;
            Some(PaidColumn { bars: usize::try_from(bars).ok()?, cash: usize::try_from(cash).ok()?, points: work, premium })
        };
        let bonus = self.traits.values().map(|v| v.long_bonus.max(0)).max().unwrap_or(0);
        let law = self.traits.values().any(|v| v.law);
        let extra = if law { self.traits.values().map(|v| v.against_extra.max(0)).max().unwrap_or(0) } else { 0 };
        let mut repeat = Vec::new();
        for (count, seconds) in ORDER_SECONDS {
            let income = count.checked_mul(constants.gold_rate)?;
            repeat.push(column(count, income, seconds.checked_mul(SCALE)?.checked_sub(1)?, 0)?);
            if count == 4 {
                repeat.push(column(count, income.checked_add(bonus)?, seconds.checked_mul(SCALE)?.checked_sub(1)?, 1)?);
            } else if extra > 0 {
                // Include every smaller legal breach, even when particular
                // skill interactions couldn't actually attain it.
                if extra > 32 { return None; }
                for plus in 1..=extra {
                    let delivered = count.checked_add(plus)?;
                    let work = seconds.checked_mul(SCALE)?.checked_sub(1)?;
                    repeat.push(column(delivered, delivered.checked_mul(constants.gold_rate)?, work, 0)?);
                }
            }
        }
        let mut historical = historical.iter().map(|&[cost, cash, work]| Some(vec![column(cost, cash, work, 0)?]))
            .collect::<Option<Vec<_>>>()?;
        if unlocked > self.total_trade_rooms { return None; }
        let free_choice = repeat.iter().map(|col| PaidColumn { points: 0, ..*col }).collect::<Vec<_>>();
        historical.extend(std::iter::repeat_n(free_choice, unlocked));
        minimum_delivery_work(usize::try_from(bars).ok()?, usize::try_from(target.checked_add(unit - 1)? / unit).ok()?,
            usize::try_from(self.max_orders).ok()?, &historical, &repeat)
    }

    /// 首班共享排班限制，后续每站都允许保留全局历史峰值。
    pub fn total_trade_work_upper_bound(&self, durations: &[i64]) -> Option<i128> {
        if durations.iter().any(|&d| d <= 0) || durations.is_empty() { return None; }
        let first = self.first_rate_total?.checked_mul(i128::from(durations[0]))?;
        let future = i128::from(
            self.widest_historical_rate?.max(self.speed.curve.iter().map(|&(r, _)| r).max()?)
        ).checked_add(1)?.checked_mul(self.total_trade_rooms as i128)?;
        durations[1..].iter().try_fold(first, |total, &d| total.checked_add(future.checked_mul(i128::from(d))?))
    }

    /// 开场锁单唯一、已有进度且尚未完成时，若其收益已另计，调用方可省去额外的免费首单。
    pub fn pending_crew_cash_ceiling(&self, initial: &[i64], chosen: &[i64], old: f64, seconds: i64, price: i64,
        opening_lock_credited: bool, mandatory_incoming_work: i64,
    ) -> Option<i64> {
        if seconds < 0 || price <= 0 || mandatory_incoming_work < 0
            || (!opening_lock_credited && mandatory_incoming_work != 0)
        { return None; }
        let cap = self.crew_peak(initial, chosen, old)?;
        let mut law = false;
        let (mut extra, mut long) = (0_i64, 0_i64);
        for &id in chosen.iter().filter(|&&id| id > 0) {
            let traits = self.traits.get(&id)?;
            law |= traits.law;
            extra = extra.max(traits.against_extra);
            long = long.max(traits.long_bonus);
        }
        let available = (i128::from(seconds) * i128::from(cap.checked_add(1)?))
            .saturating_sub(i128::from(mandatory_incoming_work) * i128::from(SCALE)).max(0);
        let mut jobs = [(0_i128, 0_i128); 3];
        let order_types: &[(i64, i64); 3] = &ORDER_SECONDS;
        for (job, &(gold, work)) in jobs.iter_mut().zip(order_types) {
            let pay = if gold == 4 { gold.checked_mul(price)?.checked_add(long)? }
                else { gold.checked_add(if law { extra } else { 0 })?.checked_mul(price)? };
            // New, fully timed jobs can round tiny clock residues to zero.
            let points = work.checked_mul(SCALE)?.checked_sub(1)?;
            *job = (i128::from(points), i128::from(pay));
        }
        let cash = packed_order_cash(available, &jobs)?;
        if opening_lock_credited { return i64::try_from(cash).ok(); }
        let mut startup = 4_i64.checked_mul(price)?;
        for t in self.traits.values() {
            startup = startup.max(3_i64.checked_add(t.against_extra)?.checked_mul(price)?)
                .max(4_i64.checked_mul(price)?.checked_add(t.long_bonus)?);
        }
        i64::try_from(cash + i128::from(startup)).ok()
    }
}
