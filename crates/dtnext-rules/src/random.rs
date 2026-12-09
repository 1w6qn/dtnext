//! 确定性 SplitMix64 原语；种子来源、预处理和抽样策略由业务调用方保留。
//!
//! 有状态接口每次先累加固定步长，再混合输出，不以输出覆盖状态。WAL 重放依赖
//! 这一推进方式，以及调用方在空池、单元素池等分支中的取值次数。

/// Fold bytes into an existing FNV-1a hash without changing seed framing or field order.
pub(crate) fn fnv1a_add(hash: &mut u64, bytes: &[u8]) {
    for byte in bytes {
        *hash ^= u64::from(*byte);
        *hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
    }
}

/// 推进一次 SplitMix64 状态，返回完整的 64 位输出。
pub(crate) fn next_u64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// 推进一次状态，以输出的高 53 位生成 [0, 1) 浮点数。
pub(crate) fn next_f64(state: &mut u64) -> f64 {
    ((next_u64(state) >> 11) as f64) / 9_007_199_254_740_992.0
}

/// 从给定种子只取一次输出；连续调用时由调用方决定下一次种子。
pub(crate) fn splitmix64(mut seed: u64) -> u64 {
    next_u64(&mut seed)
}
