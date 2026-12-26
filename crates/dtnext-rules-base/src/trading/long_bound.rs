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

/// 同一分段内，后遍历的站能使用前站在较晚模拟时刻写出的订单号。
/// 因此整段只限制总数，段内只用暖机时间限制各编号的资格。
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

/// 共享排班上界只约束使用它的站，其他站可各自沿用完整的历史速率。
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

/// 每站允许一笔跨班订单免计工时。其余新溢价单须付完整长单工时，普通单至少付最短工时。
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

/// 最多三座贸易站。每个站点子集的工时预算都必须能由互不重复的最终成员满足。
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
                // 每站开场已有未完成订单。只换班一次时，唯一的长单技能持有者不能在两站开新单。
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
    let saved = state.get_i64_or_zero(&["building", "chars", key, "warmupSec"]).max(0);
    let anchor = state.get_i64(&["building", "chars", key, "warmupTs"]).unwrap_or(start);
    saved.saturating_add(start.saturating_sub(anchor).max(0))
}

/// 交付前库存只增不减。每笔都允许换成该库存下最快的队伍，并向下取整工时。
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

/// 交付可能清空库存而未覆盖旧速率，因此低库存也能沿用没有长单持有者的高效班组速率。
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

/// 交付能降低当前库存，却不会降低已达到的库存峰值。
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

/// 保留的速率只能来自此前班次可达到的库存。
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

/// 位序依次为未暖机、单 α、双 α 和单 β。上界允许被其他技能压制的组合。
fn earliest_legacy_premium_mode(mask: u8, alpha: [i64; 2], beta: i64) -> i64 {
    [0, alpha[0], alpha[1], beta].into_iter().enumerate()
        .filter(|(i, _)| mask & (1 << i) != 0).map(|(_, when)| when)
        .min().unwrap_or(i64::MAX)
}

/// 估算时另两个工位可取同一份上界，实际排班仍须区分干员。
#[derive(Clone, Copy, Default, Eq, PartialEq, Ord, PartialOrd)]
struct WarmSeat {
    roles: u8,
    gain: i64,
    stock_gain: [i64; 2],
    head: i64,
}

/// 保留实际干员 ID，已占用的工位可据此排除相应暖机组合。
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

/// 仅在已确认自然同步时使用。每站首单按剩余工时计，后续至少支付最短单工时。
/// 同秒完成的订单并列，不为编号指定所属站。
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
        let saved = ((1.0 + old.max(0.0)) * SCALE as f64).ceil() as i64;
        let stock_teams = self.stock_gains(initial).zip(self.stock_gains(chosen))
            .map(|(before, after)| (base.min(self.speed.base), before, after));
        self.orders_for_stock_windows(clock, slot, rate, Some(saved), stock_teams, WarmSeat::windows(team), needs_boundary_lock)
    }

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

    /// 估算整笔新长单数时免计跨班单、暖机和普通单工时。
    pub fn crew_new_long_cap(&self, initial: &[i64], chosen: &[i64], old: f64, seconds: i64) -> Option<i64> {
        self.crew_new_long_cap_after_incoming(initial, chosen, old, seconds, 0)
    }

    /// 只有本班起点能唯一匹配且已有部分进度的锁单才不可替换。
    pub fn required_locked_opening_work(&self, state: &mut PlayerState, slot: &str, start: i64) -> i64 {
        if crate::accrue::building_clock(state) != Some(start) || !has_blocking_opening_lock(state, slot, start) {
            return 0;
        }
        let Some(room) = state.get(&["building", "rooms", "TRADING", slot]) else { return 0; };
        let Some(max) = room["next"]["maxPoint"].as_i64() else { return 0; };
        room["next"]["processPoint"].as_f64().filter(|point| *point < max as f64)
            .map(|point| point.floor() as i64).unwrap_or(0)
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
            crate::room_speed::long_order_rate_bound(package, state, &slots, roster.holder, limit)?;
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
