use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::{activities::missions, RuleError};

/// Initialize ordinary eligibility and reconcile only progress proven by the
/// freshly generated template. Run after roster, stages, and base are seeded.
/// No settlement, attendance claim, or reward-confirmation command is called.
pub(super) fn seed(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let mut draft = state.fork();

    // Use the same server day, registration cohort, and availability windows
    // as first login. In particular, daily refresh can open today's check-in,
    // but does not simulate sign-in on other days or issue a reward.
    crate::checkin::refresh_daily(&mut draft, package, now)?;
    crate::open_server::refresh_daily(&mut draft, package, now)?;
    crate::open_server::v3::refresh_daily(&mut draft, package, now)?;

    crate::mission::refresh_missions(&mut draft, package, now)?;

    // These normal rules read real event windows, entry eligibility, and
    // saved stage facts. They do not convert battle counters into receipts.
    missions::refresh_act9d0_missions(&mut draft, package, now)?;
    missions::refresh_default_activity_missions(&mut draft, package, now)?;
    missions::refresh_firework_missions(&mut draft, package, now)?;
    missions::refresh_act46side_missions(&mut draft, package, now)?;

    *state = draft;
    Ok(())
}
