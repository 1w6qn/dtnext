use dtnext_rules_core::prelude::*;
use crate::rlv2::pools::{PoolKind, RunPoolConfig};
use dtnext_rules_core::random::{RandomSource, SeededRng, shuffle, weighted_pick};
pub(super) use dtnext_rules_core::random::below as rng_below;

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

pub(super) fn active_pool_config(
    state: &mut PlayerState,
    theme: &str,
) -> RuleResult<Option<RunPoolConfig>> {
    crate::ext::ext_get(state, &["rlv2", "run", "poolConfigV1"])
        .as_ref()
        .map(|snapshot| RunPoolConfig::from_snapshot(theme, snapshot))
        .transpose()
}

fn weighted_index(
    rng: &mut impl RandomSource,
    indices: impl Iterator<Item = usize> + Clone,
    weight: impl Fn(usize) -> usize,
) -> Option<usize> {
    let total = indices.clone().map(&weight).sum();
    weighted_pick(rng, total, indices.map(weight).enumerate())
}

pub(super) fn pool_index(
    rng: &mut impl RandomSource,
    ids: &[String],
    config: Option<&RunPoolConfig>,
    kind: PoolKind,
) -> Option<usize> {
    if ids.is_empty() {
        return None;
    }
    match config {
        Some(config) => weighted_index(rng, 0..ids.len(), |i| usize::from(config.weight(kind, &ids[i]).unwrap_or(1))),
        None => Some(rng_below(rng, ids.len())),
    }
}

pub(super) fn pool_pick_indices(
    rng: &mut SeededRng,
    ids: &[String],
    count: usize,
    config: Option<&RunPoolConfig>,
    kind: PoolKind,
) -> Vec<usize> {
    let weight = config
        .filter(|config| ids.iter().any(|id| config.weight(kind, id).is_some()))
        .map(|config| move |i: usize| usize::from(config.weight(kind, &ids[i]).unwrap_or(1)));
    pick_indices(rng, ids.len(), count, weight)
}

// 普通池完整洗牌，指定权重后逐次移除命中项。两种抽法都按原候选顺序展示。
pub(super) fn pick_indices(
    rng: &mut SeededRng, len: usize, count: usize, weight: Option<impl Fn(usize) -> usize>,
) -> Vec<usize> {
    let count = count.min(len);
    if count == 0 {
        return Vec::new();
    }
    let mut remaining: Vec<_> = (0..len).collect();
    let mut picked = if let Some(weight) = weight {
        let mut picked = Vec::with_capacity(count);
        for _ in 0..count {
            let position = some_or!(weighted_index(rng, remaining.iter().copied(), &weight), break);
            picked.push(remaining.remove(position));
        }
        picked
    } else {
        shuffle(rng, &mut remaining);
        remaining.truncate(count);
        remaining
    };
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

pub(super) fn rng_chance(rng: &mut impl RandomSource, probability: f64) -> bool {
    rng.next_f64() < probability
}

pub(super) fn pick_n(rng_seed: u64, candidates: &[String], n: usize) -> Vec<String> {
    if candidates.is_empty() || n == 0 {
        return Vec::new();
    }
    let mut pool = candidates.to_vec();
    shuffle(&mut SeededRng::new(rng_seed), &mut pool);
    pool.truncate(n.min(pool.len()));
    pool
}
