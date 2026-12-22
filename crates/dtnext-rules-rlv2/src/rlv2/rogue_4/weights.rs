use super::super::{rng_below, rogue_4_challenge, rogue_4_mechanics, Package, SeededRng, Value};
use dtnext_rules_core::prelude::{RuleError, RuleOptionExt, RuleResult};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Observations {
    shop_fragments: Vec<(String, i64, usize)>,
    shop_relic_tiers: Vec<(i64, usize)>,
    battle_groups: BTreeMap<String, Vec<((usize, bool, Vec<i64>), usize)>>,
    battle_fragments: Vec<(String, usize)>,
    battle_relics: BTreeMap<String, usize>,
    alchemy_relics: BTreeMap<String, BTreeMap<String, usize>>,
    eligible_prior: usize,
}

fn data(pkg: &Package) -> RuleResult<&'static Observations> {
    if !pkg.allows_custom_rlv2_rules() {
        return Err(RuleError::bad_request("萨卡兹原包没有这个随机奖励池的成员权重；未结算本次操作"));
    }
    observations()
}
pub(in crate::rlv2) fn validate_catalog() -> RuleResult {
    observations().map(|_| ())
}

fn observations() -> RuleResult<&'static Observations> {
    static DATA: std::sync::OnceLock<RuleResult<Observations>> = std::sync::OnceLock::new();
    DATA.get_or_init(|| {
        let data: Observations = Observations::deserialize(crate::rlv2::catalog::try_table("rogue_4.observedPools")?)
            .map_err(|e| RuleError::internal(format!("萨卡兹商店/掉落目录：{e}")))?;
        let valid = |weights: Vec<usize>| weights.into_iter().try_fold(0usize, usize::checked_add).is_some_and(|n| n > 0);
        RuleError::internal_if(data.eligible_prior == 0
            || !valid(data.shop_fragments.iter().map(|e| e.2).collect())
            || data.shop_fragments.iter().any(|(id, cost, _)| id.is_empty() || *cost < 0)
            || !valid(data.shop_relic_tiers.iter().map(|e| e.1).collect())
            || !valid(data.battle_fragments.iter().map(|e| e.1).collect())
            || ["normal","elite","boss","story","duel","duel_draw"].iter().any(|key|
                data.battle_groups.get(*key).is_none_or(|rows| !valid(rows.iter().map(|e| e.1).collect()))),
            "萨卡兹商店或掉落目录缺少有效权重或奖励组")?;
        Ok(data)
    }).as_ref().map_err(Clone::clone)
}

pub(in crate::rlv2) fn shop_fragment(pkg: &Package, rng: &mut SeededRng) -> Option<(&'static str, i64)> {
    let rows = rogue_4_mechanics::table(pkg)?.list("FragmentData")?;
    pick(data(pkg).ok()?.shop_fragments.iter().filter_map(|(id, price, weight)| {
        rogue_4_mechanics::dict_entry(rows, id).map(|_| ((id.as_str(), *price), *weight))
    }), rng)
}

fn tier(rows: &[(i64, usize)], rng: &mut SeededRng) -> RuleResult<i64> {
    pick(rows.iter().copied(), rng).ok_or_else(|| RuleError::bad_request("本地萨卡兹稀有度池没有可抽档位"))
}

pub(in crate::rlv2) fn shop_relic_tier(pkg: &Package, rng: &mut SeededRng) -> RuleResult<i64> {
    tier(&data(pkg)?.shop_relic_tiers, rng)
}

pub(in crate::rlv2) struct BattleDrops {
    pub(in crate::rlv2) fragment_count: usize,
    pub(in crate::rlv2) idea: bool,
    pub(in crate::rlv2) relic_tiers: Vec<i64>,
}

pub(in crate::rlv2) fn battle_drops(pkg: &Package, node_type: i64, draw: bool, rng: &mut SeededRng) -> RuleResult<BattleDrops> {
    let key = match node_type {
        262_144 if draw => "duel_draw",
        262_144 => "duel",
        32 => "story",
        kind if kind & 4 != 0 => "boss",
        kind if kind & 2 != 0 => "elite",
        _ => "normal",
    };
    let groups = &data(pkg)?.battle_groups;
    let (fragments, idea, tiers) = groups.get(key).and_then(|rows| pick(rows.iter().map(|(pattern, freq)| (pattern,*freq)), rng))
        .ok_or_else(|| RuleError::bad_request("本地萨卡兹作战奖励组为空"))?;
    Ok(BattleDrops { fragment_count: *fragments, idea: *idea, relic_tiers: tiers.clone() })
}

