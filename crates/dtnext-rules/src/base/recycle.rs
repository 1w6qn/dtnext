use dtnext_data::Package;
use dtnext_state::PlayerState;
use crate::{GrantedItem, RuleError};

pub use dtnext_rules_base::recycle::*;

pub fn settle(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    requested: &[String],
) -> Result<Vec<GrantedItem>, RuleError> {
    settle_with(state, package, now, requested, |candidate, rewards| {
        crate::grant::grant_rewards(candidate, Some(package), now, rewards)
    })
}
