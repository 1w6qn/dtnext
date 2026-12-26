use super::*;
use crate::rlv2::random::keyed;

pub(in crate::rlv2) fn rng(state: &mut PlayerState, current: &Value, source: &str) -> SeededRng {
    SeededRng::new(keyed(state, current, "rogue_6.reward", source))
}

// 原包给出来源、品类和稀有度，未提供池内权重。收藏品沿用本局权重，未配置时按候选等权。
pub(in crate::rlv2) fn draw(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    pool: &str,
    rng: &mut SeededRng,
) -> RuleResult<String> {
    match pool {
        "pool_small_gift" => crate::rlv2::economy::draw_small_gift(state, pkg, THEME, detail, current, rng),
        "pool_treasure" => draw_relic(state, detail, current, None, rng),
        _ if pool.starts_with("pool_scrap_") => draw_scrap(pkg, detail, pool, rng),
        _ => Err(RuleError::internal(format!("黑流树海没有对应的奖励池规则：{pool}"))),
    }
}

pub(in crate::rlv2) fn draw_relic(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    tier: Option<i64>,
    rng: &mut SeededRng,
) -> RuleResult<String> {
    let mut pool = random_pool(state, detail, current);
    if pool.is_empty() {
        return exhausted_pool_relic(detail, current).or_internal("黑流树海收藏品池为空");
    }
    if let Some(tier) = tier {
        pool.retain(|id| rarity(detail, id) == Some(tier));
    }
    let config = active_pool_config(state, THEME)?;
    let index = pool_index(rng, &pool, config.as_ref(), PoolKind::ItemRelic)
        .or_bad_request("该档位没有可抽取的收藏品")?;
    Ok(pool.swap_remove(index))
}

pub(in crate::rlv2) fn draw_scrap(
    pkg: &Package, detail: &Record<'_>, pool: &str, rng: &mut SeededRng,
) -> RuleResult<String> {
    use scrap::Kind::{Goods, Move, Passive};
    let (kind, tier): (fn(scrap::Kind) -> bool, _) = match pool {
        "pool_scrap_3" => (|k| k == Move, None),
        "pool_scrap_6" => (|k| matches!(k, Move | Passive), None),
        "pool_scrap_7" | "battle_goods" => (|k| k == Goods, None),
        "battle_passive" => (|k| k == Passive, None),
        "pool_scrap_8" => (|k| k == Move, Some(2)),
        "pool_scrap_9" => (|k| k == Goods, Some(2)),
        "pool_scrap_18" => (|k| k == Move, Some(3)),
        _ => return Err(RuleError::internal(format!("未知黑流树海零件池：{pool}"))),
    };
    let mut items = scrap::candidates(pkg, kind);
    items.retain(|id| rarity(detail, id).is_some_and(|r| tier.is_none_or(|tier| r == tier) && (pool != "pool_scrap_7" || r >= 3)));
    items.sort_unstable();
    let index = rng_below(rng, items.len());
    items.get(index).cloned().or_internal("黑流树海零件池缺少符合条件的零件")
}

pub(in crate::rlv2) fn grant_scrap(
    state: &mut PlayerState, pkg: &Package, current: &mut Value, now: i64,
    pool: &str, count: i64, source: &str,
) -> RuleResult<Vec<Value>> {
    let detail = pkg.rogue_detail(THEME).or_internal("黑流树海主题缺失")?;
    let mut rng = rng(state, current, source);
    let mut pushes = Vec::new();
    for _ in 0..count {
        let item = draw_scrap(pkg, &detail, pool, &mut rng)?;
        pushes.extend(scrap::gain(state, pkg, current, &item, now)?);
    }
    Ok(pushes)
}
