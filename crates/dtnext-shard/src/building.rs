use anyhow::Result;
use dtnext_data::Package;
use dtnext_rules::{SynthesisOutcome, WorkshopRng};
use dtnext_state::PlayerState;

use crate::resources::ShardResources;

pub(super) fn is_stationed_instance(player: &mut PlayerState, target: i64) -> bool {
    player
        .object_keys(&["building", "roomSlots"])
        .unwrap_or_default()
        .iter()
        .any(|slot| {
            player
                .get(&["building", "roomSlots", slot, "charInstIds"])
                .and_then(|ids| ids.as_array().cloned())
                .is_some_and(|ids| ids.iter().any(|id| id.as_i64() == Some(target)))
        })
}

pub(super) fn apply_workshop(
    state: &mut PlayerState,
    resources: &ShardResources,
    package: &Package,
    now: i64,
    formula_id: &str,
    times: i64,
    rng: &mut impl WorkshopRng,
) -> Result<SynthesisOutcome, dtnext_rules::RuleError> {
    let event_time = now;
    let clock = dtnext_rules::accrue::building_clock(state);
    let now = now.max(clock.unwrap_or(now));
    if clock.is_some() {
        dtnext_rules::accrue::accrue_building_outputs_to(state, Some(package), now)?;
    }
    let Some(plan) = dtnext_rules::plan_workshop_synthesis(
        state,
        &resources.workshop_formulas,
        &resources.workshop_bonus,
        &resources.item_catalog,
        &resources.char_names,
        package,
        formula_id,
        times,
        rng,
    )? else {
        return Ok(SynthesisOutcome::default());
    };
    let outcome = dtnext_rules::apply_workshop_synthesis(state, package, event_time, &plan)?;
    dtnext_rules::workshop_synth::enable_fixed_workshop_charge(state, now)?;
    dtnext_rules::workshop_synth::enable_workshop_bonus_decode(state, now)?;
    dtnext_rules::workshop::apply_workshop_projection(state, package)?;
    if outcome.gained > 0 {
        let _ = dtnext_rules::mission_on_workshop_synthesis(state, package, &plan.item_id, outcome.gained);
    }
    if !plan.bonus.is_empty() {
        let _ = dtnext_rules::mission_on_workshop_ex_bonus(state, package);
    }
    if plan.applied > 0 {
        dtnext_rules::medal_progress::settle_counter_medals(
            state, package, now, "BuildingWorkshopSynthesisGroupByID",
        )?;
        if clock.is_some() {
            dtnext_rules::recompute_char_scales_at(state, Some(package), now)?;
        }
    }
    Ok(outcome)
}

pub(super) fn batch_push(path: &str, num: usize) -> Option<Vec<u8>> {
    (num > 0).then(|| serde_json::json!([{"path":path,"payload":{"num":num}}]).to_string().into_bytes())
}

pub(super) fn assist_favor_push(ids: impl IntoIterator<Item = i64>) -> Option<Vec<u8>> {
    let messages: Vec<_> = ids.into_iter().map(|id| serde_json::json!({
        "path":"buildingAssistFullFavor","payload":{"charInstId":id},
    })).collect();
    (!messages.is_empty()).then(|| serde_json::Value::Array(messages).to_string().into_bytes())
}
