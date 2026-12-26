use crate::{
    avail_chars,
    details::{generated_detail, kernel_target},
    native_text,
    published::{self, HistoricalRules, Published},
    selection_container, validate_detail, GachaTables, PoolInfo, SixStarRule, FIVE_STAR, SIX_STAR,
    SPECIFIED_SIX,
};
use dtnext_rules_core::prelude::*;
use std::collections::BTreeMap;

impl GachaTables {
    pub(super) fn project_details(&mut self, package: &Package, detail: Option<&Value>) {
        let history = HistoricalRules::read();
        let sources = detail.and_then(|root| root.field_object("details"));
        for pool in self.pools.values() {
            let id = &pool.pool_id;

            let authored = sources.and_then(|rows| rows.get(id));
            let Some((detail, audited)) = source(package, pool, authored, history.as_ref()) else {
                continue;
            };
            let Some(rate) = six_star_rule(package, pool, &detail, audited.is_some()) else {
                continue;
            };
            let target = match audited {
                Some(facts) if matches!(facts.kind, published::Kind::Double) => {
                    kernel_target::with_thresholds(package, pool, &detail, 150, 300)
                }
                Some(_) => None,
                None => kernel_target::from_capture(package, pool, &detail),
            };
            if matches!(pool.guarantee_name.as_str(), "标准选调" | "中坚选调")
                && matches!(pool.rule_type.as_str(), "DOUBLE" | "CLASSIC_DOUBLE")
                && target.is_none()
            {
                continue;
            }
            if let Some(rule) = target {
                self.kernel_target_rules.insert(id.clone(), rule);
            }

            if let Some(facts) = audited {
                if !self.accepts_history(pool, &detail) {
                    continue;
                }
                if let Some(history) = history.as_ref() {
                    let Some(periods) = periods(history, package, pool) else {
                        continue;
                    };
                    if !periods.is_empty() {
                        self.timed_details.insert(id.clone(), periods);
                    }
                }
                self.published.insert(id.clone(), facts);
            }
            self.details.insert(id.clone(), detail);
            self.six_star_rules.insert(id.clone(), rate);
        }
    }

    fn accepts_history(&self, pool: &PoolInfo, detail: &Value) -> bool {
        let id = &pool.pool_id;
        if selection_container(&pool.rule_type).is_some()
            && !self.selections.get(id).is_some_and(|rows| {
                rows.iter().all(|r| {
                    let available = avail_chars(detail, r.rank);
                    let expected = match (pool.rule_type.as_str(), r.rank) {
                        ("FESCLASSIC", _) => 0.5,
                        (_, SIX_STAR) => 1.0,
                        (_, FIVE_STAR) => 0.6,
                        _ => return false,
                    };
                    (r.percent - expected).abs() < 0.001
                        && r.candidates.iter().all(|c| available.contains(c))
                })
            })
        {
            return false;
        }
        if pool.rule_type == "LIMITED"
            && (pool.lmtgsid.is_empty()
                || !self
                    .limited_coin_end
                    .get(&(id.clone(), pool.lmtgsid.clone()))
                    .is_some_and(|v| *v >= pool.end_time))
        {
            return false;
        }

        true
    }
}

fn source(
    package: &Package,
    pool: &PoolInfo,
    authored: Option<&Value>,
    history: Option<&HistoricalRules>,
) -> Option<(Value, Option<Published>)> {
    let id = &pool.pool_id;
    let authored = authored.cloned().or_else(|| {
        (pool.rule_type == "NORMAL")
            .then(|| native_text::from_standard_text(package, id))
            .flatten()
    });

    if let Some(row) = authored {
        return Some((row, None));
    }
    if pool.rule_type == "NEWBEE" {
        return Some((native_text::from_newbee_text(package, id)?, None));
    }
    let (row, facts) = history?.detail(package, pool, pool.open_time)?;
    Some((row, Some(facts)))
}

fn six_star_rule(
    package: &Package,
    pool: &PoolInfo,
    detail: &Value,
    audited: bool,
) -> Option<SixStarRule> {
    if pool.rule_type == SPECIFIED_SIX
        && !generated_detail::matches_specified_six(package, &pool.pool_id, detail)
    {
        return None;
    }
    let base = validate_detail(package, pool, detail)?;
    if !audited {
        return SixStarRule::from_detail(pool, detail, base);
    }
    ((base - 0.02).abs() < 1e-9).then_some(SixStarRule {
        base,
        ramp: Some((50, 0.02)),
    })
}

fn periods(
    history: &HistoricalRules,
    package: &Package,
    pool: &PoolInfo,
) -> Option<BTreeMap<i64, Value>> {
    history
        .changes(pool)
        .into_iter()
        .map(|time| {
            let (row, _) = history.detail(package, pool, time)?;
            validate_detail(package, pool, &row)?;
            Some((time, row))
        })
        .collect()
}
