use dtnext_rules_core::prelude::*;
use crate::rlv2::pools::{PoolKind, RunPoolConfig};
use dtnext_rules_core::random::{SeededRng, RandomSource};

/// A domain is part of the sampler contract, never an index into a shared stream.
#[derive(Clone, Copy)]
pub(in crate::rlv2) enum RngDomain {
    Opening, MapTopology, MapContent, Scene, Recruit, Shop, Battle, Reward, Dice, Mechanism,
}

impl RngDomain {
    fn tag(self) -> &'static str {
        match self {
            Self::Opening => "opening", Self::MapTopology => "map/topology",
            Self::MapContent => "map/content", Self::Scene => "scene", Self::Recruit => "recruit",
            Self::Shop => "shop", Self::Battle => "battle", Self::Reward => "reward",
            Self::Dice => "dice", Self::Mechanism => "mechanism",
        }
    }
}

/// Local sampler revision, independent of wall time after run creation. Actual draws
/// (maps, menus, quotes, rolls etc.) live in their business objects, not in this handle.
#[derive(Clone, Copy)]
pub(in crate::rlv2) struct RunRandom(u64);

impl RunRandom {
    fn mix(root: u64, bytes: &[u8]) -> u64 {
        (bytes.len() as u64).to_le_bytes().iter().chain(bytes).fold(root, |h, &b| {
            (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
        })
    }

    fn identity(state: &mut PlayerState, game: &Value, preset: Option<&str>) -> RuleResult<Self> {
        let theme = game.field_str("theme").or_bad_request("探索主题缺失")?;
        let grade = game["modeGrade"].as_i64().unwrap_or(0);
        let mut h = Self::mix(0xcbf2_9ce4_8422_2325, b"dtnext/rogue/random/v1");
        if let Some(preset) = preset {
            // The selected actual grade constrains its rules, not the entire map's random root.
            if let Some((head,suffix))=preset.split_once(','){
                if let (Some(root),Some((code_theme,_)))=(Self::local_share_root(head),suffix.split_once(',')){
                    if code_theme==theme{return Ok(Self(root))}
                }
            }
            h=Self::mix(h,theme.as_bytes());
            return Ok(Self(Self::mix(Self::mix(h,b"preset"),preset.as_bytes())));
        }
        for value in [theme,game.field_str("mode").unwrap_or("NORMAL"),game["predefined"].str_or_empty()]{
            h=Self::mix(h,value.as_bytes());
        }
        h=Self::mix(h,&grade.to_le_bytes());
        let start = game.field_i64("start").or_bad_request("探索开始时间缺失")?;
        h = Self::mix(h, &start.to_le_bytes());
        let uid = state.get(&["status", "uid"]).unwrap_or(Value::Null);
        Ok(Self(Self::mix(h, uid.to_string().as_bytes())))
    }

    pub(in crate::rlv2) fn begin(state: &mut PlayerState, game: &Value, preset: Option<&str>) -> RuleResult<Self> {
        let run = Self::identity(state, game, preset)?;
        crate::ext::ext_set(state, &["rlv2", "run", "randomRoot"], json!({"version":1,"value":run.0}))?;
        Ok(run)
    }

    /// Local share tokens encode an already materialized v1 root, not an official seed.
    pub(in crate::rlv2) fn share_current(state: &mut PlayerState, theme: &str, grade: i64) -> Option<String> {
        let saved = crate::ext::ext_get(state, &["rlv2", "run", "randomRoot"])?;
        if saved["version"].as_u64() != Some(1) { return None; }
        let mut root = saved["value"].as_u64()?;
        let alphabet = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
        let mut digits = [b'0'; 13];
        for digit in digits.iter_mut().rev() {
            *digit = alphabet[(root % 36) as usize];
            root /= 36;
        }
        Some(format!("DTNX1{},{theme},{grade}", std::str::from_utf8(&digits).ok()?))
    }

    pub(in crate::rlv2) fn local_share_root(body: &str) -> Option<u64> {
        let digits = body.strip_prefix("DTNX1")?;
        if digits.len() != 13 || !digits.bytes().all(|b| b.is_ascii_digit() || b.is_ascii_uppercase()) {
            return None;
        }
        u64::from_str_radix(digits, 36).ok()
    }

    pub(in crate::rlv2) fn load(state: &mut PlayerState) -> RuleResult<Self> {
        if let Some(saved) = crate::ext::ext_get(state, &["rlv2", "run", "randomRoot"]) {
            RuleError::reject_if(saved["version"].as_u64() != Some(1), "未知本局随机规则版本")?;
            return saved["value"].as_u64().map(Self).or_bad_request("本局随机根缺失");
        }
        // Older runs already have materialized menus/rolls. Never overwrite them
        // or record state on a read; only as-yet ungenerated choices use this seed.
        if let Some(seed) = crate::ext::ext_get_str(state, &["rlv2","run","seed"])
            .and_then(|text| u64::from_str_radix(&text,16).ok()) {
            return Ok(Self(seed));
        }
        let game = state.get(&["rlv2","current","game"]).or_bad_request("当前没有探索")?;
        Self::identity(state, &game, None)
    }

    /// Number of committed draws in this domain, not requests received or IDs issued.
    /// Use only for genuinely sequential draws; queries and fixed-scope offers use derive.
    pub(in crate::rlv2) fn next(state: &mut PlayerState, domain: RngDomain, scope: &[&str]) -> RuleResult<u64> {
        let run = Self::load(state)?;
        // Length-prefixed parts keep unrelated committed sources independent.
        // Public event IDs/queue depth are not draw addresses.
        let address=scope.iter().map(|s|format!("{}:{s}",s.len())).collect::<String>();
        let path=["rlv2","run","randomStreams",domain.tag(),address.as_str()];
        let step=crate::ext::ext_get_i64(state,&path).unwrap_or(0);
        let next = step.checked_add(1).or_internal("本局随机流计数已用尽")?;
        crate::ext::ext_set_i64(state, &path, next)?;
        Ok(Self::mix(run.derive(domain, scope), &step.to_le_bytes()))
    }

    pub(in crate::rlv2) fn derive(self, domain: RngDomain, scope: &[&str]) -> u64 {
        scope.iter().fold(Self::mix(self.0, domain.tag().as_bytes()), |h, s| Self::mix(h, s.as_bytes()))
    }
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
