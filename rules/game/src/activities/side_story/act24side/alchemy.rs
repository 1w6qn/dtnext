use super::content::Good;
use dtnext_rules_core::prelude::*;
use rand::{Rng, SeedableRng, rngs::StdRng};

type Stock<'a> = [(&'a Good<'a>, i64)];

// 企鹅物流各期无限池按物品及单份数量记录，与有限档同名的材料数量不同。
fn observed(pkg: &Package, id: &str, stock: &Stock<'_>, active: &[usize]) -> Option<Vec<u64>> {
    let rows = crate::battle::drop_patterns::mode_pool(pkg, "act24side.alchemyUnlimited", id)?;
    if rows.len() != active.len() {
        return None;
    }
    active.iter().map(|&i| {
        let reward = &stock[i].0.reward;
        rows.iter().find_map(|(weight, item, count)| {
            (item.as_deref() == Some(reward.id.as_str()) && *count == reward.count)
                .then_some(*weight)
        })
    }).collect()
}

pub(super) fn pick(
    pkg: &Package, id: &str, stock: &Stock<'_>, batch_left: u64, seed: u64,
) -> RuleResult<Option<usize>> {
    let mut limited = Vec::new();
    let mut unlimited = Vec::new();
    let mut remaining = 0u64;
    for (i, &(good, count)) in stock.iter().enumerate() {
        if !good.limited {
            unlimited.push(i);
        } else if count < good.total_count {
            remaining = remaining.checked_add((good.total_count - count) as u64)
                .or_internal("炼金库存总数超限")?;
            limited.push(i);
        }
    }
    if unlimited.is_empty() && limited.is_empty() {
        return Ok(None);
    }
    let estimates = dtnext_rules_drops::allow_estimates(pkg);
    let mut rng = StdRng::seed_from_u64(seed);
    let finite = if limited.is_empty() {
        false
    } else if unlimited.is_empty() {
        true
    } else {
        RuleError::reject_if(!estimates, "缺少有限与无限炼金奖励的分档概率；未扣炼金素材")?;
        // BWIKI「落叶逐火」引罗德岛基建 BETA 的清池估计为 180–200 抽。
        // 以区间中点估算原版 155 份有限品的占比，复刻与联动二期沿用该分档估计。
        rng.gen_ratio(155, 190)
    };
    let active = if finite { &limited } else { &unlimited };
    if active.len() == 1 || (unlimited.is_empty() && batch_left >= remaining) {
        return Ok(Some(active[0]));
    }

    let weights = if active.iter().all(|&i| stock[i].0.weight > 0) {
        Some(active.iter().map(|&i| stock[i].0.weight as u64).collect())
    } else if finite {
        None
    } else {
        observed(pkg, id, stock, active)
    };
    let weights = match weights {
        Some(weights) => weights,
        None if estimates => vec![1; active.len()],
        None => return Err(RuleError::bad_request("缺少炼金奖励的抽取权重；未扣炼金素材")),
    };
    let mut total = 0u64;
    let mut distribution = Vec::with_capacity(active.len());
    for (&index, weight) in active.iter().zip(weights) {
        let (good, count) = stock[index];
        let copies = if finite { (good.total_count - count) as u64 } else { 1 };
        RuleError::reject_if(!estimates && copies > 1, "未确认多份炼金库存的权重；未扣炼金素材")?;
        let weight = weight.checked_mul(copies).or_internal("炼金权重超限")?;
        total = total.checked_add(weight).or_internal("炼金权重超限")?;
        distribution.push((index, weight));
    }
    let roll = rng.gen_range(0..total);
    let selected = crate::random::weighted_at(roll, distribution).or_internal("炼金权重无效")?;
    Ok(Some(selected))
}
