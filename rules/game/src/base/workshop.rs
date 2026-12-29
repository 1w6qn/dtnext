pub use dtnext_rules_base::workshop::*;
use dtnext_rules_core::prelude::*;
use crate::{SynthesisOutcome, WorkshopRng};

pub fn synthesize(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    formula_id: &str,
    times: i64,
    rng: &mut impl WorkshopRng,
) -> RuleResult<SynthesisOutcome> {
    let event_time = now;
    let clock = crate::accrue::building_clock(state);
    let now = now.max(clock.unwrap_or(now));
    if clock.is_some() {
        crate::accrue::accrue_building_outputs_to(state, Some(package), now)?;
    }
    let Some(plan) = crate::plan_workshop_synthesis(state, package, formula_id, times, rng)? else {
        return Ok(SynthesisOutcome::default());
    };
    let outcome = crate::apply_workshop_synthesis(state, package, event_time, &plan)?;
    crate::workshop_synth::enable_fixed_workshop_charge(state, now)?;
    crate::workshop_synth::enable_workshop_bonus_decode(state, now)?;
    apply_workshop_projection(state, package)?;
    if outcome.gained > 0 {
        crate::mission_on_workshop_synthesis(state, package, &plan.item_id, outcome.gained)?;
    }
    if !plan.bonus.is_empty() {
        crate::mission_on_workshop_ex_bonus(state, package)?;
    }
    if plan.applied > 0 {
        crate::medal_progress::settle_counter_medals(
            state,
            package,
            now,
            "BuildingWorkshopSynthesisGroupByID",
        )?;
        if clock.is_some() {
            crate::recompute_char_scales_at(state, Some(package), now)?;
        }
    }
    Ok(outcome)
}
