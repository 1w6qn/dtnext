//! Standard permanent Integrated Strategies progress for the new maxed seed.

use dtnext_data::Package;
use dtnext_rules_core::tables::RLV2_TABLE;
use dtnext_state::PlayerState;
use serde_json::Value;

use crate::{RuleError, rlv2};

/// Start each available theme at its current sample ceiling and redeem the
/// ordinary earned ladder. Do not purchase levels or make a run/ending record.
pub(super) fn seed(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    let mut draft = state.fork();
    let mut themes = package.keys(RLV2_TABLE, "Topics").unwrap_or_default();
    themes.sort_unstable();
    let context = rlv2::context(package);
    for theme in themes {
        if !package
            .record(RLV2_TABLE, "Topics", &theme)
            .and_then(|topic| topic.i64("StartTime"))
            .is_some_and(|start| start <= now)
        {
            continue;
        }
        let Some(detail) = package.record(RLV2_TABLE, "Details", &theme) else {
            continue;
        };
        let Some(init) = detail.records("Init").find(|row| row.i64("ModeId") == Some(2)) else {
            continue;
        };
        rlv2::ensure_outer_theme(&mut draft, package, &theme, &detail, &init)?;
        let Some(cap) = rlv2::sample_cap(package, &theme, now).filter(|&cap| cap > 0) else {
            continue;
        };
        let bp = ["rlv2", "outer", &theme, "bp"];
        if !draft.get(&bp).is_some_and(|value| value.is_object()) {
            continue;
        }
        let mut ids: Vec<_> = detail
            .records("Milestones")
            .filter(|row| {
                row.i64("TokenNum")
                    .is_some_and(|token| (0..=cap).contains(&token))
            })
            .filter_map(|row| row.str("Id").filter(|id| !id.is_empty()).map(str::to_owned))
            .collect();
        ids.sort_unstable();
        ids.dedup();
        if ids.is_empty() {
            continue;
        }
        let point = ["rlv2", "outer", &theme, "bp", "point"];
        if draft.get_i64(&point).unwrap_or(0) < cap {
            draft.set_i64(&point, cap)?;
        }
        rlv2::claim_samples(&mut draft, &context, now, &theme, &ids)?;
        if ids.iter().any(|id| {
            !draft
                .get(&["rlv2", "outer", &theme, "bp", "reward", id])
                .is_some_and(|value| value.as_i64() == Some(1) || value == Value::Bool(true))
        }) {
            return Err(RuleError::internal(format!(
                "Integrated Strategies sample claim incomplete for {theme}"
            )));
        }
    }
    rlv2::seed_template_mode_access(&mut draft, &context, now)?;
    rlv2::seed_template_sarkaz_node_upgrades(&mut draft, &context, now)?;
    *state = draft;
    Ok(())
}
