//! 按来源拟合的组权重：索引 0–2 对应内容表 NORMAL、RARE、SUPER_RARE。
use super::super::{rng_below, PlayerState, SeededRng};
use serde::Deserialize;
use std::{collections::BTreeMap, sync::OnceLock};

pub(in crate::rlv2) const REVISION: &[&str] = &["rlv2", "run", "blackstreamPoolRevision"];

pub(in crate::rlv2) fn uses_rarity(state: &mut PlayerState) -> bool {
    crate::ext::ext_get(state, REVISION).as_ref().and_then(serde_json::Value::as_str) == Some("rarityV1")
}

#[derive(Deserialize)]
struct Weights {
    relic: BTreeMap<String, [u8; 3]>,
    scrap: BTreeMap<String, ScrapPool>,
}

#[derive(Deserialize)]
pub(in crate::rlv2) struct ScrapPool {
    pub members: Vec<String>,
    // 按加工品、概念物、自然物的枚举顺序：Move、Goods、Passive。
    pub weights: [[u8; 3]; 3],
}

fn weights() -> &'static Weights {
    static WEIGHTS: OnceLock<Weights> = OnceLock::new();
    WEIGHTS.get_or_init(|| {
        dtnext_json::from_str(include_str!("reward_pools_v1.json"))
            .expect("embedded RL06 rarity weights")
    })
}

pub(in crate::rlv2) fn relic(code: &str) -> Option<&'static [u8; 3]> {
    weights().relic.get(code)
}

pub(in crate::rlv2) fn scrap(code: &str) -> Option<&'static ScrapPool> {
    weights().scrap.get(code)
}

pub(in crate::rlv2) fn rarity_weight(weights: &[u8; 3], rarity: i64) -> usize {
    match rarity {
        2..=4 => usize::from(weights[(rarity - 2) as usize]),
        _ => 1,
    }
}

pub(in crate::rlv2) fn index(rng: &mut SeededRng, weights: &[usize]) -> Option<usize> {
    let mut roll = rng_below(rng, weights.iter().sum());
    weights.iter().position(|&weight| {
        if roll < weight {
            true
        } else {
            roll -= weight;
            false
        }
    })
}

pub(in crate::rlv2) fn picks(
    rng: &mut SeededRng,
    mut weights: Vec<usize>,
    count: usize,
) -> Vec<usize> {
    let mut out = Vec::new();
    for _ in 0..count.min(weights.len()) {
        let Some(slot) = index(rng, &weights) else { break };
        weights[slot] = 0;
        out.push(slot);
    }
    out
}
