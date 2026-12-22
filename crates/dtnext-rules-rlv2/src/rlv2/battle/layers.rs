use dtnext_rules_core::prelude::*;

use crate::rlv2::content;

/// Held, unspent relic instances are the owners of their authored counters.
/// Collect changes first: dispatch borrows the current run.
pub(in crate::rlv2) fn advance(
    pkg: &Package, current: &mut Value, theme: &str, key: &str,
    mut delta: impl FnMut(&str, &super::super::RelicBuff) -> Option<i64>,
) -> bool {
    let changes: Vec<_> = content::active_relic_buffs(pkg, current, theme)
        .filter_map(|(slot, buffs)| {
            let buff = buffs.iter().find(|buff| buff.key == key)?;
            let cap = buff.num("max").filter(|n| n.is_finite() && *n >= 0.0)? as i64;
            let step = delta(slot, buff).filter(|step| *step != 0)?;
            let layer = &current["inventory"]["relic"][slot]["layer"];
            let old = layer.as_i64().filter(|n| *n >= 0)
                .unwrap_or_else(|| buff.num("init").unwrap_or_default() as i64).clamp(0, cap);
            let next = old.saturating_add(step).clamp(0, cap);
            (old != next).then_some((slot.as_str().to_owned(), next))
        }).collect();
    for (slot, next) in &changes {
        current["inventory"]["relic"][slot]["layer"] = json!(next);
    }
    !changes.is_empty()
}
