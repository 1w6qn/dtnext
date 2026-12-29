use dtnext_rules_core::prelude::*;

pub use dtnext_rules_base::recycle::*;

pub fn settle(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    requested: &[String],
) -> RuleResult<Vec<RewardBundle>> {
    settle_with(state, package, now, requested, |candidate, rewards| {
        crate::grant_rewards(candidate, Some(package), now, rewards)
    })
}
