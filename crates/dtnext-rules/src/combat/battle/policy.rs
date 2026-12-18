use dtnext_data::Package;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;

use crate::RuleError;

/// Rule changes are not represented by the legacy per-stage cost/trust fields.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Timeline {
    free_practice_since: i64,
    full_failure_refund_since: i64,
    net_ap_favor_since: i64,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Settlement {
    pub full_failure_refund: bool,
    pub net_ap_favor: bool,
}

pub(super) struct AtStart {
    pub free_practice: bool,
    pub settlement: Settlement,
}

fn decode(bytes: &[u8]) -> Result<Timeline, RuleError> {
    let timeline: Timeline = dtnext_json::from_slice(bytes)
        .map_err(|e| RuleError::internal(format!("invalid battle-policy rule data: {e}")))?;
    if [
        timeline.free_practice_since,
        timeline.full_failure_refund_since,
        timeline.net_ap_favor_since,
    ]
    .into_iter()
    .any(|ts| ts < 0)
    {
        return Err(RuleError::internal(
            "battle-policy dates must be Unix seconds >= 0",
        ));
    }
    Ok(timeline)
}

fn effective_data(package: &Package) -> (&'static str, &[u8]) {
    const AUDITED: &[u8] = include_bytes!("../../../../../data/rule-data/battle-policy.json");
    match package.rule_data("battle-policy") {
        Some(bytes) => ("external", bytes),
        None => ("builtin", AUDITED),
    }
}

fn timeline(package: &Package) -> Arc<Result<Timeline, RuleError>> {
    package.cached_projection(|| decode(effective_data(package).1))
}

/// 仅用于管理诊断：规则与开战从同一份已加载字节选择并校验。
pub fn battle_policy_diagnostics(package: &Package) -> Value {
    let (source, bytes) = effective_data(package);
    json!({
        "source": source,
        "sha256": dtnext_data::resources::sha256(bytes),
        "valid": timeline(package).as_ref().is_ok(),
    })
}

pub(super) fn at_start(package: &Package, timestamp: i64) -> Result<AtStart, RuleError> {
    let timeline = timeline(package);
    let timeline = timeline.as_ref().as_ref().map_err(Clone::clone)?;
    Ok(AtStart {
        free_practice: timestamp >= timeline.free_practice_since,
        settlement: Settlement {
            full_failure_refund: timestamp >= timeline.full_failure_refund_since,
            net_ap_favor: timestamp >= timeline.net_ap_favor_since,
        },
    })
}

pub(super) fn for_settlement(
    package: &Package,
    pending: &Value,
    started_at: i64,
) -> Result<Settlement, RuleError> {
    // New battles keep the start policy across restart/configuration changes.
    // Older pending entries have only the historical start timestamp.
    let Some(saved) = pending
        .get("historicalRules")
        .filter(|saved| !saved.is_null())
    else {
        return Ok(at_start(package, started_at)?.settlement);
    };
    let (Some(full_failure_refund), Some(net_ap_favor)) = (
        saved["fullFailureRefund"].as_bool(),
        saved["netApFavor"].as_bool(),
    ) else {
        return Err(RuleError::internal("invalid battle policy snapshot"));
    };
    Ok(Settlement {
        full_failure_refund,
        net_ap_favor,
    })
}
