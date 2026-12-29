use dtnext_rules_core::prelude::*;
use dtnext_rules_core::ext::{ext_get, ext_get_i64, ext_remove, ext_set_i64, ONBOARDING_PHASE, ONBOARDING_STARTED};

const PENDING: i64 = 1;

pub fn mark_new(state: &mut PlayerState) -> RuleResult {
    if ext_get(state, ONBOARDING_PHASE).is_none() {
        ext_set_i64(state, ONBOARDING_PHASE, PENDING)?;
    }
    Ok(())
}

pub fn pending(state: &mut PlayerState) -> bool {
    ext_get_i64(state, ONBOARDING_PHASE) == Some(PENDING)
}

pub fn started(state: &mut PlayerState) -> bool {
    ext_get_i64(state, ONBOARDING_PHASE) == Some(ONBOARDING_STARTED)
}

pub(crate) fn clear(state: &mut PlayerState) -> RuleResult {
    ext_remove(state, ONBOARDING_PHASE)?;
    Ok(())
}

pub(crate) fn mark_started(state: &mut PlayerState) -> RuleResult {
    ext_set_i64(state, ONBOARDING_PHASE, ONBOARDING_STARTED)?;
    Ok(())
}
