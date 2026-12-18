//! 确定性 SplitMix64 原语；种子来源、预处理和抽样策略由业务调用方保留。
//!
//! 先递增状态再混合输出。空池和单元素池是否取值会影响后续序列。

/// Fold bytes into an existing FNV-1a hash without changing seed framing or field order.
pub fn fnv1a_add(hash: &mut u64, bytes: &[u8]) {
    for byte in bytes {
        *hash ^= u64::from(*byte);
        *hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
    }
}

/// 推进一次 SplitMix64 状态，返回完整的 64 位输出。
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

/// 推进一次状态，以输出的高 53 位生成 [0, 1) 浮点数。
pub fn next_f64(state: &mut u64) -> f64 {
    ((next_u64(state) >> 11) as f64) / 9_007_199_254_740_992.0
}

/// 从给定种子只取一次输出；连续调用时由调用方决定下一次种子。
pub fn splitmix64(mut seed: u64) -> u64 {
    next_u64(&mut seed)
}

pub trait RandomSource {
    fn next_f64(&mut self) -> f64;
}

/// splitmix64 种子随机源：同一种子 → 同一序列，跨平台一致。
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

/// 单条掉落的确定性随机值。
///
/// 种子 = battleId（每次开战唯一）+ stageId + 条目序号；同一场战斗内可复现，跨战斗随机。
pub fn seeded_stage_drop(battle_id: &str, stage_id: &str, index: usize) -> u64 {
    let index_bytes = (index as u64).to_le_bytes();
    let mut state: u64 = 0xcbf2_9ce4_8422_2325;
    fnv1a_add(&mut state, battle_id.as_bytes());
    fnv1a_add(&mut state, stage_id.as_bytes());
    fnv1a_add(&mut state, &index_bytes);
    mix64(state)
}
