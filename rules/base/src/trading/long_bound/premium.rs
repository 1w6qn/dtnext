use super::packing::earliest_premium;
use super::*;

/// 同一分段内，后遍历的站能使用前站在较晚模拟时刻写出的订单号。
/// 因此整段只限制总数，段内只用暖机时间限制各编号的资格。
pub(super) fn premium_release_times(
    uid: i64, opening_max: i64, first_ready: &[i64], cycle: i64,
    seconds: i64, alpha_at: i64, beta_at: i64,
) -> Option<Vec<i64>> {
    if opening_max < 0 { return None; }
    let minted = for_each_mint(first_ready, cycle, seconds, |_| {})?;
    eligibility_for_mints(uid, opening_max, minted, [alpha_at; 2], beta_at, None)
}

pub(super) fn for_each_mint(first: &[i64], cycle: i64, seconds: i64, mut emit: impl FnMut(i64)) -> Option<usize> {
    if cycle <= 0 || seconds < 0 { return None; }
    let mut minted = 0;
    for &ready in first {
        let mut at = ready.max(0);
        while at <= seconds {
            if minted == 512 { return None; }
            emit(at);
            minted += 1;
            at = at.checked_add(cycle)?;
        }
    }
    Some(minted)
}

// 普通档包含所有固定稀有度。暖机档的分布与站级无关。
pub(super) fn premium_modes(value: f64) -> u8 {
    u8::from((1..=3).any(|r| pick_count(r, 0, 0, value) > 3))
        | (u8::from(pick_count(3, 1, 0, value) > 3) << 1)
        | (u8::from(pick_count(3, 2, 0, value) > 3) << 2)
        | (u8::from(pick_count(3, 0, 1, value) > 3) << 3)
}

pub(super) fn eligibility_for_mints(
    uid: i64, opening_max: i64, cap: usize, alpha: [i64; 2], beta: i64, times: Option<&[i64]>,
) -> Option<Vec<i64>> {
    let count = times.map_or(cap, |times| cap.min(times.len()));
    let mut ready = Vec::with_capacity(count.saturating_add(1));
    for i in 0..count {
        let id = opening_max.checked_add(i64::try_from(i + 1).ok()?)?;
        let qualified = earliest_premium(premium_modes(roll(uid, id)), alpha, beta);
        ready.push(times.map_or(qualified, |times| times[i].max(qualified)));
    }
    ready.sort_unstable();
    ready.insert(0, 0);
    Some(ready)
}

/// 共享排班上界只约束使用它的站，其他站可各自沿用完整的历史速率。
pub(super) fn joint_trade_rate(speed: &crate::room::speed::TradeRates, historic: &[i64]) -> Option<i128> {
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
pub(super) fn max_mints_with_premiums(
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
pub(super) fn boxed_visit_mint_cap(
    speed: &crate::room::speed::TradeRates,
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
