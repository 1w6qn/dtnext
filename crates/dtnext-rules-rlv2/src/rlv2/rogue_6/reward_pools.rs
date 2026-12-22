use dtnext_rules_core::prelude::*;

/// Records a pool granted by an accepted automatic trigger, not a pending player
/// choice. Unknown quantities stay unknown; no item or claim is created.
pub(in crate::rlv2) fn defer(
    state: &mut PlayerState,
    phase: &str,
    trigger: &str,
    source: &str,
    pool: &str,
    count: Option<i64>,
) -> RuleResult {
    if count.is_some_and(|n| n <= 0) {
        return Ok(());
    }
    let receipt = ["rlv2", "run", "deferredAutomaticRewards", phase, trigger, source, pool];
    if crate::ext::ext_get(state, &receipt).is_none() {
        crate::ext::ext_set(state, &receipt, json!({"pool":pool,"count":count,"claimed":false}))?;
    }
    Ok(())
}

// A named pool in a buff or scene is a reference, not a membership/weight
// table. Item rarity alone does not establish the authoritative distribution.
pub(in crate::rlv2) fn missing(pool: &str) -> RuleError {
    RuleError::bad_request(format!("当前原包没有黑流树海奖励池 {pool} 的成员与抽取权重，未执行该操作"))
}
