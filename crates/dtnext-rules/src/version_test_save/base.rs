use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::{construction, RuleError};

/// Only called when creating a new version-test template, never when refreshing a saved roster.
/// Use the normal construction path even for this prebuilt layout: only its elapsed time is
/// simulated. Slots, room limits, phase costs, prerequisite checks and power are content rules.
pub(super) fn seed(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    construction::seed_maxed_slots(state, package, now)?;
    construction::build_new_maxed_base(state, package, now)?;
    crate::sync_normal_gacha(state, Some(package), now, now as u64)?;
    crate::settings::initialize_building_assist_slots(state)?;
    crate::social_ops::initialize_friend_assist_slots(state, Some(package))?;
    Ok(())
}
