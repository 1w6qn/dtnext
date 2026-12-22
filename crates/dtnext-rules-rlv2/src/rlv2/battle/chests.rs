use super::super::*;
use dtnext_rules_core::prelude::*;
use std::sync::OnceLock;

const TYPE_FIELDS: [&str; 3] = ["NormBoxTrapId", "RareBoxTrapId", "BadBoxTrapId"];

pub(in crate::rlv2) fn chest_traps<'a>(detail: &Record<'a>) -> [Option<&'a str>; 3] {
    let constants = detail.table("GameConst");
    TYPE_FIELDS.map(|field| constants.as_ref().and_then(|row| row.nonempty_str(field)))
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ChestRules {
    type_weights: [usize; 3],
    guaranteed_count: usize,
}

fn rules() -> RuleResult<&'static ChestRules> {
    static RULES: OnceLock<RuleResult<ChestRules>> = OnceLock::new();
    RULES
        .get_or_init(|| {
            let rules: ChestRules = serde_json::from_value(catalog::table("battleChests").clone())
                .map_err(|e| RuleError::internal(format!("集成战略本地宝箱配置无效：{e}")))?;
            let total = rules
                .type_weights
                .into_iter()
                .try_fold(0usize, usize::checked_add);
            RuleError::internal_if(
                total.is_none_or(|sum| sum == 0) || !(1..=32).contains(&rules.guaranteed_count),
                "集成战略本地宝箱数量或权重无效",
            )?;
            Ok(rules)
        })
        .as_ref()
        .map_err(Clone::clone)
}

pub(in crate::rlv2) fn validate_catalog() -> RuleResult {
    rules().map(|_| ())
}

pub(in crate::rlv2) fn roll_chests(
    detail: &Record<'_>,
    stage: &str,
    rng: &mut SeededRng,
    boost: f64,
    guaranteed: bool,
) -> RuleResult<Value> {
    if detail.table("GameConst").is_none() {
        return Ok(json!({}));
    }
    let traps = chest_traps(detail);
    let slots = detail
        .dict_record("Stages", stage)
        .and_then(|row| row.list("BoxProb"));
    // The package specifies slot rates and trap IDs, not the type weights or
    // the fixed count used by our already-supported guaranteed-chest modes.
    let rules = rules()?;
    let count = if guaranteed {
        rules.guaranteed_count
    } else {
        slots.as_ref().map_or(0, |slots| {
            (0..slots.len())
                .filter(|&i| {
                    slots
                        .f64(i)
                        .is_some_and(|p| rng_chance(rng, (p * boost).min(1.0)))
                })
                .count()
        })
    };
    let mut boxes = Map::new();
    let total = rules.type_weights.iter().sum();
    for _ in 0..count {
        let mut roll = rng_below(rng, total);
        let trap = traps.into_iter()
            .zip(rules.type_weights)
            .find_map(|(trap, weight)| {
                if roll < weight {
                    Some(trap)
                } else {
                    roll -= weight;
                    None
                }
            })
            .expect("validated chest weights");
        if let Some(id) = trap {
            let amount = boxes.get(id).and_then(Value::as_i64).unwrap_or(0);
            boxes.insert(id.into(), json!(amount + 1));
        }
    }
    Ok(Value::Object(boxes))
}
