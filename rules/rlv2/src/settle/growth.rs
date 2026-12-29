use super::*;

fn limit_growth_balance(
    policy: SettlementPolicy<'_>, detail: &Record<'_>, outer: &Value, remaining: i64,
) -> RuleResult<i64> {
    if !policy.normal_score_budget() {
        return Ok(remaining);
    }
    let budget = detail.table("DetailConst").and_then(|c| c.i64("OuterBuffTokenSum"))
        .filter(|&value| value > 0).or_bad_request("当前原包缺少本主题成长点总量")?;
    let spent = outer_get_i64(outer, "buff", "pointCost");
    Ok(remaining.min(budget.saturating_sub(spent).max(0)))
}

pub fn growth_balance_cap(pkg: &Package, theme: &str, outer: &Value, now: i64) -> RuleResult<i64> {
    let remaining = super::super::development::remaining_growth_cost(pkg, theme, outer.pointer("/buff/unlocked"), now);
    let policy = SettlementPolicy::new(theme, "NORMAL")?;
    limit_growth_balance(policy, &common::theme_detail(pkg, theme)?, outer, remaining)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn apply_growth(
    state: &mut PlayerState, pkg: &Package, policy: SettlementPolicy<'_>,
    outer: &mut Value, score: &mut Value, score_i64: i64, bp_from: i64, bp_to: i64,
    buff_score_before: i64, point_owned_before: i64, growth_score_cap: Option<i64>, success: i64, now: i64,
) -> RuleResult<i64> {
    let theme = policy.topic.id();
    let mut buff_score_after = policy.accumulate(buff_score_before, score_i64, growth_score_cap);
    score["accumulation"] = json!([buff_score_before, buff_score_after]);

    if policy.growth_currency() == GrowthCurrency::Candles && bp_to > bp_from {
        let ratio = pkg.rogue_root()
            .and_then(|root| root.table("Constant")?.f32("OuterBuffTokenRatio"))
            .map(|ratio| ratio as i64)
            .filter(|ratio| *ratio > 0)
            .or_internal("蜡烛兑换比例无效")?;
        let path = ["rlv2", "progress", theme, "candleRemainder"];
        let remainder = crate::ext::ext_get_i64(state, &path).unwrap_or(bp_from % ratio);
        let candles = remainder.saturating_add(bp_to - bp_from);
        let available = crate::development::remaining_growth_cost(
            pkg, theme, outer.pointer("/buff/unlocked"), now,
        )
        .saturating_sub(point_owned_before)
        .max(0);
        let earned = (candles / ratio).min(available);
        let after = point_owned_before.saturating_add(earned);
        crate::ext::ext_set_i64(state, &path, candles % ratio)?;
        outer["buff"]["pointOwned"] = json!(after);
        score["gp"] = json!(earned);
        score["gpChange"] = json!([point_owned_before, after]);
    }

    if policy.growth_currency() == GrowthCurrency::Score {
        let growth_left =
            crate::development::remaining_growth_cost(pkg, theme, outer.pointer("/buff/unlocked"), now);
        let detail = common::theme_detail(pkg, theme)?;
        let ratio = detail.table("GameConst")
            .and_then(|constants| constants.i64("GpScoreRatio"))
            .filter(|&ratio| ratio > 0).or_internal("集成战略 GameConst.GpScoreRatio 缺失或无效")?;
        let path = ["rlv2", "progress", theme, "operatorRemainder"];
        let saved = if policy.uses_score_remainder() {
            buff_score_before.max(0) % ratio
        } else {
            crate::ext::ext_get_i64(state, &path).unwrap_or(0).max(0)
        };
        if policy.growth_cost_score_cap() {
            let cost = outer_get_i64(outer, "buff", "pointCost");
            let score_cap = growth_left.saturating_add(cost).saturating_mul(ratio);
            buff_score_after = buff_score_after.min(score_cap).max(buff_score_before);
            score["accumulation"] = json!([buff_score_before, buff_score_after]);
        }
        let available = limit_growth_balance(policy, &detail, outer, growth_left)?
            .saturating_sub(point_owned_before).max(0);
        let total = saved.saturating_add(score_i64.max(0));
        let earned = (total / ratio).min(available);
        let point_owned = point_owned_before.saturating_add(earned);
        let remainder = if earned == available {
            0
        } else {
            total % ratio
        };
        if policy.save_operator_remainder() {
            crate::ext::ext_set_i64(state, &path, remainder)?;
        }
        outer["buff"]["pointOwned"] = json!(point_owned);
        score["gp"] = json!(earned);
        score["gpChange"] = json!([point_owned_before, point_owned]);
        if success == 1 {
            policy.rules().hooks.growth_bonus(state, pkg, outer, &detail)?;
        }
    }
    Ok(buff_score_after)
}
