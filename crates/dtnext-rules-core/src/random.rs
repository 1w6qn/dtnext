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

#[derive(Debug, Clone)]
pub struct SeededRng {
    state: u64,
}

impl SeededRng {
    pub fn new(seed: u64) -> Self {
        Self {
            state: seed ^ 0x9E37_79B9_7F4A_7C15,
        }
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
