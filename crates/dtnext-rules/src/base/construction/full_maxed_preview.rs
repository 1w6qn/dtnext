use super::*;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

mod matching;

/// Inspect a launcher-authorized old managed save against the same package.
/// Only immutable diagnostics leave this function: projected levels, power
/// and compatible empty slots are not a runnable construction schedule.
pub fn preview_managed_full_base(
    source: &PlayerState,
    package: &Package,
    eligibility: ManagedBasePreviewSource<'_>,
    now: i64,
) -> Result<Value, RuleError> {
    let mut view = source.fork();
    let matches = match eligibility {
        ManagedBasePreviewSource::StoredManagedTemplate => {
            view.get_str(crate::version_test_save::MANAGED_ROSTER).as_deref()
                == Some(package.content_hash.as_str())
        }
        ManagedBasePreviewSource::VerifiedLauncherSelection { package_hash } => {
            package_hash == package.content_hash
        }
    };
    if !matches || package.content_hash.is_empty() {
        return Ok(json!({"applied":false,"blocker":"managed_source_or_package_not_verified"}));
    }
    let layout = view.get_str(&["building", "layout"]).unwrap_or_else(|| "v0".into());
    let root = package.root_record(BUILDING_TABLE, "clz_Torappu_BuildingData")
        .ok_or_else(|| RuleError::internal("Missing building content"))?;
    let meeting = root.str("MeetingSlotId")
        .ok_or_else(|| RuleError::internal("Missing reception anchor"))?;
    let control = root.str("ControlSlotId")
        .ok_or_else(|| RuleError::internal("Missing control anchor"))?;
    let defs = package.record(BUILDING_TABLE, "Layouts", &layout)
        .and_then(|entry| entry.list("Slots"))
        .ok_or_else(|| RuleError::bad_request("Unknown existing layout"))?;
    let mut baseline = PlayerState::default_minimal();
    baseline.set_value(&["building","layout"], Value::from(layout.as_str()))?;
    seed_maxed_slots(&mut baseline, package, now)?;
    let standard = plan_maxed_base_layout(&mut baseline, package, meeting)?;
    let canonical: BTreeMap<_,_> = standard.iter().map(|(room,slot)| (slot.clone(),*room)).collect();
    let mut quota: BTreeMap<&str,usize> = BTreeMap::new();
    for (room, _) in &standard { *quota.entry(*room).or_default() += 1; }
    let occupied = slots(&mut view);
    if occupied.is_empty() {
        return Ok(json!({"applied":false,"blocker":"existing_layout_unavailable"}));
    }
    let rooms = view.get(&["building","rooms"]);
    let mut authored = BTreeSet::new();
    let mut frozen = Vec::new();
    let mut empty = Vec::new();
    let mut uncleared = Vec::new();
    let mut conflicts = Vec::new();
    let mut unknown = Vec::new();
    let mut current_power = Some(0i64);
    let mut projected_power = Some(0i64);
    for (slot, row) in &occupied {
        let Some(room) = row["roomId"].as_str() else { continue };
        if room != "NONE" {
            if let Some(count) = quota.get_mut(room) { *count = count.saturating_sub(1); }
        }
        if room == "MEETING" && slot != meeting {
            conflicts.push(json!({"slot":slot,"actual":room,"expectedSlot":meeting,"reason":"reception_anchor_mismatch"}));
        }
    }
    for i in 0..defs.len() {
        let Some(def) = defs.table(i).and_then(|entry| entry.table("Value")) else {continue};
        let Some(slot) = def.str("Id").filter(|id| !id.is_empty()) else {continue};
        if !authored.insert(slot) {
            return Err(RuleError::internal("Duplicate authored building slot"));
        }
        let preferred = canonical.get(slot).copied();
        let fitting: Vec<_> = quota.keys().copied().filter(|room|
            ((slot == meeting) == (*room == "MEETING")) && blueprint_allows(&mut view, package, slot, room)
        ).collect();
        let Some(original) = occupied.get(slot) else {
            uncleared.push(json!({"slot":slot,"canonicalRoom":preferred,"compatibleRooms":fitting,
                "reason":"not_in_existing_cleared_slots"}));
            continue;
        };
        let Some(room) = original["roomId"].as_str() else {
            unknown.push(json!({"slot":slot,"reason":"room_type_missing"}));
            current_power = None;
            projected_power = None;
            continue;
        };
        if room == "NONE" {
            let runtime_occupied = rooms.as_ref().and_then(Value::as_object).is_none_or(|types|
                types.values().any(|rows| rows.as_object().is_none_or(|rows|rows.contains_key(slot))));
            if original["state"] == 0 && original["level"] == 0
                && original["completeConstructTime"].as_i64().is_some_and(|ts|ts <= 0)
                && original["charInstIds"].as_array().is_some_and(Vec::is_empty)
                && !runtime_occupied {
                empty.push((slot.to_owned(), fitting));
            } else {
                unknown.push(json!({"slot":slot,"reason":"empty_slot_has_conflicting_state"}));
            }
            continue;
        }
        let expected = if slot == control { Some("CONTROL") } else { preferred };
        if expected.is_some_and(|expected| expected != room) {
            conflicts.push(json!({"slot":slot,"actual":room,"canonicalRoom":expected,
                "reason":"preserve_existing_room"}));
        }
        let status = original["state"].as_i64();
        let level = original["level"].as_i64();
        let level_power = level.and_then(|level| room_phase(package,room,level)).map(|p|p.electricity);
        let present = match (status,level,level_power) {
            (Some(2),_,p) => p,
            (Some(1),Some(l),Some(p)) => Some(p.min(room_phase(package,room,l-1).map_or(0,|p|p.electricity))),
            _ => None,
        };
        let max = room_max_level(package, room);
        let known_room = (slot == control && room == "CONTROL")
            || passage_room(def.i64("Category")) == Some(room)
            || (slot != meeting || room == "MEETING") && (room != "MEETING" || slot == meeting)
                && blueprint_allows(&mut view, package, slot, room);
        let suggested = if status == Some(2) && known_room
                && level.is_some_and(|l| l > 0 && l <= max) && room_phase(package,room,max).is_some() {
            Some(max)
        } else { level };
        let future = if status == Some(2) {
            suggested.and_then(|l| room_phase(package,room,l)).map(|p|p.electricity)
        } else { present };
        current_power = current_power.zip(present).and_then(|(a,b)|a.checked_add(b));
        projected_power = projected_power.zip(future).and_then(|(a,b)|a.checked_add(b));
        if !known_room {
            current_power = None;
            projected_power = None;
        }
        if present.is_none() || !known_room {
            unknown.push(json!({"slot":slot,"reason":"existing_room_not_safely_projectable"}));
        }
        let runtime = rooms.as_ref().and_then(|all|all.get(room)).and_then(|by_type|by_type.get(slot));
        let number = |key|runtime.and_then(|r|r.get(key)).and_then(Value::as_i64);
        let staff_count = original["charInstIds"].as_array().into_iter().flatten()
            .filter(|v|v.as_i64().is_some_and(|n|n>0)).count();
        let order_count = runtime.and_then(|r|r.get("stock")).and_then(Value::as_array).map(Vec::len);
        let production_active = match room {
            "MANUFACTURE" => runtime.and_then(|r|r.get("formulaId")).and_then(Value::as_str)
                .is_some_and(|id|!id.is_empty())
                && (number("remainSolutionCnt").unwrap_or(0)>0 || number("outputSolutionCnt").unwrap_or(0)>0),
            "TRADING" => order_count.unwrap_or(0)>0
                || runtime.and_then(|r|r.get("next")).and_then(Value::as_object).is_some_and(|v|!v.is_empty()),
            _ => false,
        };
        frozen.push(json!({"slot":slot,"roomId":room,"stage":status,
            "level":level,"suggestedLevel":suggested,"staffCount":staff_count,
            "awaitNaturalCompletion":status==Some(1),"runningProductionOrTrade":production_active,
            "preserveRuntime":true,"requiresProductionCoordination":production_active && suggested>level,
            "constructFinish":if status==Some(1) {
                original["completeConstructTime"].as_i64() } else {None},
            "formulaId":runtime.and_then(|r|r.get("formulaId")).and_then(Value::as_str),
            "pendingProductionPlans":number("outputSolutionCnt"),
            "remainingProductionPlans":number("remainSolutionCnt"),"readyTradeOrders":order_count,
            "powerNow":present,"powerIfSuggestedLevel":future}));
    }
    for id in occupied.keys().filter(|id|!authored.contains(id.as_str())) {
        unknown.push(json!({"slot":id,"reason":"slot_not_in_same_layout"}));
        current_power = None;
        projected_power = None;
    }
    empty.sort_by(|a,b|a.0.cmp(&b.0));
    let needs: Vec<_> = quota.iter().map(|(room,n)|(*room,*n)).collect();
    let assignment = matching::match_empty_rooms(&empty,&needs,&canonical);
    let mut additions = Vec::new();
    let mut unmatched = Vec::new();
    let selected: BTreeMap<_,_> = assignment.iter().map(|(slot,room)|(slot.as_str(),*room)).collect();
    for (slot, room) in &assignment {
        let count = quota.get_mut(room).ok_or_else(||RuleError::internal("Unknown selected room type"))?;
        *count = count.checked_sub(1).ok_or_else(||RuleError::internal("Projection exceeded room count"))?;
        let level = room_max_level(package,room);
        let phase = room_phase(package,room,level)
            .ok_or_else(||RuleError::internal("Cannot verify suggested room phase"))?;
        projected_power = projected_power.and_then(|total|total.checked_add(phase.electricity));
        additions.push(json!({"slot":slot,"roomId":room,"targetLevel":level,
            "standardLocation":canonical.get(slot)==Some(room),"phasePower":phase.electricity,
            "phasePrerequisites":(1..=level).filter_map(|lv|room_phase(package,room,lv)
                .map(|p|json!({"level":lv,"unlockCondition":p.unlock_cond_id}))).collect::<Vec<_>>() }));
    }
    for (slot, fits) in &empty {
        if !selected.contains_key(slot.as_str()) {
            unmatched.push(json!({"slot":slot,"compatibleRooms":fits,"canonicalRoom":canonical.get(slot)}));
        }
    }
    quota.retain(|_,n|*n>0);
    Ok(json!({"applied":false,"layout":layout,"scope":"read_only_layout_difference",
        "constructionOrderValidated":false,"freePowerNowConservative":current_power,
        "freePowerAtProjectedLevels":projected_power,"frozen":frozen,"additions":additions,
        "unmatchedClearedSlots":unmatched,"unclearedSlots":uncleared,
        "roomTypeShortfall":quota,"canonicalConflicts":conflicts,"unknownOrConflictingSlots":unknown}))
}
