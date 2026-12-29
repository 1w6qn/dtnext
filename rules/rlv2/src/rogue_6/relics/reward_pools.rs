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
        "pool_small_gift" => crate::rlv2::economy::draw_small_gift(state, THEME, detail, current, rng),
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
    let mut items = scrap_pool(pkg, detail, pool)?;
    Ok(items.swap_remove(rng_below(rng, items.len())))
}

pub(in crate::rlv2::rogue_6) fn scrap_pool(
    pkg: &Package, detail: &Record<'_>, pool: &str,
) -> RuleResult<Vec<String>> {
    use scrap::Kind::{Goods, Move, Passive};
    let kind: fn(scrap::Kind) -> bool = match pool {
        "pool_scrap_3" | "pool_scrap_8" | "pool_scrap_18" | "road_end" | "road_path" | "rare_vehicle" => |k| k == Move,
        "pool_scrap_6" => |k| matches!(k, Move | Passive),
        "pool_scrap_7" | "pool_scrap_9" | "battle_goods" => |k| k == Goods,
        "battle_passive" => |k| k == Passive,
        "duel_easy" | "duel_normal" => |_| true,
        _ => return Err(RuleError::internal(format!("未知黑流树海零件池：{pool}"))),
    };
    let mut items = scrap::candidates(pkg, kind);
    items.retain(|id| {
        let Some(tier) = rarity(detail, id) else { return false };
        match pool {
            "pool_scrap_7" => matches!(id.as_str(),
                "rogue_6_scrap_G_09" | "rogue_6_scrap_G_10" | "rogue_6_scrap_G_11" |
                "rogue_6_scrap_G_16" | "rogue_6_scrap_G_18"),
            "road_end" => matches!(id.as_str(),
                "rogue_6_scrap_M_01" | "rogue_6_scrap_M_02" | "rogue_6_scrap_M_03" |
                "rogue_6_scrap_M_05" | "rogue_6_scrap_M_06"),
            "road_path" => matches!(id.as_str(),
                "rogue_6_scrap_M_08" | "rogue_6_scrap_M_09" | "rogue_6_scrap_M_10" |
                "rogue_6_scrap_M_11" | "rogue_6_scrap_M_12" | "rogue_6_scrap_M_13" |
                "rogue_6_scrap_M_14" | "rogue_6_scrap_M_16"),
            _ if !scrap::ordinary_drop(id) => false,
            "pool_scrap_8" | "pool_scrap_9" => tier == 2,
            "pool_scrap_18" => tier == 3,
            "rare_vehicle" => tier >= 3,
            "duel_easy" => matches!(tier, 2 | 3),
            "duel_normal" => matches!(tier, 3 | 4) || matches!(id.as_str(),
                "rogue_6_scrap_G_03" | "rogue_6_scrap_G_05" | "rogue_6_scrap_M_07"),
            _ => true,
        }
    });
    items.sort_unstable();
    RuleError::internal_if(items.is_empty(), "黑流树海零件池缺少符合条件的零件")?;
    Ok(items)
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
