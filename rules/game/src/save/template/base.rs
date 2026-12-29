pub(super) mod comfort;
pub(super) mod entitlements;

use dtnext_rules_core::prelude::*;
use crate::construction;

// 新建满档模板只模拟施工耗时，房型限制、材料、前置和供电仍由建造规则校验。
pub(super) fn seed(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    construction::seed_maxed_slots(state, package, now)?;
    construction::build_new_maxed_base(state, package, now)?;
    crate::sync_normal_gacha(state, Some(package), now, now as u64)?;
    crate::settings::initialize_building_assist_slots(state)?;
    crate::social_ops::initialize_friend_assist_slots(state, Some(package))?;
    require_full_base(state, package)
}

fn require_full_base(state: &mut PlayerState, package: &Package) -> RuleResult {
    let fail = |what: &str| RuleError::internal(format!("Maxed base template incomplete: {what}"));
    let layout = state.get_str(&["building", "layout"]).ok_or_else(|| fail("layout"))?;
    let expected = package.record(construction::BUILDING_TABLE, "Layouts", &layout)
        .and_then(|record| record.list("Slots")).ok_or_else(|| fail("authored slots"))?;
    let slots = state.object_snapshot(&["building", "roomSlots"]).ok_or_else(|| fail("room slots"))?;
    let dorm_capacity = construction::maxed_dorm_capacity(package, &layout)
        .filter(|count| *count > 0).ok_or_else(|| fail("dormitory layout capacity"))?;
    let mut dorms = 0;
    let mut net_power = 0i64;
    for i in 0..expected.len() {
        let id = expected.table(i).and_then(|entry| entry.table("Value"))
            .and_then(|entry| entry.str("Id")).ok_or_else(|| fail("authored slot identity"))?;
        let slot = slots.get(id).ok_or_else(|| fail("missing authored slot"))?;
        let room = slot.get_str("roomId");
        let room = room.as_deref().filter(|room| *room != "NONE")
            .ok_or_else(|| fail("empty authored slot"))?;
        let level = slot.get_i64("level").filter(|level| *level > 0)
            .ok_or_else(|| fail("room level"))?;
        if slot.get_i64("state") != Some(2) { return Err(fail("unfinished room")); }
        if room == "DORMITORY" { dorms += 1; }
        let phase = construction::room_phase(package, room, level).ok_or_else(|| fail("room phase"))?;
        net_power = net_power.checked_add(phase.electricity).ok_or_else(|| fail("power overflow"))?;
        if matches!(room, "ELEVATOR" | "CORRIDOR") { continue; }
        if Some(level) != construction::room_max_level(package, room) { return Err(fail("nonmaximum room level")); }
        let valid = match room {
            "TRADING" => state.get_str(&["building", "rooms", room, id, "strategy"]).as_deref()==Some("O_GOLD"),
            "MANUFACTURE" => crate::manufacture::manufact_capacity(package, level)
                .is_some_and(|capacity|capacity>0 && state.get_i64(&["building", "rooms", room, id, "capacity"])==Some(capacity)),
            "TRAINING" => state.object_row(&["building", "rooms", room, id]).is_some_and(|runtime| {
                runtime.member("trainer").is_some_and(|row| row.is_object())
                    && runtime.member("trainee").is_some_and(|row| row.is_object())
                    && runtime.member("buff").and_then(|buff| buff.member("reduceTimeBd"))
                        .is_some_and(|row| row.is_object())
            }),
            _ => true,
        };
        if !valid { return Err(fail("room runtime")); }
    }
    if net_power < 0 { return Err(fail("net power")); }
    if dorms != dorm_capacity { return Err(fail("incomplete dormitory layout")); }
    let constants = dtnext_rules_core::gamedata::root(package)
        .ok_or_else(|| fail("game constants"))?;
    let width = |field| constants.list(field).map(|slots| slots.len()).filter(|count| *count > 0)
        .ok_or_else(|| fail(field));
    let recruit_slots = width("NormalGachaUnlockPrice")?;
    if !(0..recruit_slots).all(|index|state.get_i64(&["recruit", "normal", "slots", &index.to_string(), "state"])==Some(1)) {
        return Err(fail("unavailable authored public recruitment slot"));
    }
    let assists = width("FriendAssistRarityLimit")?.min(crate::meeting_board::completed_friend_assist_slots(state));
    if assists == 0 || !state.get(&["social", "assistCharList"]).is_some_and(|value|
        value.as_array().is_some_and(|slots|slots.len()==assists && slots.iter().all(serde_json::Value::is_null)))
    {
        return Err(fail("unavailable authored friend assist slot"));
    }
    Ok(())
}
