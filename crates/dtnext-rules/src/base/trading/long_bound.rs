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
    eligibility_for_mints(uid, opening_max, minted, alpha_at, beta_at)
}

fn eligibility_for_mints(uid: i64, opening_max: i64, minted: usize, alpha_at: i64, beta_at: i64) -> Option<Vec<i64>> {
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

/// Upper bound on simultaneous work: for every subset of stations that
/// actually benefits from the roster bound, seat only distinct workers.
/// All remaining stations independently retain their complete history rate.
fn joint_trade_rate(speed: &crate::room_speed::TradeRates, historic: &[i64]) -> Option<i128> {
    if historic.is_empty() || historic.len() > 8 || speed.base <= 0 { return None; }
    let mut gains: Vec<_> = speed.members.values().copied().collect();
    if gains.iter().any(|&g| g < 0) { return None; }
    gains.sort_unstable_by(|a, b| b.cmp(a));
    let mut cumulative = vec![0_i128];
    for gain in gains { cumulative.push(cumulative.last()?.checked_add(i128::from(gain))?); }
    let independent = i128::from(speed.curve.iter().map(|&(rate, _)| rate).max()?);
    let mut best = 0;
    for mask in 0..(1_usize << historic.len()) {
        let fresh = mask.count_ones() as usize;
        let old: i128 = historic.iter().enumerate().filter(|(pos, _)| mask & (1 << pos) == 0)
            .map(|(_, &rate)| i128::from(rate)).sum();
        let roster = i128::from(speed.base) * fresh as i128
            + cumulative[(3 * fresh).min(cumulative.len() - 1)];
        let priced = if fresh == 0 { 0 } else { i128::from(speed.fresh_team_caps[fresh - 1]) };
        best = best.max(old + roster.min(independent * fresh as i128).min(priced));
    }
    // One extra scaled unit per station-second favors the schedule.
    Some(best + historic.len() as i128)
}

/// Restrict whole-visit mint counts, never intra-segment ID timestamps.
/// Every completed new premium costs its full long order, and every other
/// mint except at most one incoming job per station costs a full shortest
/// order. Those incoming jobs are deliberately free in this lower bound.
fn max_mints_with_premiums(
    seconds: i64, rate: i128, stations: usize, shortest: i64, long: i64, premiums: i64, cap: usize,
) -> Option<usize> {
    if seconds < 0 || rate <= 0 || shortest <= 0 || long < shortest || premiums < 0 { return None; }
    let available = i128::from(seconds).checked_mul(rate)?;
    // One scaled unit per completion also covers the stable-points epsilon.
    let long = long.saturating_sub(1).max(1);
    let shortest = shortest.saturating_sub(1).max(1);
    let room = available.checked_sub(i128::from(premiums) * i128::from(long))?;
    if room < 0 { return Some(0); }
    let total = usize::try_from(room.checked_div(i128::from(shortest))?).ok()?
        .saturating_add(stations).saturating_add(usize::try_from(premiums).ok()?);
    Some(total.min(cap))
}

/// Joint whole-order boxes for up to three anchored trade rooms. For each
/// total of newly completed premiums, keep the largest mint count that pays
/// every room subset's work with physically distinct final crew.
fn boxed_visit_mint_cap(
    speed: &crate::room_speed::TradeRates,
    // (historic rate, remaining locked work in scaled units, free storage)
    boxes: &[(i64, i64, usize)], seconds: i64, shortest: i64, long: i64,
    premiums: i64, cap: usize,
) -> Option<usize> {
    let n = boxes.len();
    if !(1..=3).contains(&n) || seconds <= 0 || shortest <= 1 || long < shortest || premiums < 0
        || boxes.iter().any(|&(_, work, slots)| work < 0 || slots > 24)
    { return None; }
    let subsets = 1_usize << n;
    let mut capacity = vec![0_i128; subsets];
    for (mask, amount) in capacity.iter_mut().enumerate().skip(1) {
        let history: Vec<_> = boxes.iter().enumerate().filter(|(j, _)| mask & (1 << j) != 0)
            .map(|(_, &(rate, _, _))| rate).collect();
        *amount = joint_trade_rate(speed, &history)?.checked_mul(i128::from(seconds))?;
    }
    let mut choices = Vec::with_capacity(n);
    for (j, &(_, opening, space)) in boxes.iter().enumerate() {
        let mut items = vec![(0_usize, 0_i64, 0_i128)];
        for loaded in 1..=space.min(cap) {
            for long_count in 0..=(loaded as i64 - 1).min(premiums) {
                let ordinary = loaded as i64 - 1 - long_count;
                let work = i128::from(opening) + i128::from(shortest - 1) * i128::from(ordinary)
                    + i128::from(long - 1) * i128::from(long_count);
                if work <= capacity[1 << j] {
                    items.push((loaded, long_count, work));
                }
            }
        }
        choices.push(items);
    }
    // Width is capped; missing/unsupported inputs keep the simpler bound.
    let mut best = 0;
    let sentinel = [(0_usize, 0_i64, 0_i128)];
    let lane = |i| choices.get(i).map(Vec::as_slice).unwrap_or(&sentinel);
    for &(a, p, u) in lane(0) {
        for &(b, q, v) in lane(1) {
            if a + b > cap || (n > 1 && u + v > capacity[3]) { continue; }
            for &(c, r, w) in lane(2) {
                if p + q + r != premiums || a + b + c > cap || a + b + c <= best { continue; }
                // Anchored unfinished orders existed in every room before
                // staffing. The only premium holder cannot start newly
                // numbered orders at two sites after that one staffing.
                if usize::from(p > 0) + usize::from(q > 0) + usize::from(r > 0) > 1 { continue; }
                if n > 2 && (u + w > capacity[5] || v + w > capacity[6] || u + v + w > capacity[7]) {
                    continue;
                }
                best = a + b + c;
            }
        }
    }
    Some(best)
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
    fit_long_orders_with_tail(curve, opening_stock_max, opening_times, seconds, shortest, long, release_times, false)
}

/// A freshly minted carry need not be completed in this visit. Give
/// it zero work and allow locking even at the branch's highest stock.
fn fit_long_orders_with_tail(
    curve: &[(i64, i64)], opening_stock_max: usize, opening_times: Option<&[i64]>,
    seconds: i64, shortest: i64, long: i64, release_times: Option<&[i64]>, carry: bool,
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
                let extra_ready = release_times.map_or(0, |times| *times.get(added + 2).unwrap_or(&i64::MAX));
                if long_end <= seconds && (!carry || extra_ready <= seconds) {
                    best = best.max(added + 1);
                }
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
    speed: crate::room_speed::TradeRates,
    traits: std::collections::BTreeMap<i64, TradeOrderTraits>,
    warmup_roles: std::collections::BTreeMap<i64, u8>,
    shortest: i64,
    long: i64,
}

/// A paid visit can empty the queue without successfully overwriting the
/// previous projection. A later station may therefore combine low stock
/// and a high historical rate, even one written by a crew without the
/// premium holder. Do not couple that rate to the current stock here.
fn future_whole_order_upper(curve: &[(i64, i64)], seconds: i64, long: i64) -> Option<(i64, i64)> {
    if seconds <= 0 || long <= 1 { return None; }
    let rate = curve.iter().map(|&(any, with_holder)| any.max(with_holder)).max()?.checked_add(1)?;
    if rate <= 0 { return None; }
    let work = i128::from(rate).checked_mul(i128::from(seconds))?;
    let slots = i128::try_from(curve.len().checked_sub(1)?).ok()?;
    let full = i64::try_from((work / i128::from(long - 1)).min(slots)).ok()?;
    Some((rate, full))
}

fn stock_rate_prefix(curve: &[(i64, i64)]) -> Option<Vec<i64>> {
    let mut peak = 0_i64;
    let mut prefix = Vec::with_capacity(curve.len());
    for &(any, with_holder) in curve {
        if any <= 0 || with_holder <= 0 { return None; }
        peak = peak.max(any).max(with_holder);
        prefix.push(peak.checked_add(1)?);
    }
    (!prefix.is_empty()).then_some(prefix)
}

/// Before each visit, either the previously retained rate or a fresh
/// projection is possible. Any intervening sale can reduce actual
/// stock, but it cannot raise the highest stock already visited.
fn history_stock_after_visit(prefix: &[i64], prior: usize, seconds: i64, shortest: i64) -> Option<usize> {
    if seconds <= 0 || shortest <= 1 { return None; }
    let inherited = *prefix.get(prior)?;
    let limit = prefix.len().checked_sub(1)?;
    // Gift this period's incoming order even if it requires real work.
    let mut stock = prior.checked_add(1)?.min(limit);
    let mut left = seconds;
    while stock < limit {
        let needed = (shortest - 1).checked_div(inherited.max(*prefix.get(stock)?))?;
        if needed > left { break; }
        left = left.checked_sub(needed)?;
        stock += 1;
    }
    Some(stock)
}

/// Low present stock must coexist with a possibly high retained rate.
/// The separate historical stock bound rules out retaining projections
/// from an inventory that no earlier visit could have reached.
fn fit_future_orders_with_history(
    prefix: &[i64], prior: usize, seconds: i64, shortest: i64, long: i64,
) -> Option<i64> {
    let inherited = *prefix.get(prior)?;
    let limit = prefix.len().checked_sub(1)?;
    let opening = prior.checked_add(1)?.min(limit);
    let curve = prefix.iter().map(|&rate| {
        let any = rate.max(inherited);
        (any, any)
    }).collect::<Vec<_>>();
    fit_long_orders(&curve, opening, None, seconds, shortest.checked_sub(1)?, long.checked_sub(1)?, None)
}

/// Ordinal mode bits: no warmup, one alpha, two alpha, one beta.
/// Allow every warmed subset (even one suppressed by another buff).
fn earliest_legacy_premium_mode(mask: u8, alpha: [i64; 2], beta: i64) -> i64 {
    [0, alpha[0], alpha[1], beta].into_iter().enumerate()
        .filter(|(i, _)| mask & (1 << i) != 0).map(|(_, when)| when)
        .min().unwrap_or(i64::MAX)
}

/// Each entry is a necessary upper signature for the relaxed calculation,
/// not an equivalence of playable operators or a replacement in a witness.
/// Both of the other seats may optimistically take the same signature.
#[derive(Clone, Copy, Default, Eq, PartialEq, Ord, PartialOrd)]
struct WarmSeat {
    roles: u8,
    gain: i64,
    stock_gain: [i64; 2],
    head: i64,
}

/// Permissive, station-anchored warmup profiles, not a quotient of the
/// actual eligible staff or proof cursor. Every profile retains its IDs
/// so prefix occupancy can invalidate that profile.
pub struct CrewSeatCatalog {
    slot: String,
    clock: CrewOrderClock,
    saved_rate: i64,
    historical_rate: Option<i64>,
    initial_stock_gain: [i64; 2],
    by_profile: [BTreeMap<WarmSeat, Vec<i64>>; 3],
    by_staff: [BTreeMap<i64, WarmSeat>; 3],
    // Memoize only this station's fixed nominal rate/warmup theorem,
    // never a search state or proof about operators' identities.
    job_caps: std::cell::RefCell<BTreeMap<(i64, i64, [i64; 2], i64, [i64; 2], bool), Option<i64>>>,
}

impl WarmSeat {
    fn coverage(self, other: Self) -> bool {
        self.roles == other.roles && self.gain >= other.gain && self.head >= other.head
            && self.stock_gain.into_iter().zip(other.stock_gain).all(|(a, b)| a >= b)
    }

    fn windows(team: [Self; 3]) -> ([i64; 2], i64) {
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
    uid: i64,
    opening_max: i64,
    mint_cap: usize,
    limit: usize,
    start: i64,
    seconds: i64,
    stations: std::collections::BTreeMap<String, (usize, i64)>,
    synchronized: Option<Vec<i64>>,
    required_legacy_mode: Option<(String, u8)>,
}

/// A lower mint-time envelope, used *only* under the verified natural
/// synchronization invariant. Every station's first completion needs its
/// bounded opening work, and later completions must pay a full short job.
/// Ties are simultaneous: no ordinal is mapped to any station.
fn synchronized_mint_times(first: &[i64], cycle: i64, seconds: i64) -> Option<Vec<i64>> {
    if cycle <= 0 || seconds <= 0 || first.is_empty() { return None; }
    let mut schedule = Vec::new();
    for &ready in first {
        let mut t = ready.max(0);
        while t <= seconds {
            if schedule.len() == 512 { return None; }
            schedule.push(t);
            t = t.checked_add(cycle)?;
        }
    }
    schedule.sort_unstable();
    Some(schedule)
}

/// Each station contributes a separate lower envelope. Sorting only
/// their union bounds the global order numbers; it gives no station
/// ownership or reorders events at the same second.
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
fn apply_mint_barriers(uid: i64, opening_max: i64, times: &[i64], mint_cap: usize,
    alpha: [i64; 2], beta: i64,
) -> Option<Vec<i64>> {
    let mut ready = Vec::new();
    for (i, &at) in times.iter().take(mint_cap).enumerate() {
        let value = roll(uid, opening_max.checked_add(i64::try_from(i + 1).ok()?)?);
        let base = (1..=3).any(|rarity| pick_count(rarity, 0, 0, value) == 4);
        let a1 = if pick_count(3, 1, 0, value) == 4 { alpha[0] } else { i64::MAX };
        let a2 = if pick_count(3, 2, 0, value) == 4 { alpha[1] } else { i64::MAX };
        let b = if pick_count(3, 0, 1, value) == 4 { beta } else { i64::MAX };
        let qualified = if base { 0 } else { a1.min(a2).min(b) };
        ready.push(at.max(qualified));
    }
    ready.sort_unstable();
    ready.insert(0, 0);
    Some(ready)
}

fn crew_eligibility(
    uid: i64, max: i64, mint_cap: usize, alpha: [i64; 2], beta: i64,
) -> Option<Vec<i64>> {
    let mut ready = Vec::with_capacity(mint_cap.saturating_add(1));
    for i in 1..=mint_cap {
        let pick = roll(uid, max.checked_add(i64::try_from(i).ok()?)?);
        let a1 = if pick_count(3, 1, 0, pick) == 4 { alpha[0] } else { i64::MAX };
        let a2 = if pick_count(3, 2, 0, pick) == 4 { alpha[1] } else { i64::MAX };
        let b = if pick_count(3, 0, 1, pick) == 4 { beta } else { i64::MAX };
        ready.push(if (1..=3).any(|rarity| pick_count(rarity, 0, 0, pick) == 4) { 0 } else { a1.min(a2).min(b) });
    }
    ready.sort_unstable();
    ready.insert(0, 0);
    Some(ready)
}

impl LongOrderBound {
    fn ready_for_seat(&self, state: &mut PlayerState, slot: &str, seat: usize,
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

    fn orders_for_windows(&self, clock: &CrewOrderClock, slot: &str, rate: i64,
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
        let ready = if let Some(times) = &clock.synchronized {
            apply_mint_barriers(clock.uid, clock.opening_max, times, clock.mint_cap, alpha, beta)?
        } else { crew_eligibility(clock.uid, clock.opening_max, clock.mint_cap, alpha, beta)? };
        let mut times = vec![i64::MAX; clock.limit + 1];
        let ready_to_complete = clock.required_legacy_mode.as_ref()
            .filter(|(legacy, _)| legacy == slot)
            .map_or(0, |(_, modes)| earliest_legacy_premium_mode(*modes, alpha, beta));
        if ready_to_complete > clock.seconds { return Some(0); }
        // Work and warmup may elapse in parallel.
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
        let assigned = state.get(&["building","roomSlots",slot,"charInstIds"])?;
        let initial = assigned.as_array()?.iter().map(Value::as_i64).collect::<Option<Vec<_>>>()?;
        let old = state.get_f64(&["building","rooms","TRADING",slot,"buff","speed"]);
        let saved_rate = self.crew_peak(&initial, &[], old.unwrap_or_default())?;
        let historical_rate = old.filter(|v| v.is_finite()).map(|v| ((1.0 + v.max(0.0)) * SCALE as f64).ceil() as i64);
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

    fn partial_warm_holder_cap_using(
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

    /// Enumerate manufacturing-relevant identities that one sufficiently
    /// fast holder team would occupy. Preserve actual IDs for every
    /// overlapping worker; only workers irrelevant to all manufacturing
    /// domains may share a skyline. Unknown clocks, profiles or budget
    /// leave the join unapplied rather than removing any real team.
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
    /// Additional necessary center-seat restriction, with complete retained
    /// site speed and pre-assignment control base already in the bound.
    pub fn station_new_premiums_with_required_center(
        &self, clock: &CrewOrderClock, state: &mut PlayerState, slot: &str,
        need: i64, permitted: impl Fn(i64) -> bool, base: i64,
    ) -> Option<i64> {
        let catalog = self.crew_seat_catalog(clock, state, slot)?;
        self.partial_warm_holder_cap_using(clock, slot, &catalog, &[], need, permitted, base, false)
    }

    /// Optimistic maximum for one station and a proved set of possible
    /// final workers. Saved and prior crews retain their day-wide rate
    /// even if their members are now required elsewhere.
    pub fn possible_station_new_premiums(&self, clock: &CrewOrderClock, state: &mut PlayerState,
        slot: &str, old_cap: i64, permitted: impl Fn(i64) -> bool,
    ) -> Option<i64> {
        if !permitted(self.holder) { return Some(0); }
        // The catalogue variant intersects the same roster/warmup
        // relaxation with the globally valid per-stock capacity. Keep the
        // previous calculation if some optional profile cannot be proven.
        if let Some(catalog) = self.crew_seat_catalog(clock, state, slot) {
            if let Some(cap) = self.partial_warm_holder_cap(clock, slot, &catalog, &[], old_cap, &permitted) {
                return Some(cap);
            }
        }
        if !clock.stations.contains_key(slot) { return None; }
        let assigned = state.get(&["building","roomSlots",slot,"charInstIds"])?;
        let initial = assigned.as_array()?.iter().map(Value::as_i64).collect::<Option<Vec<_>>>()?;
        let old = state.get_f64(&["building","rooms","TRADING",slot,"buff","speed"]).unwrap_or_default();
        let saved_rate = self.crew_peak(&initial, &[], old)?;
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

    fn all_station_crew_ceiling(&self, state: &mut PlayerState, start: i64, seconds: i64, old_cap: i64,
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

    /// Capture known positive opening orders once per planning frame. No
    /// number is assigned within a segment by this clock; every ID in the
    /// whole-period prefix is available as soon as this crew could use its
    /// most favorable valid draw distribution.
    pub fn crew_order_clock(&self, state: &mut PlayerState, start: i64, seconds: i64) -> Option<CrewOrderClock> {
        if !fixed_orders_enabled(state) || !production_idle_enabled(state)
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
            if room["strategy"].as_str() != Some("O_GOLD") || room["lastUpdateTime"].as_i64()? < start { return None; }
            let orders = room["stock"].as_array()?;
            for order in orders {
                let id = order["instId"].as_i64()?;
                if id < 0 || !ids.insert(id) { return None; }
            }
            let next_id = room["next"]["order"].as_i64()?;
            if next_id < 0 || !ids.insert(next_id) { return None; }
            // The first completion in each room is free, even with an old
            // long order or no eligible workers. Later numbers need time
            // for another ordinary full order, and an empty stock position.
            mint_cap = mint_cap.checked_add((usize::try_from(seconds / cycle).ok()?.saturating_add(1))
                .min(limit.saturating_sub(orders.len())))?;
            let stock = orders.len();
            let max = room["next"]["maxPoint"].as_i64()?;
            let remaining = room["next"]["processPoint"].as_f64()?;
            if max <= 0 || !remaining.is_finite() { return None; }
            // Restrict both the imported and future jobs to the standard
            // normal-scale path where stable_points snaps tiny residuals to
            // zero before work_ratio could round a positive duration to zero.
            if !ORDER_SECONDS.iter().any(|&(_, normal)| normal == max)
                || remaining <= 1.0e-6 || remaining >= max as f64
            { may_synchronize = false; }
            first_mints.push(((remaining.floor() as i64).checked_mul(SCALE)?).min(self.shortest)
                .checked_div(fastest)?.saturating_sub(1).max(0));
            // A uniquely numbered positive remainder blocks replacement
            // even for a legacy unlocked job. prepare_fixed_orders only
            // creates a lock when progress exactly equals its max; changing
            // staffing doesn't reset positive work, and no time has elapsed.
            if committed_opening_work(Some(start), room["lastUpdateTime"].as_i64(), start, remaining, max) {
                stations.insert(slot.clone(), (stock, ((remaining.floor() as i64).checked_mul(SCALE)?)
                    .saturating_sub(1).max(0)));
            }
        }
        if mint_cap > 512 || stations.is_empty() { return None; }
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

    /// A fresh premium on the remaining unlocked legacy order still
    /// requires this visit's holder in this same station. Previously locked
    /// payout is deliberately excluded from this narrower conclusion.
    pub fn surviving_legacy_premium_room(
        &self, state: &mut PlayerState, start: i64, end: i64,
    ) -> Option<(&str, i64)> {
        let (id, terminal_start, terminal_end) = self.legacy_order_and_terminal_window?;
        let (slot, cap, _) = self.legacy_premium_terminal_cap.as_ref()?;
        if terminal_start != start || terminal_end != end || crate::accrue::building_clock(state) != Some(start)
            || self.first_synchronized_ids.is_none()
            || !fixed_orders_enabled(state) || !production_idle_enabled(state)
        { return None; }
        let room = state.get(&["building", "rooms", "TRADING", slot])?;
        let next = &room["next"];
        let point = next["processPoint"].as_f64()?;
        let max = next["maxPoint"].as_i64()?;
        if !ORDER_SECONDS.iter().any(|&(_, work)| work == max) { return None; }
        if room["strategy"].as_str() != Some("O_GOLD") || room["lastUpdateTime"].as_i64()? < start
            || !point.is_finite() || point <= 1.0e-6 || point >= max as f64
            || next["order"].as_i64() != Some(id) || trading_order_ids(state, slot).0 != id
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

    /// Condition the range of possible fresh IDs on the minimum number
    /// of already *completed* premiums. This reduces the number minted,
    /// never sets a wall-clock or a station for any global minted ID.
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
                let ids = state.get(&["building", "roomSlots", slot, "charInstIds"])?;
                let initial = ids.as_array()?.iter().map(Value::as_i64).collect::<Option<Vec<_>>>()?;
                let saved = state.get_f64(&["building","rooms","TRADING",slot,"buff","speed"])?;
                let retained = self.crew_peak(&initial, &[], saved)?;
                historical.push(retained);
                boxes.push((retained, incoming.min(self.shortest.saturating_sub(1)), clock.limit.saturating_sub(stock)));
            }
            // Give full historical projections even for now unavailable
            // workers. Only the simultaneous fresh crews compete for the
            // identities left after mandatory center and factory seats.
            let fresh = crate::room_speed::TradeRates {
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
    /// Only call once all same-time roster actions are done. If synchronized
    /// minting was already proved, per-room actual final crews may tighten
    /// or shorten that conservative global mint sequence.
    pub fn crew_order_clock_for_fixed_current_staff(
        &self, state: &mut PlayerState, start: i64, seconds: i64,
    ) -> Option<CrewOrderClock> {
        self.crew_order_clock_with_trade_rosters(state, start, seconds, None)
    }

    /// A fixed candidate for every Trade room lets us bound global ID mint
    /// times before applying unrelated support actions. During same-time
    /// reassignment a room can only retain a subset of its original or final
    /// team: it is assigned once and other rooms can only evict staff. The
    /// independent rate ceiling already grants every control arrangement.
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
                let ids = state.get(&["building","roomSlots",slot,"charInstIds"])?;
                let crew = ids.as_array()?.iter().map(Value::as_i64).collect::<Option<Vec<_>>>()?;
                let raw = state.get_f64(&["building","rooms","TRADING",slot,"buff","speed"])?;
                let chosen = match fixed {
                    Some(teams) => teams.iter().find(|(room, _)| room == slot)?.1.as_slice(),
                    None => &crew,
                };
                let rate = self.crew_peak(&crew, chosen, raw)?.checked_add(1)?;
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
    /// Use only this fixed trade crew's warmup skills. Keep saved warmup
    /// even after a move unless the timestamp and previous room/seat prove
    /// the reset. Existing pending work is charged separately, so all jobs
    /// counted here must have freshly minted IDs.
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
        let saved = ((1.0 + old.max(0.0)) * SCALE as f64).ceil() as i64;
        let stock_teams = self.stock_gains(initial).zip(self.stock_gains(chosen))
            .map(|(before, after)| (base.min(self.speed.base), before, after));
        self.orders_for_stock_windows(clock, slot, rate, Some(saved), stock_teams, WarmSeat::windows(team), needs_boundary_lock)
    }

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
        // The incoming job can run at a nonzero-stock rate. After a
        // previous settlement the still-stored rate may also have been
        // written at a higher stock, or before assigning the new holder.
        // Grant the greatest possible projection or the actual stored
        // rate throughout. Do not force a fresh holder-rate projection.
        let saved = room["buff"]["speed"].as_f64().unwrap_or(0.0);
        if !saved.is_finite() || duration < 0 { return None; }
        let old_rate = ((1.0 + saved.max(0.0)) * SCALE as f64).ceil() as i64;
        let peak = self.speed.curve.iter().map(|&(any, long)| any.max(long)).max()?;
        let retained = old_rate.max(peak).checked_add(1)?;
        let curve = vec![(retained, retained); self.speed.curve.len()];
        let mut opening = vec![i64::MAX; curve.len()];
        // Allow the stock level to stay unchanged or increase by one when
        // a nonempty queue can be relocked at the staffing boundary.
        let highest = if pending.is_some() || remaining < max as f64 {
            let next = (stock + 1).min(self.speed.curve.len() - 1);
            if stock == 0 || committed_opening_work(crate::accrue::building_clock(state),
                room["lastUpdateTime"].as_i64(), start, remaining, max)
            {
                let work = (remaining.floor() as i64).checked_mul(SCALE)?.saturating_sub(1).max(0);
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

    /// The general last-visit cap gives the opening job separately.
    /// To force a first-visit carry, also exclude earning that extra
    /// premium on a wholly new opening job in the terminal visit.
    pub fn last_whole_work_cannot_replace_carry(&self, seconds: i64) -> bool {
        let ([_, rate], [_, full]) = (self.rates.as_slice(), self.full_orders.as_slice()) else { return false; };
        if seconds <= 0 || *rate <= 0 || *full < 0 || self.long <= 1 { return false; }
        i128::from(seconds) * (i128::from(*rate) + 1)
            < (i128::from(*full) + 1) * (i128::from(self.long) - 1)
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

    fn stock_gains(&self, team: &[i64]) -> Option<[i64; 2]> {
        team.iter().copied().filter(|&id| id > 0).try_fold([0_i64; 2], |s, id| {
            let pair = self.speed.member_stock.get(&id).copied().or_else(|| self.speed.members.get(&id).map(|&gain| [gain, 0]))?;
            Some([s[0].checked_add(pair[0])?, s[1].checked_add(pair[1])?])
        })
    }

    fn crew_peak(&self, initial: &[i64], chosen: &[i64], old: f64) -> Option<i64> {
        self.crew_peak_using(initial, chosen, old, self.speed.base)
    }

    fn crew_peak_using(&self, initial: &[i64], chosen: &[i64], old: f64, base: i64) -> Option<i64> {
        if !old.is_finite() || initial.len() > 3 || chosen.len() > 3 { return None; }
        let speed = |ids: &[i64]| ids.iter().copied().filter(|&id| id > 0).try_fold(base, |sum, id| {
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

    /// A search ordering for a replayed incumbent only, never a restriction
    /// on proof candidates or an equivalence of operator identities.
    pub fn incumbent_candidate_key(&self, id: i64) -> (bool, bool, i64) {
        (id == self.holder, self.warmup_roles.get(&id).is_some_and(|&r| r != 0),
            self.speed.members.get(&id).copied().unwrap_or_default())
    }

    pub fn trade_candidates_known(&self, pool: &[i64]) -> bool {
        pool.iter().all(|id| *id <= 0 || self.speed.members.get(id).is_some_and(|g| *g >= 0))
    }

    /// For a fixed *partial* crew, admit every remaining eligible profile.
    /// A per-person gain is only an upper bound; concrete roles and all game
    /// identities continue to be checked by the original exact timeline.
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

    /// First visit uses the anchored shared roster relaxation. Later visits
    /// permit *every* room to retain even the global strongest history.
    pub fn total_trade_work_upper_bound(&self, durations: &[i64]) -> Option<i128> {
        if durations.iter().any(|&d| d <= 0) || durations.is_empty() { return None; }
        let first = self.first_rate_total?.checked_mul(i128::from(durations[0]))?;
        let future = i128::from(
            self.widest_historical_rate?.max(self.speed.curve.iter().map(|&(r, _)| r).max()?)
        ).checked_add(1)?.checked_mul(self.total_trade_rooms as i128)?;
        durations[1..].iter().try_fold(first, |total, &d| total.checked_add(future.checked_mul(i128::from(d))?))
    }

    /// Allow all visit work for new orders. The caller may omit the
    /// additional free startup when a positive, anchored, uniquely fixed
    /// opening order blocks replacement until timed work and is accounted
    /// separately in the available payout.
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
        let mut warmup_roles = std::collections::BTreeMap::new();
        for key in state.object_keys(&["troop", "chars"])? {
            let path = |field| ["troop", "chars", key.as_str(), field];
            let id = state.get_str(&path("charId"))?;
            let level = state.get_i64(&path("level")).unwrap_or(1);
            let phase = state.get_i64(&path("evolvePhase")).unwrap_or(0);
            let mut possible = TradeOrderTraits::default();
            let mut roles = 0_u8;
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
                if b.starts_with("trade_ord_wt&cost") {
                    if b.contains("[00") { roles |= 1; }
                    if b.contains("[01") { roles |= 2; beta = true; }
                }
            }
            let inst = key.parse::<i64>().ok()?;
            traits.insert(inst, possible);
            warmup_roles.insert(inst, roles);
        }
        let holder = holder?;
        let uid = state.get_i64(&status_path("uid")).unwrap_or_default();
        let mut initial = 0;
        let mut imported_clocks = 0;
        let mut legacy_location = None;
        let mut staffed = false;
        let mut first_orders = Vec::new();
        let mut first_mint_work = Vec::new();
        let mut opening_histories = Vec::new();
        let mut opening_locks = Vec::new();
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
            opening_histories.push((members.clone(), room["buff"]["speed"].as_f64().unwrap_or_default()));
            // A due or unworked opening clock may be reset when a
            // nonempty queue becomes temporarily full. Already consumed
            // work at the exact boundary instead keeps its positive remainder.
            let must_pay_incoming = stock.is_empty() || committed_opening_work(Some(opening_clock),
                room["lastUpdateTime"].as_i64(), start, remaining, max);
            opening_locks.push((stock.len(), committed_opening_work(Some(opening_clock),
                room["lastUpdateTime"].as_i64(), start, remaining, max), remaining));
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
                    // Grant any fixed-rarity variant as well as the room's
                    // ordinary distribution. The warmed distributions do
                    // not depend on room rarity.
                    let modes = u8::from((1..=3).any(|r| pick_count(r, 0, 0, value) > 3))
                        | (u8::from(pick_count(3, 1, 0, value) > 3) << 1)
                        | (u8::from(pick_count(3, 2, 0, value) > 3) << 2)
                        | (u8::from(pick_count(3, 0, 1, value) > 3) << 3);
                    legacy_location = Some((slot.clone(), stock.len(), room["buff"]["speed"].as_f64(), modes, pending));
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
        let warmup_at = (|| {
            let warmup = state.object_keys(&["building", "chars"])?.iter()
                .map(|key| possible_warmup_headstart(state, key, start)).max().unwrap_or(0);
            Some((WARMUP_ALPHA_SECONDS.saturating_sub(warmup).max(0),
                WARMUP_BETA_SECONDS.saturating_sub(warmup).max(0)))
        })();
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
            let (alpha, beta) = warmup_at?;
            premium_release_times(uid, *ids.last()?, &first,
                shortest.checked_div(fastest)?, durations[0], alpha, beta)
        })();
        let first_histories = (|| {
            if opening_clock != start { return None; }
            let histories: Vec<_> = opening_histories.iter().map(|(members, stored)| {
                if !stored.is_finite() || members.len() > 3 { return None; }
                let staffed = members.iter().copied().filter(|&id| id > 0).try_fold(speed.base,
                    |sum, id| sum.checked_add(*speed.members.get(&id)?))?;
                Some(staffed.max(((1.0 + stored.max(0.0)) * SCALE as f64).ceil() as i64))
            }).collect::<Option<_>>()?;
            Some(histories)
        })();
        let first_joint_rate = first_histories.as_deref().and_then(|history| joint_trade_rate(&speed, history));
        let boxes = (|| {
            let limit = usize::try_from(limit).ok()?;
            first_histories.as_ref()?.iter().zip(&opening_locks).map(|(&rate, &(stock, partial, remaining))| {
                // Only genuinely in-progress work at an anchored clock is required.
                if !partial || !remaining.is_finite() { return None; }
                let work = ((remaining.floor() as i64).checked_mul(SCALE)?).min(shortest).saturating_sub(1).max(0);
                Some((rate, work, limit.saturating_sub(stock)))
            }).collect::<Option<Vec<_>>>()
        })();
        let mut rates = Vec::new();
        let mut full_orders = Vec::new();
        let mut first_joint_mint_caps = None;
        let mut first_last_mint_test = None;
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
        let profiles = (consecutive_anchored_visits && opening_clock == start).then(|| stock_rate_prefix(curve)).flatten();
        let mut historical_stock = usize::try_from(initial).ok()
            .filter(|&n| profiles.as_ref().is_some_and(|p| n < p.len()));
        for (i, &duration) in durations.iter().enumerate() {
            if duration <= 0 {
                return None;
            }
            let trace = historical_stock.zip(profiles.as_deref());
            historical_stock = trace.and_then(|(prior, prefix)| history_stock_after_visit(prefix, prior, duration, shortest));
            if i > 0 {
                // If stock history is not established, allow the global
                // peak projection with an empty queue. At every boundary
                // partial work is still credited separately.
                let (rate, broad) = future_whole_order_upper(curve, duration, long)?;
                let full = trace.and_then(|(prior, prefix)| fit_future_orders_with_history(prefix, prior, duration, shortest, long))
                    .map_or(broad, |fit| fit.min(broad));
                rates.push(rate);
                full_orders.push(full);
                max_orders = max_orders.checked_add(full)?
                    .checked_add(i64::from(i + 1 < durations.len()))?;
                continue;
            }
            let opening_max = stock;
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
            let mut full = continuous.min(
                fit_long_orders(curve, opening_max, (i == 0).then_some(opening_times.as_slice()), duration, shortest, long,
                    if i == 0 { releases.as_deref() } else { None })
                    .unwrap_or(continuous),
            );
            if i == 0 {
                if let (Some(rate), Some(original), Some((alpha, beta))) = (first_joint_rate, &releases, warmup_at) {
                    while full > 0 {
                        let Some(mut mints) = max_mints_with_premiums(duration, rate, trade.len(), shortest, long,
                            full, original.len() - 1) else { break; };
                        if let Some(boxed) = boxes.as_ref().and_then(|boxes| boxed_visit_mint_cap(&speed, boxes,
                            duration, shortest, long, full, mints)) { mints = boxed; }
                        first_last_mint_test = Some((full, mints));
                        if first_joint_mint_caps.is_none() {
                            first_joint_mint_caps = Some([original.len() - 1, mints]);
                        }
                        if mints == original.len() - 1 { break; }
                        let Some(eligibility) = eligibility_for_mints(uid, *ids.last()?, mints, alpha, beta) else { break; };
                        let Some(fitted) = fit_long_orders(curve, opening_max, Some(&opening_times), duration,
                            shortest, long, Some(&eligibility)) else { break; };
                        if fitted >= full { break; }
                        full -= 1;
                    }
                }
            }
            full_orders.push(full);
            // 除了每次换班前可能留在原站的一笔未完锁单，其余新增溢价单都要在
            // 同一站完成全部工时。最后一次收货后锁定的单不再产生收益。
            max_orders = max_orders
                .checked_add(full)?
                .checked_add(i64::from(i + 1 < durations.len()))?;
        }
        let legacy = (|| {
            if !consecutive_anchored_visits || opening_clock != start || durations.len() != 2
                || imported_clocks != 1 || staffed { return None; }
            let (slot, stock, old, modes, order) = legacy_location?;
            let old = old?;
            if !old.is_finite() { return None; }
            let retained = (((1.0 + old.max(0.0)) * SCALE as f64).ceil() as i64).checked_add(1)?;
            let mut prefix = stock_rate_prefix(&speed.curve)?;
            prefix.iter_mut().for_each(|rate| *rate = (*rate).max(retained));
            let cap = fit_future_orders_with_history(&prefix, stock, durations[1], shortest, long)?;
            let terminal_start = start.checked_add(durations[0])?;
            Some(((slot, cap, modes), (order, terminal_start, terminal_start.checked_add(durations[1])?)))
        })();
        let (legacy_premium_terminal_cap, legacy_order_and_terminal_window) = legacy.unzip();
        let mut result = Self {
            holder,
            rates,
            full_orders,
            imported_clocks, legacy_premium_terminal_cap, legacy_order_and_terminal_window,
            first_mint_candidates: releases.as_ref().map(|times| times.len() - 1),
            first_joint_mint_caps,
            first_crew_premium_cap: None,
            first_synchronized_ids: None,
            first_rate_total: first_joint_rate,
            total_trade_rooms: trade.len(),
            widest_historical_rate: first_histories.as_ref().and_then(|room| room.iter().copied().max()),
            max_orders,
            speed,
            traits,
            warmup_roles,
            shortest,
            long,
        };
        if let Some(&old_full) = result.full_orders.first().filter(|&&full| full > 0) {
            result.first_synchronized_ids = result.crew_order_clock(state, start, durations[0])
                .and_then(|clock| clock.synchronized).map(|times| times.len());
            let conditional = first_last_mint_test.filter(|&(tested, _)| tested == old_full).map(|(_, cap)| cap);
            if let Some(crew_cap) = result.all_station_crew_ceiling(state, start, durations[0], old_full, conditional) {
                // With a ceiling conditional on attaining old_full, failing
                // to reach that count excludes only old_full, not all counts
                // above the DP's sub-target result under that assumption.
                let reduced = if conditional.is_some() && crew_cap < old_full { old_full - 1 }
                    else { old_full.min(crew_cap) };
                result.first_crew_premium_cap = Some(reduced);
                result.full_orders[0] = reduced;
                result.max_orders -= old_full - reduced;
            }
        }
        Some(result)
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchored_opening_locks_compete_for_the_last_storage_positions() {
        let speed = crate::room_speed::TradeRates {
            curve: vec![(23, 23)],
            base: 20,
            members: [(1, 3)].into(), member_stock: Default::default(), fresh_team_caps: [i64::MAX; 8],
        };
        assert_eq!(boxed_visit_mint_cap(&speed, &[(20, 4, 1), (20, 4, 1)], 1, 9, 13, 1, 8), Some(0));
        assert_eq!(boxed_visit_mint_cap(&speed, &[(20, 4, 2), (20, 4, 1)], 1, 9, 13, 1, 8), Some(3));
        assert_eq!(boxed_visit_mint_cap(&speed, &[(20, 4, 2), (20, 4, 2)], 2, 9, 13, 2, 8), Some(0));
        assert_eq!(boxed_visit_mint_cap(&speed, &[(20, 4, 3), (20, 4, 2)], 2, 9, 13, 2, 8), Some(5));
    }

    #[test]
    fn simultaneous_station_subset_can_bottleneck_despite_third_station_slack() {
        let speed = crate::room_speed::TradeRates {
            curve: vec![(11, 11)],
            base: 6,
            members: [(1, 5)].into(), member_stock: Default::default(), fresh_team_caps: [i64::MAX; 8],
        };
        // Sites A and B must each pay 10 to occupy their only slot.
        // With unique staff they can together pay at most 19; the third
        // site cannot take their jobs, even with its generous old rate.
        assert_eq!(boxed_visit_mint_cap(&speed, &[(6, 10, 1), (6, 10, 1), (40, 0, 0)], 1, 9, 13, 0, 8), Some(1));
        assert_eq!(boxed_visit_mint_cap(&speed, &[(6, 10, 1), (11, 10, 1), (40, 0, 0)], 1, 9, 13, 0, 8), Some(2));
    }


    #[test]
    fn stock_profile_dominance_must_not_erase_a_favorable_early_mode() {
        let early = WarmSeat { gain: 50, stock_gain: [50, 0], ..WarmSeat::default() };
        let late = WarmSeat { gain: 50, stock_gain: [0, 5], ..WarmSeat::default() };
        assert!(!late.coverage(early) && !early.coverage(late));
        let upper = WarmSeat { gain: 50, stock_gain: [50, 5], ..WarmSeat::default() };
        assert!(upper.coverage(early) && upper.coverage(late));
        for cap in 1_i64..=12 {
            for n in 0..=2 * cap {
                for c in 0..=10 {
                    for d in 0..=10 {
                        assert!(c*n + d*(cap-n).abs() <= c.max(d) * cap.max(2*n-1));
                    }
                }
            }
        }
    }

    #[test]
    fn low_stock_work_rates_can_cut_but_a_saved_high_rate_keeps_the_witness() {
        let fast = vec![(30_000, 30_000); 5];
        let mut stock = fast.clone();
        stock[1] = (10_000, 10_000);
        let opening = [i64::MAX, 0, i64::MAX, i64::MAX, i64::MAX];
        let fit = |rates: &[(i64, i64)]| fit_long_orders(rates, 1, Some(&opening), 11_000, 8640 * SCALE, 16560 * SCALE, None);
        assert_eq!(fit(&fast), Some(1));
        assert_eq!(fit(&stock), Some(0));
        stock[1].0 = stock[1].0.max(30_000);
        stock[1].1 = stock[1].1.max(30_000);
        assert_eq!(fit(&stock), Some(1));
    }

    #[test]
    fn exact_paid_work_respects_indivisible_orders_and_one_time_old_stock() {
        let plain = [
            PaidColumn { bars: 2, cash: 2, points: 8640, premium: 0 },
            PaidColumn { bars: 3, cash: 3, points: 12600, premium: 0 },
            PaidColumn { bars: 4, cash: 4, points: 16560, premium: 0 },
        ];
        assert_eq!(minimum_delivery_work(49, 49, 0, &[], &plain), Some(203400));
        let premium = [PaidColumn { bars: 2, cash: 10, points: 2, premium: 1 }];
        assert_eq!(minimum_delivery_work(4, 20, 1, &[], &premium), Some(i64::MAX));
        assert_eq!(minimum_delivery_work(4, 20, 2, &[], &premium), Some(4));
        assert_eq!(minimum_delivery_work(49, 49, 0, &[vec![PaidColumn { bars: 3, cash: 3, points: 0, premium: 0 }]], &plain), Some(190800));
        assert_eq!(minimum_delivery_work(3, 4, 0, &[vec![PaidColumn { bars: 1, cash: 2, points: 0, premium: 0 }]], &plain), Some(8640));
        assert_eq!(minimum_delivery_work(2, 4, 0, &[vec![PaidColumn { bars: 1, cash: 2, points: 0, premium: 0 }]], &plain), Some(i64::MAX));
    }

    #[test]
    fn visit_mint_bound_cannot_clone_a_unique_high_rate_worker() {
        let rates = crate::room_speed::TradeRates {
            curve: vec![(11, 11)],
            base: 6,
            members: [(1, 5), (2, 0)].into(), member_stock: Default::default(), fresh_team_caps: [i64::MAX; 8],
        };
        // Two separate rooms each claim the same +5 at peak. One choice of
        // teams cannot give both the extra five work points.
        assert_eq!(joint_trade_rate(&rates, &[6, 6]), Some(19));
        assert_eq!(joint_trade_rate(&rates, &[11, 6]), Some(24)); // retained historical boost is independent
        assert_eq!(joint_trade_rate(&rates, &[6; 9]), None);
        // Two opening jobs are free. After the long job paid 12, no
        // ordinary full job costs as little as the seven points left.
        assert_eq!(max_mints_with_premiums(1, 19, 2, 9, 13, 1, 8), Some(3));
        assert_eq!(max_mints_with_premiums(1, 24, 2, 9, 13, 1, 8), Some(4));
        assert_eq!(max_mints_with_premiums(1, 19, 2, 9, 13, 2, 8), Some(0));
    }

    #[test]
    fn fixed_staff_mint_bounds_keep_ties_and_the_last_exact_second() {
        let prior = [1,1,3,3,6,6,9,9];
        assert_eq!(fixed_staff_mint_times(&[(4,5),(4,5)],9,&prior), Some(vec![4,4,9,9]));
        assert_eq!(fixed_staff_mint_times(&[(4,5),(10,8)],10,&prior), Some(vec![4,9,10]));
        assert!(fixed_staff_mint_times(&[(4,0)],10,&prior).is_none());
    }

    #[test]    fn synchronized_mint_bounds_preserve_equal_time_permutations() {
        let schedule = synchronized_mint_times(&[3, 3, 7], 4, 9).unwrap();
        assert_eq!(schedule, [3, 3, 7, 7, 7]);
        let uid = 15;
        let from_barrier = apply_mint_barriers(uid, 4, &schedule, 5, [4, 9], 5).unwrap();
        for t in 0..=12 {
            let actual = schedule.iter().enumerate().filter(|&(i, &at)| {
                let value = roll(uid, 5 + i as i64);
                at <= t && ((1..=3).any(|rarity| pick_count(rarity, 0, 0, value) == 4)
                    || t >= 4 && pick_count(3, 1, 0, value) == 4
                    || t >= 9 && pick_count(3, 2, 0, value) == 4
                    || t >= 5 && pick_count(3, 0, 1, value) == 4)
            }).count();
            assert_eq!(from_barrier.iter().skip(1).filter(|&&r| r <= t).count(), actual);
        }
        assert!(synchronized_mint_times(&[1], 0, 100).is_none());
    }


    #[test]
    fn crew_clock_rejects_due_or_colliding_opening_orders() {
        let mut state = PlayerState::from_save_str(r#"{"building":{"rooms":{"TRADING":{
          "trade":{"strategy":"O_GOLD","lastUpdateTime":100,"stock":[],"next":{"order":10,"maxPoint":8640,"processPoint":300}}
        }}}}"#).unwrap();
        crate::ext::ext_set_i64(&mut state, &["building", "elapsedThrough"], 100).unwrap();
        enable_fixed_orders(&mut state, 100).unwrap();
        enable_production_idle(&mut state, 100).unwrap();
        crate::ext::ext_set(&mut state, &pending_path("trade"), json!({"instId":10,"type":"O_GOLD"})).unwrap();
        let mut bound = LongOrderBound {
            holder: 1, max_orders: 1, full_orders: vec![1], rates: vec![3 * SCALE],
            imported_clocks: 0, legacy_premium_terminal_cap: None, legacy_order_and_terminal_window: None, first_mint_candidates: None, first_joint_mint_caps: None, first_crew_premium_cap: None, first_synchronized_ids: None, first_rate_total: None, total_trade_rooms: 1, widest_historical_rate: None,
            speed: crate::room_speed::TradeRates {
                curve: vec![(3 * SCALE, 3 * SCALE); 13], base: 3 * SCALE, members: [(1, 0), (2, 0)].into(),
                member_stock: Default::default(), fresh_team_caps: [i64::MAX; 8],
            },
            traits: Default::default(), warmup_roles: [(1, 0), (2, 2)].into(),
            shortest: 8640 * SCALE, long: 16560 * SCALE,
        };
        assert_eq!(bound.pending_crew_cash_ceiling(&[], &[], 0.0, 0, 500, true, 0), Some(0));
        assert_eq!(bound.pending_crew_cash_ceiling(&[], &[], 0.0, 0, 500, false, 0), Some(2_000));
        let cash_timed = bound.pending_crew_cash_ceiling(&[], &[], 0.0, 10_000, 500, true, 0).unwrap();
        assert!(cash_timed > 0);
        assert_eq!(bound.pending_crew_cash_ceiling(&[], &[], 0.0, 10_000, 500, true, 30_001), Some(0));
        assert_eq!(bound.pending_crew_cash_ceiling(&[], &[], 0.0, 10_000, 500, false, 1), None);
        assert_eq!(bound.pending_crew_cash_ceiling(&[], &[], 0.0, 10_000, 500, false, 0), Some(cash_timed + 2_000));
        assert!(bound.trade_candidates_known(&[-1, 1, 2]));
        assert!(!bound.trade_candidates_known(&[-1, 1, 2, 99]));
        assert_eq!(bound.optimistic_holder_completion(&[1], 2, |id| id != 2), Some(vec![1, -1, -1]));
        assert_eq!(bound.optimistic_holder_completion(&[1], 2, |_| true), Some(vec![1, 2, -1]));
        assert_eq!(bound.optimistic_holder_completion(&[2], 2, |_| true), None);
        let clock = bound.crew_order_clock(&mut state, 100, 7200).unwrap();
        assert!(clock.synchronized.is_none()); // incomplete imported support tables
        assert!(bound.crew_seat_catalog(&clock, &mut state, "trade").is_none());
        state.set_value(&["building","roomSlots"], json!({"trade":{"roomId":"TRADING","charInstIds":[1]}})).unwrap();
        let catalog = bound.crew_seat_catalog(&clock, &mut state, "trade").unwrap();
        let exact = bound.crew_orders_at_most(&clock, &mut state, "trade", &[1], &[1, 2, -1], 0.0);
        let choices = [[1,-1,-1], [1,2,-1], [1,-1,2], [-1,1,-1], [2,1,-1],
            [-1,1,2], [-1,-1,1], [2,-1,1], [-1,2,1]];
        let expected = choices.into_iter().filter_map(|team| {
            let cap = bound.partial_warm_holder_cap(&clock, "trade", &catalog, &team, 1, |_| true)?;
            (cap >= 1).then(|| team.contains(&2).then_some(vec![2]).unwrap_or_default())
        }).collect::<BTreeSet<_>>();
        assert!(!expected.is_empty());
        let expected = if expected.contains(&vec![]) { [vec![]].into_iter().collect() } else { expected };
        assert_eq!(bound.opening_trade_factory_footprints(&clock, "trade", &catalog, 1, false, None, || false,
            |_| true, |id| id == 2), Some(expected));
        assert_eq!(bound.opening_trade_factory_footprints(&clock, "trade", &catalog, 1, false, None, || true,
            |_| true, |_| true), None);
        assert_eq!(bound.opening_trade_factory_footprints(&clock, "trade", &catalog, 1, false, None, || false,
            |id| id != 1, |_| true), Some(BTreeSet::new()));
        assert_eq!(bound.partial_warm_holder_cap(&clock, "trade", &catalog, &[1, 2, -1], 13, |_| false), exact);
        let available = bound.partial_warm_holder_cap(&clock, "trade", &catalog, &[1], 13, |id| id == 2).unwrap();
        let removed = bound.partial_warm_holder_cap(&clock, "trade", &catalog, &[1], 13, |_| false).unwrap();
        assert!(available >= removed && Some(available) >= exact);
        assert!(bound.partial_warm_holder_cap(&clock, "trade", &catalog, &[], 13, |_| true).unwrap() >= available);
        assert_eq!(bound.partial_warm_holder_cap(&clock, "trade", &catalog, &[], 13, |id| id != 1), Some(0));
        state.set_value(&["building","chars"], json!({})).unwrap();
        state.set_value(&["building","roomSlots"], json!({"trade":{"roomId":"TRADING"}})).unwrap();
        assert!(bound.crew_order_clock(&mut state, 100, 7200).unwrap().synchronized.is_some());
        state.set_f64(&["building","rooms","TRADING","trade","next","processPoint"], 1.0e-12).unwrap();
        assert!(bound.crew_order_clock(&mut state, 100, 7200).unwrap().synchronized.is_none());

        bound.legacy_premium_terminal_cap = Some(("trade".into(), 1, 0b1000));
        bound.legacy_order_and_terminal_window = Some((10, 100, 200));
        bound.first_synchronized_ids = Some(1);
        assert_eq!(bound.surviving_legacy_premium_room(&mut state, 100, 200), None);
        state.set_f64(&["building","rooms","TRADING","trade","next","processPoint"], 300.0).unwrap();
        assert_eq!(bound.surviving_legacy_premium_room(&mut state, 100, 200), None); // already locked
        crate::ext::ext_remove(&mut state, &pending_path("trade")).unwrap();
        assert_eq!(bound.surviving_legacy_premium_room(&mut state, 100, 200), Some(("trade", 1)));
        assert_eq!(bound.surviving_legacy_premium_room(&mut state, 100, 201), None);
        state.set_i64(&["building","rooms","TRADING","trade","next","order"], 11).unwrap();
        assert_eq!(bound.surviving_legacy_premium_room(&mut state, 100, 200), None);
        state.set_i64(&["building","rooms","TRADING","trade","next","order"], 10).unwrap();
        crate::ext::ext_set(&mut state, &pending_path("trade"), json!({"instId":10,"type":"O_GOLD"})).unwrap();
        state.set_i64(&["building","rooms","TRADING","trade","next","processPoint"], 300).unwrap();
        assert_eq!(clock.opening_max, 10);
        assert!(bound.crew_order_clock(&mut state, 101, 7200).is_none());
        let cold = bound.crew_orders_at_most(&clock, &mut state, "trade", &[1], &[1], 2.0).unwrap();
        let head = ["building", "chars", "2"];
        state.set_value(&head, json!({"warmupSlot":"trade","warmupSec":18000,"warmupTs":100})).unwrap();
        let warm = bound.crew_orders_at_most(&clock, &mut state, "trade", &[1, 2], &[1, 2], 2.0).unwrap();
        assert!(warm >= cold);
        state.set_value(&head, json!({"warmupSlot":"other","warmupSec":18000,"warmupTs":999})).unwrap();
        let future = bound.crew_orders_at_most(&clock, &mut state, "trade", &[1], &[1, 2], 2.0).unwrap();
        assert_eq!(future, warm);
        state.set_value(&["building","rooms","TRADING","trade","stock"], json!([{"instId":10}])).unwrap();
        assert!(bound.crew_order_clock(&mut state, 100, 7200).is_none());
        state.set_value(&["building","rooms","TRADING","trade","stock"], json!([])).unwrap();
        state.set_i64(&["building","rooms","TRADING","trade","next","processPoint"], 0).unwrap();
        assert!(bound.crew_order_clock(&mut state, 100, 7200).is_none());
    }


    #[test]
    fn selected_warmup_modes_never_borrow_a_missing_partner() {
        let uid = 77;
        let alpha = [5, 13];
        let beta = 23;
        let releases = crew_eligibility(uid, 10, 40, alpha, beta).unwrap();
        let cold = crew_eligibility(uid, 10, 40, [i64::MAX; 2], i64::MAX).unwrap();
        assert!(releases.iter().zip(&cold).all(|(with, without)| with <= without));
        for t in 0..=30 {
            let expected = (11..=50).filter(|&id| {
                let r = roll(uid, id);
                (1..=3).any(|rarity| pick_count(rarity, 0, 0, r) == 4)
                || t >= alpha[0] && pick_count(3, 1, 0, r) == 4
                || t >= alpha[1] && pick_count(3, 2, 0, r) == 4
                || t >= beta && pick_count(3, 0, 1, r) == 4
            }).count();
            assert_eq!(releases.iter().skip(1).filter(|&&ready| ready <= t).count(), expected);
        }
    }


    #[test]
    fn last_lock_can_be_free_and_exactly_at_the_visit_boundary() {
        let curve = [(1, 1); 3];
        assert_eq!(fit_long_orders(&curve, 0, None, 6, 2, 3, Some(&[0, 0, 0, 7])), Some(2));
        assert_eq!(fit_long_orders_with_tail(&curve, 0, None, 6, 2, 3, Some(&[0, 0, 0, 7]), true), Some(1));
        assert_eq!(fit_long_orders_with_tail(&curve, 0, None, 6, 2, 3, Some(&[0, 0, 0, 6]), true), Some(2));
        assert_eq!(fit_long_orders_with_tail(&curve, 0, None, 6, 2, 3, None, true), Some(2));
    }

    #[test]    fn a_new_premium_waits_for_an_eligible_warmup() {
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
            imported_clocks: 1, legacy_premium_terminal_cap: None, legacy_order_and_terminal_window: None,
            first_mint_candidates: None, first_joint_mint_caps: None, first_crew_premium_cap: None, first_synchronized_ids: None, first_rate_total: None, total_trade_rooms: 1, widest_historical_rate: None,
            max_orders: 13,
            speed: crate::room_speed::TradeRates { curve: vec![], base: 0, members: Default::default(), member_stock: Default::default(), fresh_team_caps: [i64::MAX; 8] },
            traits: Default::default(), warmup_roles: Default::default(),
            shortest: 8640 * SCALE,
            long: 16560 * SCALE,
        };
        assert!(bound.cannot_keep_first_premium_station(&mut state, "station", 10, [28800; 2]));
        assert!(bound.last_whole_work_cannot_replace_carry(28_800));
        assert!(!bound.last_whole_work_cannot_replace_carry(32_000));
        assert!(!bound.last_whole_work_cannot_replace_carry(0));
        state.set_f64(&["building", "rooms", "TRADING", "station", "next", "processPoint"], 2779.25).unwrap();
        assert!(!bound.cannot_keep_first_premium_station(&mut state, "station", 10, [28800; 2]));
    }

    #[test]
    fn fixed_trade_prefix_clock_keeps_the_saved_and_eviction_peaks() {
        let earliest = vec![0; 16];
        // A completion of a partially worked order can precede every
        // subsequent full cycle; this remains true in both trade rooms.
        let anchor = [(2, 5), (4, 8)];
        let upper = fixed_staff_mint_times(&anchor, 35, &earliest).unwrap();
        for eviction_before in [false, true] {
            for eviction_after in [false, true] {
                // Removing an original or final member cannot improve the
                // optimistic whole-station rate. Earlier saved speed may
                // remain, so unchanged times also have to stay admissible.
                let after = [
                    (2 + i64::from(eviction_before), 5 + i64::from(eviction_before)),
                    (4 + i64::from(eviction_after), 8 + i64::from(eviction_after)),
                ];
                let actual = fixed_staff_mint_times(&after, 35, &earliest).unwrap();
                assert!(actual.len() <= upper.len());
                assert!(upper.iter().zip(actual).all(|(&lo, got)| lo <= got));
            }
        }
    }

    #[test]
    fn mandatory_legacy_mode_allows_any_optimistic_warmed_subset() {
        assert_eq!(earliest_legacy_premium_mode(0b0001, [100, 200], 500), 0);
        assert_eq!(earliest_legacy_premium_mode(0b1100, [100, 200], 500), 200);
        assert_eq!(earliest_legacy_premium_mode(0b1000, [100, 200], i64::MAX), i64::MAX);
        assert_eq!(earliest_legacy_premium_mode(0b1010, [100, 200], 50), 50);
    }

    #[test]
    fn deferred_legacy_stock_cannot_borrow_growth_from_other_rooms() {
        let prefix = [2, 2, 3, 3, 5, 5, 6, 6, 8, 8];
        let deadline = 11;
        let low = fit_future_orders_with_history(&prefix, 0, deadline, 5, 9).unwrap();
        let high = fit_future_orders_with_history(&prefix, 5, deadline, 5, 9).unwrap();
        assert!(low < high);
        // A genuine saved peak can still coexist with the empty room.
        let saved: Vec<_> = prefix.into_iter().map(|rate| rate.max(8)).collect();
        assert!(fit_future_orders_with_history(&saved, 0, deadline, 5, 9).unwrap() >= high);
    }

    #[test]
    fn a_later_visit_can_use_an_emptied_queue_with_its_old_high_any_rate() {
        let curve = [(SCALE, SCALE), (4 * SCALE, SCALE), (2 * SCALE, SCALE), (SCALE, SCALE)];
        assert_eq!(future_whole_order_upper(&curve, 80, 100 * SCALE), Some((4 * SCALE + 1, 3)));
        assert_eq!(future_whole_order_upper(&curve[..2], 80, 100 * SCALE), Some((4 * SCALE + 1, 1)));
        assert_eq!(future_whole_order_upper(&curve, 0, 100 * SCALE), None);
    }

    #[test]
    fn a_future_visit_cannot_retain_a_projection_from_unreachable_stock() {
        let curve = [(SCALE, SCALE); 5].into_iter().chain([(4 * SCALE, SCALE)]).collect::<Vec<_>>();
        let prefix = stock_rate_prefix(&curve).unwrap();
        let prior = history_stock_after_visit(&prefix, 0, 100, 100 * SCALE).unwrap();
        assert_eq!(prior, 2);
        assert_eq!(future_whole_order_upper(&curve, 90, 100 * SCALE), Some((4 * SCALE + 1, 3)));
        assert_eq!(fit_future_orders_with_history(&prefix, prior, 90, 100 * SCALE, 100 * SCALE), Some(0));
        assert_eq!(history_stock_after_visit(&prefix, prefix.len(), 100, 100 * SCALE), None);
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
            imported_clocks: 1, legacy_premium_terminal_cap: None, legacy_order_and_terminal_window: None, first_mint_candidates: None, first_joint_mint_caps: None, first_crew_premium_cap: None, first_synchronized_ids: None, first_rate_total: None, total_trade_rooms: 1, widest_historical_rate: None, max_orders: 6,
            speed: crate::room_speed::TradeRates {
                curve: vec![(SCALE, SCALE); 6], base: SCALE, members: Default::default(), member_stock: Default::default(), fresh_team_caps: [i64::MAX; 8],
            },
            traits: Default::default(), warmup_roles: Default::default(), shortest: 50 * SCALE, long: 100 * SCALE,
        };
        crate::ext::ext_set(&mut state, &pending_path("station"), json!({"instId":21})).unwrap();
        assert_eq!(bound.new_in_station(&mut state, "station", 10, 200), Some(1));
        assert_eq!(bound.new_in_station(&mut state, "station", 10, 210), Some(2));
        // A retained speed can exceed the root curve even at the now
        // empty stock level after settlement. The next visit must not
        // charge its positive incoming order at the old zero-stock rate.
        state.set_f64(&["building","rooms","TRADING","station","buff","speed"], 2.0).unwrap();
        assert!(bound.new_in_station(&mut state, "station", 10, 75).is_some_and(|n| n >= 2));
        state.set_f64(&["building","rooms","TRADING","station","buff","speed"], 0.0).unwrap();
        state.set_value(&["building","rooms","TRADING","station","stock"], json!([{"instId":20}])).unwrap();
        let mut higher_stock = bound.speed.curve.clone();
        higher_stock[1].0 = 2 * SCALE;
        let mut bound = bound;
        let previous_curve = std::mem::replace(&mut bound.speed.curve, higher_stock);
        assert!(bound.new_in_station(&mut state, "station", 10, 106).is_some_and(|n| n >= 1));
        bound.speed.curve = previous_curve;
        state.set_value(&["building","rooms","TRADING","station","stock"], json!([])).unwrap();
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