pub(in crate::rlv2) fn battle_fragment(pkg: &Package, current: &Value, rng: &mut SeededRng) -> Option<String> {
    if current["game"]["mode"].as_str() == Some("CHALLENGE") {
        let kind = if rng_below(rng, 2) == 0 { rogue_4_mechanics::INSPIRATION } else { rogue_4_mechanics::WISH };
        return rogue_4_challenge::fragment_drop(current, pkg, Some(kind), rng);
    }
    let rows = rogue_4_mechanics::table(pkg)?.list("FragmentData")?;
    pick(data(pkg).ok()?.battle_fragments.iter().filter_map(|(id, weight)| {
        rogue_4_mechanics::dict_entry(rows, id).map(|_| (id.clone(), *weight))
    }), rng)
}

pub(in crate::rlv2) fn battle_relic_index(pkg: &Package, current: &Value, candidates: &[&str], rng: &mut SeededRng) -> RuleResult<usize> {
    if current["game"]["mode"].as_str() == Some("CHALLENGE") {
        return Ok(rogue_4_challenge::choose_relic(pkg, current, candidates, rng));
    }
    let model = data(pkg)?;
    relic_index(candidates, rng, Some(&model.battle_relics), model.eligible_prior)
}

fn alchemy_observations(pkg: &Package, pool: &str, ssr: bool) -> RuleResult<&'static BTreeMap<String, usize>> {
    let model = data(pkg)?;
    let key = if ssr { "ssr" } else {
        match pool {
            "NORMAL" => "ordinary",
            "RARE" | "SUPER_RARE" => "rare",
            _ => return Err(RuleError::bad_request("本档解读缺少已观测收藏品")),
        }
    };
    model.alchemy_relics.get(key).or_bad_request("本档解读缺少已观测收藏品")
}

pub(in crate::rlv2) fn require_alchemy_relics(
    pkg: &Package, current: &Value, candidates: &[&str], pool: &str, ssr: bool, count: usize,
) -> RuleResult {
    if current["game"]["mode"].as_str() != Some("CHALLENGE") {
        // The same explicitly enabled local policy applies its existing
        // positive eligible_prior to every eligible candidate.
        let _ = alchemy_observations(pkg, pool, ssr)?;
    }
    RuleError::reject_if(candidates.len() < count, "本档解读没有足够的合格收藏品；未扣除思绪")
}

pub(in crate::rlv2) fn alchemy_relic_index(
    pkg: &Package, current: &Value, candidates: &[&str], pool: &str, ssr: bool, rng: &mut SeededRng,
) -> RuleResult<usize> {
    if current["game"]["mode"].as_str() == Some("CHALLENGE") {
        return Ok(rogue_4_challenge::choose_relic(pkg, current, candidates, rng));
    }
    let observed = alchemy_observations(pkg, pool, ssr)?;
    let prior = data(pkg)?.eligible_prior;
    relic_index(candidates, rng, Some(observed), prior)
}

fn relic_index(
    candidates: &[&str], rng: &mut SeededRng, observed: Option<&BTreeMap<String, usize>>, prior: usize,
) -> RuleResult<usize> {
    pick(candidates.iter().enumerate().map(|(i, id)| {
        let count = id.strip_prefix("rogue_4_relic_").and_then(|id| observed?.get(id)).copied().unwrap_or(0);
        (i, prior.saturating_add(count))
    }), rng).ok_or_else(|| RuleError::bad_request("本地萨卡兹藏品池没有可抽物品"))
}

fn pick<T>(rows: impl IntoIterator<Item = (T, usize)>, rng: &mut SeededRng) -> Option<T> {
    let rows: Vec<_> = rows.into_iter().collect();
    let count = rows.iter().try_fold(0usize, |sum, row| sum.checked_add(row.1))?;
    if count == 0 {
        return None;
    }
    let mut roll = rng_below(rng, count);
    for (item, weight) in rows {
        if roll < weight {
            return Some(item);
        }
        roll -= weight;
    }
    None
}
