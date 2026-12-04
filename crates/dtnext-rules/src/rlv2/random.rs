//! 确定性抽样及主题配置加权，实时执行与重放使用同一套取样逻辑。

use dtnext_state::PlayerState;

use crate::rlv2::pools::{PoolKind, RunPoolConfig};
use crate::workshop_synth::{SeededRng, WorkshopRng};
use crate::RuleError;

/// SeededRng 的 [0, n) 取样。
pub(super) fn rng_below(rng: &mut SeededRng, n: usize) -> usize {
    if n <= 1 {
        0
    } else {
        (rng.next_f64() * n as f64) as usize
    }
}

pub(super) fn active_pool_config(
    state: &mut PlayerState,
    theme: &str,
) -> Result<Option<RunPoolConfig>, RuleError> {
    crate::ext::ext_get(state, &["rlv2", "run", "poolConfigV1"])
        .as_ref()
        .map(|snapshot| RunPoolConfig::from_snapshot(theme, snapshot))
        .transpose()
}

pub(super) fn pool_index(
    rng: &mut SeededRng,
    ids: &[String],
    config: Option<&RunPoolConfig>,
    kind: PoolKind,
) -> Option<usize> {
    if ids.is_empty() {
        return None;
    }
    let weighted =
        config.is_some_and(|config| ids.iter().any(|id| config.weight(kind, id).is_some()));
    if !weighted {
        return Some(rng_below(rng, ids.len()));
    }
    let total: usize = ids
        .iter()
        .map(|id| usize::from(config.and_then(|value| value.weight(kind, id)).unwrap_or(1)))
        .sum();
    if total == 0 {
        return None;
    }
    let mut selected = rng_below(rng, total);
    for (index, id) in ids.iter().enumerate() {
        let weight = usize::from(config.and_then(|value| value.weight(kind, id)).unwrap_or(1));
        if selected < weight {
            return Some(index);
        }
        selected -= weight;
    }
    None
}

pub(super) fn pool_pick_indices(
    rng: &mut SeededRng,
    ids: &[String],
    count: usize,
    config: Option<&RunPoolConfig>,
    kind: PoolKind,
) -> Vec<usize> {
    if ids.is_empty() || count == 0 {
        return Vec::new();
    }
    let weighted =
        config.is_some_and(|config| ids.iter().any(|id| config.weight(kind, id).is_some()));
    if !weighted {
        let mut indices: Vec<usize> = (0..ids.len()).collect();
        for i in (1..indices.len()).rev() {
            let j = rng_below(rng, i + 1);
            indices.swap(i, j);
        }
        indices.truncate(count.min(indices.len()));
        indices.sort_unstable();
        return indices;
    }
    let mut remaining: Vec<usize> = (0..ids.len()).collect();
    let mut picked = Vec::new();
    for _ in 0..count.min(ids.len()) {
        let candidates: Vec<String> = remaining.iter().map(|&index| ids[index].clone()).collect();
        let Some(position) = pool_index(rng, &candidates, config, kind) else {
            break;
        };
        picked.push(remaining.remove(position));
    }
    picked.sort_unstable();
    picked
}

pub(super) fn pick_pool_n(
    rng_seed: u64,
    ids: &[String],
    count: usize,
    config: Option<&RunPoolConfig>,
    kind: PoolKind,
) -> Vec<String> {
    let mut rng = SeededRng::new(rng_seed);
    pool_pick_indices(&mut rng, ids, count, config, kind)
        .into_iter()
        .filter_map(|index| ids.get(index).cloned())
        .collect()
}

/// SeededRng 的概率判定，供跨模块规则共用。
pub(super) fn rng_chance(rng: &mut SeededRng, probability: f64) -> bool {
    rng.next_f64() < probability
}

/// 从候选里按确定性顺序取 n 个不重复项。
pub(super) fn pick_n(rng_seed: u64, candidates: &[String], n: usize) -> Vec<String> {
    if candidates.is_empty() || n == 0 {
        return Vec::new();
    }
    let mut pool = candidates.to_vec();
    let mut rng = SeededRng::new(rng_seed);
    // Fisher-Yates：确定性打乱后取前 n 个。
    for i in (1..pool.len()).rev() {
        let j = (rng.next_f64() * (i + 1) as f64) as usize;
        pool.swap(i, j.min(i));
    }
    pool.truncate(n.min(pool.len()));
    pool
}
