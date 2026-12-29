use super::probability::first_tag_number;
use super::*;

/// 1 点心情 = 360000 raw AP（`manpowerDisplayFactor`）。
pub(super) const AP_PER_POINT: i64 = MOOD_AP_PER_POINT;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CostRuleKind {
    Absolute,
    Delta,
    Divide,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CostRule {
    pub(crate) kind: CostRuleKind,
    pub(crate) need: f64,
    pub(crate) threshold: bool,
    pub(crate) amount: f64,
}

fn clause_between<'a>(text: &'a str, anchor: &str) -> Option<&'a str> {
    let start = text.find(anchor)? + anchor.len();
    let rest = &text[start..];
    let end = rest
        .find("的配方")
        .or_else(|| rest.find("全部"))
        .unwrap_or(rest.len());
    Some(&rest[..end])
}

pub(crate) fn parse_cost_rule(
    description: &str,
    buff_id: &str,
    fixed: bool,
    ctx: &WorkshopProbContext,
) -> Option<CostRule> {
    let (kind, need, threshold, anchor) = if description.contains("心情消耗恒定为") {
        (CostRuleKind::Absolute, 0.0, false, "心情消耗恒定为")
    } else if let Some(need) = first_tag_number_after(description, "心情消耗为") {
        let threshold = clause_between(description, "心情消耗为")
            .is_some_and(|clause| clause.contains("以上"));
        if description.contains("全部除以") {
            (CostRuleKind::Divide, need, threshold, "全部除以")
        } else {
            (CostRuleKind::Delta, need, threshold, "全部")
        }
    } else if fixed && matches!(buff_id, "workshop_formula_cost[010]" | "workshop_formula_cost5[000]") {
        let anchor = if description.contains("全部心情消耗") { "全部心情消耗" } else { "相应配方全部" };
        (CostRuleKind::Delta, 0.0, true, anchor)
    } else {
        return None;
    };
    let mut amount = first_tag_number_after(description, anchor)?;
    if description.contains("宿舍内每有") {
        let (threshold, step) = dorm_cost_condition(description)?;
        let groups = ctx.dorm_low_mood(threshold).checked_div(step)?;
        if groups == 0 {
            return None;
        }
        amount *= groups as f64;
    }
    Some(CostRule {
        kind,
        need,
        threshold,
        amount,
    })
}

/// 「宿舍内每有<@cc.kw>10</>名心情<@cc.vup>12</>以下的干员时」→ `(12 点门槛, 10 名步长)`。
fn dorm_cost_condition(description: &str) -> Option<(i64, i64)> {
    let at = description.find("宿舍内每有")?;
    let rest = &description[at..];
    let step = first_tag_number(rest)? as i64;
    let mood_at = rest.find("名心情")? + "名心情".len();
    let threshold = first_tag_number(&rest[mood_at..])? as i64;
    Some((threshold, step))
}

pub(super) fn cost_targets_match(buff: &ActiveBuff, formula: &WorkshopFormula) -> bool {
    buff.targets.is_empty() || buff.targets.iter().any(|target| to_buff_type(target) == formula.buff_type)
}

fn collect_cost_rules(
    buffs: &[ActiveBuff],
    formula: &WorkshopFormula,
    ctx: &WorkshopProbContext,
    fixed: bool,
) -> Vec<CostRule> {
    let mut by_group: BTreeMap<&str, CostRule> = BTreeMap::new();
    for buff in buffs {
        if !skill_matches_item(buff, formula) || !cost_targets_match(buff, formula) {
            continue;
        }
        let rule = some_or!(parse_cost_rule(&buff.description, &buff.buff_id, fixed, ctx), continue);
        let group = buff_group_key(&buff.buff_id);
        let better = by_group.get(group).is_none_or(|prev| {
            (rule.kind == CostRuleKind::Absolute, rule.need)
                > (prev.kind == CostRuleKind::Absolute, prev.need)
        });
        if better {
            by_group.insert(group, rule);
        }
    }
    by_group.into_values().collect()
}

pub fn effective_ap_cost(buffs: &[ActiveBuff], formula: &WorkshopFormula) -> i64 {
    effective_ap_cost_with(buffs, formula, &WorkshopProbContext::default())
}

pub fn effective_ap_cost_with(
    buffs: &[ActiveBuff],
    formula: &WorkshopFormula,
    ctx: &WorkshopProbContext,
) -> i64 {
    effective_ap_cost_with_fix(buffs, formula, ctx, true)
}

pub(super) fn effective_ap_cost_with_fix(
    buffs: &[ActiveBuff],
    formula: &WorkshopFormula,
    ctx: &WorkshopProbContext,
    fixed: bool,
) -> i64 {
    let base = formula.ap_cost.max(0);
    let rules = collect_cost_rules(buffs, formula, ctx, fixed);
    if rules.is_empty() {
        return base;
    }
    let absolute: Vec<f64> = rules
        .iter()
        .filter(|rule| rule.kind == CostRuleKind::Absolute)
        .map(|rule| rule.amount)
        .collect();
    if !absolute.is_empty() {
        // 「心情消耗恒定为 N」：取最有利（最小）的固定值。
        let points = absolute.iter().cloned().fold(f64::INFINITY, f64::min);
        return ((points * AP_PER_POINT as f64).round() as i64).max(0);
    }
    let mut cost = base as f64 / AP_PER_POINT as f64;
    for rule in &rules {
        let meets = if rule.threshold {
            cost >= rule.need
        } else {
            (cost - rule.need).abs() < 1e-9
        };
        if !meets {
            continue;
        }
        match rule.kind {
            CostRuleKind::Delta => cost += rule.amount,
            CostRuleKind::Divide if rule.amount > 0.0 => cost /= rule.amount,
            _ => {}
        }
    }
    ((cost * AP_PER_POINT as f64).round() as i64).max(0)
}

pub fn effective_gold_cost(buffs: &[ActiveBuff], formula: &WorkshopFormula) -> i64 {
    let waived = buffs.iter().any(|buff| {
        buff.description.contains("减免龙门币消耗") && cost_targets_match(buff, formula)
    });
    if waived { 0 } else { formula.gold_cost.max(0) }
}
