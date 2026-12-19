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
    require_full_base(state, package)
}

/// Fail closed when the authored layout cannot actually support the complete
/// template. Do not make missing or unusable rooms look finished by counters.
fn require_full_base(state: &mut PlayerState, package: &Package) -> Result<(), RuleError> {
    let fail = |what: &str| RuleError::internal(format!("Maxed base template incomplete: {what}"));
    let layout = state.get_str(&["building", "layout"]).ok_or_else(|| fail("layout"))?;
    let expected = package.record(construction::BUILDING_TABLE, "Layouts", &layout)
        .and_then(|record| record.list("Slots")).ok_or_else(|| fail("authored slots"))?;
    let slots = state.get(&["building", "roomSlots"]).ok_or_else(|| fail("room slots"))?;
    let slots = slots.as_object().ok_or_else(|| fail("room slots"))?;
    let mut net_power = 0i64;
    for i in 0..expected.len() {
        let id = expected.table(i).and_then(|entry| entry.table("Value"))
            .and_then(|entry| entry.str("Id")).ok_or_else(|| fail("authored slot identity"))?;
        let slot = slots.get(id).ok_or_else(|| fail("missing authored slot"))?;
        let room = slot["roomId"].as_str().filter(|room| *room != "NONE")
            .ok_or_else(|| fail("empty authored slot"))?;
        let level = slot["level"].as_i64().filter(|level| *level > 0)
            .ok_or_else(|| fail("room level"))?;
        if slot["state"] != 2 { return Err(fail("unfinished room")); }
        let phase = construction::room_phase(package, room, level).ok_or_else(|| fail("room phase"))?;
        net_power = net_power.checked_add(phase.electricity).ok_or_else(|| fail("power overflow"))?;
        if matches!(room, "ELEVATOR" | "CORRIDOR") { continue; }
        if level != construction::room_max_level(package, room) { return Err(fail("nonmaximum room level")); }
        let valid = match room {
            "TRADING" => state.get_str(&["building", "rooms", room, id, "strategy"]).as_deref()==Some("O_GOLD"),
            "MANUFACTURE" => crate::manufacture::manufact_capacity(package, level)
                .is_some_and(|capacity|capacity>0 && state.get_i64(&["building", "rooms", room, id, "capacity"])==Some(capacity)),
            "TRAINING" => state.get(&["building", "rooms", room, id]).is_some_and(|runtime|
                runtime["trainer"].is_object() && runtime["trainee"].is_object()
                    && runtime["buff"]["reduceTimeBd"].is_object()),
            _ => true,
        };
        if !valid { return Err(fail("room runtime")); }
    }
    if net_power < 0 { return Err(fail("net power")); }
    if !(0..4).all(|index|state.get_i64(&["recruit", "normal", "slots", &index.to_string(), "state"])==Some(1)) {
        return Err(fail("four available public recruitment slots"));
    }
    if !state.get(&["social", "assistCharList"]).is_some_and(|value|
        value.as_array().is_some_and(|slots|slots.len()==3 && slots.iter().all(serde_json::Value::is_null)))
    {
        return Err(fail("three available friend assist slots"));
    }
    Ok(())
}
