//! 空池和单元素池是否推进随机序列会影响后续抽样。

pub const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;

pub fn fnv1a_from(mut hash: u64, parts: &[&[u8]]) -> u64 {
    for &bytes in parts {
        for &byte in bytes {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    hash
}

pub fn fnv1a(parts: &[&[u8]]) -> u64 {
    fnv1a_from(FNV_OFFSET, parts)
}

pub fn batch_seed(uid: &str, seq: u64, ts: i64, id: &str, count: i64) -> u64 {
    fnv1a(&[
        uid.as_bytes(), &seq.to_le_bytes(), &ts.to_le_bytes(), id.as_bytes(), &count.to_le_bytes(),
    ])
}

pub fn next_u64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    mix64(*state)
}

/// 仅混合已有种子，不推进随机序列。
pub fn mix64(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

pub fn next_f64(state: &mut u64) -> f64 {
    ((next_u64(state) >> 11) as f64) / 9_007_199_254_740_992.0
}

pub fn splitmix64(mut seed: u64) -> u64 {
    next_u64(&mut seed)
}

pub trait RandomSource {
    fn next_f64(&mut self) -> f64;
}

/// 排除不能平分成完整区间的余数，避免低下标额外出现一次。
pub fn uniform(seed: &mut u64, bound: u64) -> u64 {
    let threshold = bound.wrapping_neg() % bound;
    loop {
        let value = next_u64(seed);
        if value >= threshold {
            return value % bound;
        }
    }
}

pub fn index(seed: &mut u64, len: usize) -> usize {
    uniform(seed, len as u64) as usize
}

pub fn below(rng: &mut (impl RandomSource + ?Sized), n: usize) -> usize {
    if n <= 1 { 0 } else { (rng.next_f64() * n as f64) as usize }
}

pub fn shuffle_by<T>(values: &mut [T], mut index: impl FnMut(usize) -> usize) {
    for i in (1..values.len()).rev() {
        values.swap(i, index(i + 1).min(i));
    }
}

pub fn shuffle<T>(rng: &mut (impl RandomSource + ?Sized), values: &mut [T]) {
    shuffle_by(values, |n| below(rng, n));
}

pub fn shuffle_prefix_by<T>(values: &mut [T], count: usize, mut index: impl FnMut(usize) -> usize) {
    for i in 0..count {
        values.swap(i, i + index(values.len() - i));
    }
}

pub fn shuffle_prefix<T>(rng: &mut (impl RandomSource + ?Sized), values: &mut [T], count: usize) {
    shuffle_prefix_by(values, count, |n| below(rng, n));
}

/// 权重区间左闭右开，零权重项始终不命中。
pub fn weighted_at<T, W: PartialOrd + std::ops::SubAssign>(
    mut roll: W,
    rows: impl IntoIterator<Item = (T, W)>,
) -> Option<T> {
    for (item, weight) in rows {
        if roll < weight {
            return Some(item);
        }
        roll -= weight;
    }
    None
}

pub fn weighted_pick<T>(
    rng: &mut (impl RandomSource + ?Sized),
    total: usize,
    rows: impl IntoIterator<Item = (T, usize)>,
) -> Option<T> {
    if total == 0 { return None; }
    weighted_at(below(rng, total), rows)
}

pub fn weighted_product<T>(items: &[T], weight: impl Fn(&T) -> i64, roll: f64) -> Option<&T> {
    let total: i64 = items.iter().map(&weight).sum();
    let ticket = (roll * total as f64) as i64;
    weighted_at(ticket, items.iter().map(|item| (item, weight(item))))
}

#[derive(Debug, Clone)]
pub struct SeededRng {
    state: u64,
}

impl SeededRng {
    pub fn new(seed: u64) -> Self {
        Self::from_state(seed ^ 0x9E37_79B9_7F4A_7C15)
    }

    pub fn from_state(state: u64) -> Self {
        Self { state }
    }

    pub fn uniform(&mut self, bound: u64) -> u64 {
        uniform(&mut self.state, bound)
    }

    pub fn bounded(&mut self, len: usize) -> usize {
        index(&mut self.state, len)
    }

    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> Option<&'a T> {
        (!items.is_empty()).then(|| &items[self.bounded(items.len())])
    }

    pub fn weighted<T: Copy>(&mut self, weights: &[(T, f64)]) -> Option<T> {
        let (&(last, _), rest) = weights.split_last()?;
        let total: f64 = weights.iter().map(|(_, weight)| weight).sum();
        weighted_at(self.next_f64() * total, rest.iter().copied()).or(Some(last))
    }

    pub fn sample<T: Clone>(&mut self, items: &[T], count: usize) -> Vec<T> {
        let mut pool = items.to_vec();
        let take = count.min(pool.len());
        shuffle_prefix_by(&mut pool, take, |len| self.bounded(len));
        pool.truncate(take);
        pool
    }
}

impl RandomSource for SeededRng {
    fn next_f64(&mut self) -> f64 {
        next_f64(&mut self.state)
    }
}

pub fn seeded_stage_drop(battle_id: &str, stage_id: &str, index: usize) -> u64 {
    mix64(fnv1a(&[battle_id.as_bytes(), stage_id.as_bytes(), &(index as u64).to_le_bytes()]))
}
