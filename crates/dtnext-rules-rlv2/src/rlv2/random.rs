use dtnext_rules_core::prelude::*;
use crate::rlv2::pools::{PoolKind, RunPoolConfig};
use dtnext_rules_core::random::{SeededRng, RandomSource};

const ROOT: &[&str] = &["rlv2", "run", "seed"];

fn counter(game: &Value) -> [&str; 4] {
    ["rlv2", "runSequence", game["theme"].str_or_empty(), game["mode"].str_or_empty()]
}

fn derive(state: &mut PlayerState, game: &Value) -> u64 {
    let uid = state.get(&["status", "uid"]).unwrap_or_default();
    super::seed(
        crate::ext::ext_get_i64(state, &counter(game)).unwrap_or_default(),
        game["theme"].str_or_empty(),
        &format!("run|{uid}|{}|{}|{}", game["mode"], game["modeGrade"], game["predefined"]),
    )
}

pub(super) fn begin(
    state: &mut PlayerState, detail: &Record<'_>, game: &Value, preset: Option<super::seed_mode::Preset>,
) -> RuleResult {
    let seed = match preset {
        Some(preset) => preset.activate(state, game)?,
        None => {
            let path = counter(game);
            let next = crate::ext::ext_get_i64(state, &path).unwrap_or_default() + 1;
            crate::ext::ext_set_i64(state, &path, next)?;
            let entropy = derive(state, game);
            super::seed_mode::ordinary(state, detail, game, entropy)?
        }
    };
    crate::ext::ext_set(state, ROOT, json!(format!("{seed:016x}")))?;
    Ok(())
}

fn stored(state: &mut PlayerState) -> Option<u64> {
    crate::ext::ext_get_str(state, ROOT).and_then(|s| u64::from_str_radix(&s, 16).ok())
}

pub(super) fn run_seed(state: &mut PlayerState, current: &Value) -> u64 {
    stored(state).unwrap_or_else(|| derive(state, &current["game"]))
}

pub(super) fn active_seed(state: &mut PlayerState) -> u64 {
    stored(state).unwrap_or_else(|| {
        let game = state.get(&["rlv2", "current", "game"]).unwrap_or_default();
        derive(state, &game)
    })
}

pub(super) fn keyed(state: &mut PlayerState, current: &Value, domain: &str, key: &str) -> u64 {
    super::seed(run_seed(state, current) as i64, domain, key)
}

/// Repeated draws advance only their own stream. A rejected action discards its cursor.
pub(super) fn draw(state: &mut PlayerState, current: &Value, domain: &str, key: &str) -> RuleResult<u64> {
    let path = &["rlv2", "run", "draws", domain];
    let n = crate::ext::ext_get_i64(state, path).unwrap_or(0);
    crate::ext::ext_set_i64(state, path, n + 1)?;
    Ok(keyed(state, current, domain, &format!("{n}|{key}")))
}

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
) -> RuleResult<Option<RunPoolConfig>> {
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
        let position = some_or!(pool_index(rng, &candidates, config, kind), break);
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

pub(super) fn rng_chance(rng: &mut SeededRng, probability: f64) -> bool {
    rng.next_f64() < probability
}

pub(super) fn pick_n(rng_seed: u64, candidates: &[String], n: usize) -> Vec<String> {
    if candidates.is_empty() || n == 0 {
        return Vec::new();
    }
    let mut pool = candidates.to_vec();
    let mut rng = SeededRng::new(rng_seed);
    for i in (1..pool.len()).rev() {
        let j = (rng.next_f64() * (i + 1) as f64) as usize;
        pool.swap(i, j.min(i));
    }
    pool.truncate(n.min(pool.len()));
    pool
}
