use super::{GachaTables, PoolInfo, NEWBEE_POOLS, STANDARD_POOLS};
use crate::{dynamic_value, SPECIFIED_SIX};
use dtnext_rules_core::prelude::*;

pub struct PoolDiagnostics {
    pub validated: bool,
    pub resolution: &'static str,
    pub missing: Vec<&'static str>,
    pub native_fields: Value,
}

impl GachaTables {
    pub const POOL_TABLES: [&'static str; 2] = [STANDARD_POOLS, NEWBEE_POOLS];

    pub fn pool_diagnostics(&self, pool: &PoolInfo, row: &Record<'_>) -> PoolDiagnostics {
        let id = &pool.pool_id;
        let rules = self.rules.get(id);
        let (resolution, missing) = match rules {
            Some(rules) if rules.published_kind.is_some() => ("prts-derived", Vec::new()),
            Some(_) => ("native-text", Vec::new()),
            None => {
                let status = match row.nonempty_str("GachaPoolDetail").map(str::trim) {
                    None | Some("") => "absent-text",
                    Some("-") => "placeholder-text",
                    _ => "unvalidated-text",
                };
                (status, unresolved(&pool.rule_type))
            }
        };
        let native_fields = if pool.rule_type == "NEWBEE" {
            Value::Null
        } else {
            self.native_evidence(row, id)
        };
        PoolDiagnostics {
            validated: rules.is_some(),
            resolution,
            missing,
            native_fields,
        }
    }

    fn native_evidence(&self, row: &Record<'_>, id: &str) -> Value {
        let mut facts = Map::new();
        for field in ["DynMeta", "LimitParam", "LinkageParam"] {
            if let Some(v) =
                dynamic_value(row, field).filter(|v| v.as_object().is_some_and(|o| !o.is_empty()))
            {
                facts.insert(field.to_string(), v);
            }
        }
        if let Some(ranks) = self.selections.get(id) {
            let rates = ranks
                .iter()
                .map(|r| json!({"rank":r.rank, "selectCount":r.count, "groupShare":r.percent}))
                .collect();
            facts.insert("selectedRankRates".to_string(), Value::Array(rates));
        }
        Value::Object(facts)
    }
}

// 可选择名单、保底目标和保底名称不足以证明完整的抽取名单与权重。
fn unresolved(rule: &str) -> Vec<&'static str> {
    let mut fields = vec!["datedFullRosters", "tierRatesAndPityApplicability"];
    match rule {
        "CLASSIC" | "CLASSIC_DOUBLE" => fields.push("datedFeaturedRatesAndGuarantees"),
        "ATTAIN" | "CLASSIC_ATTAIN" => fields.push("nonGuaranteedDrawWeights"),
        "FESCLASSIC" | "SPECIAL" | "BACKFLOW" => fields.push("nonSelectedRostersAndWeights"),
        "LIMITED" => fields.extend([
            "featuredRateSplit",
            "additionalLimitedWeights",
            "datedGuarantees",
        ]),
        "LINKAGE" => fields.extend(["featuredMembersAndRates", "datedTargetAndGuarantees"]),
        SPECIFIED_SIX => fields.push("remainingTierAndTicketRules"),
        _ => fields.extend(["featuredMembersAndRates", "datedGuarantees"]),
    }
    fields
}
