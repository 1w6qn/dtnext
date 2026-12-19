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


/// Prepare only immediately safe phases of the same layout diff. The caller owns
/// authorization, stopped-snapshot verification and durable publication.
pub fn prepare_managed_full_base(
    source: &PlayerState,
    package: &Package,
    eligibility: ManagedBasePreviewSource<'_>,
    now: i64,
) -> Result<(Value, Option<PlayerState>), RuleError> {
    let mut report = preview_managed_full_base(source, package, eligibility, now)?;
    report["candidateStatus"] = json!("blocked");
    report["validatedPhaseSteps"] = json!(0);
    report["appliedRoomLevels"] = json!([]);
    report["deferredRoomPhases"] = json!([]);
    report["freePowerAtCandidate"] = report["freePowerNowConservative"].clone();
    if report["blocker"].is_string() {
        return Ok((report, None));
    }
    let Some(mut free) = report["freePowerNowConservative"].as_i64() else {
        report["blocker"] = json!("cannot_verify_existing_power");
        return Ok((report, None));
    };
    if report["unknownOrConflictingSlots"].as_array().is_none_or(|rows| !rows.is_empty()) {
        report["blocker"] = json!("cannot_verify_existing_layout");
        return Ok((report, None));
    }
    let mut staged = source.fork();
    let occupied = slots(&mut staged);
    let Some(labor) = super::maxed_preview::managed_layout_labor_capacity(&mut staged, package, &occupied) else {
        report["blocker"] = json!("cannot_verify_drone_capacity");
        return Ok((report, None));
    };
    // (slot, room, original level, target, highest accepted phase, last deferral)
    let mut todo: Vec<(String, String, i64, i64, i64, Option<String>)> = Vec::new();
    let mut deferred = Vec::new();
    for row in report["frozen"].as_array().into_iter().flatten() {
        let (Some(slot), Some(room), Some(level), Some(target)) = (
            row["slot"].as_str(), row["roomId"].as_str(),
            row["level"].as_i64(), row["suggestedLevel"].as_i64(),
        ) else { continue };
        let natural = row["awaitNaturalCompletion"] == true;
        if natural {
            deferred.push(json!({"slot":slot,"roomId":room,"currentLevel":level,
                "targetLevel":if natural { room_max_level(package, room).max(level) } else { target },
                "reason":"await_natural_completion"}));
        } else if target > level {
            todo.push((slot.to_owned(), room.to_owned(), level, target, level, None));
        }
    }
    for row in report["additions"].as_array().into_iter().flatten() {
        let (Some(slot), Some(room), Some(level)) = (
            row["slot"].as_str(), row["roomId"].as_str(), row["targetLevel"].as_i64(),
        ) else {
            return Err(RuleError::internal("Malformed managed room plan"));
        };
        todo.push((slot.to_owned(), room.to_owned(), 0, level, 0, None));
    }
    // Fund power first, then take one phase per pass across ordinary rooms.
    // Revisit a rejected prerequisite only after at least one real improvement.
    todo.sort_by_key(|(slot, room, ..)| (room != "POWER", slot.clone()));
    let mut count = 0;
    loop {
        let mut progressed = false;
        for (slot, room, _, target, level, blocked) in &mut todo {
            if *level >= *target { continue; }
            let next = *level + 1;
            let phase = room_phase(package, room, next)
                .ok_or_else(|| RuleError::internal("Missing planned construction phase"))?;
            let previous = room_phase(package, room, *level).map_or(0, |p| p.electricity);
            let power_after = free.checked_sub(previous).and_then(|p|p.checked_add(phase.electricity))
                .ok_or_else(|| RuleError::internal("Managed construction power overflow"))?;
            if power_after < 0 {
                *blocked = Some("insufficient_conservative_power".into());
                continue;
            }
            let mut scratch = staged.fork();
            if let Some(reason) = super::maxed_preview::supply_managed_quote(
                &mut scratch, package, &phase.build_cost, labor,
            )? {
                *blocked = Some(reason.into());
                continue;
            }
            let start = now.saturating_sub(phase.build_cost.time.max(1));
            let reject = if *level == 0 {
                let result = build_room(&mut scratch, Some(package), slot, room, start)?;
                (!result.built).then(|| format!("{:?}", result.reject))
            } else {
                let result = upgrade_room(&mut scratch, Some(package), start, slot, next)?;
                (!result.upgraded).then(|| format!("{:?}", result.reject))
            };
            if let Some(reason) = reject {
                *blocked = Some(reason);
                continue;
            }
            if complete_upgrade_room_targeted(&mut scratch, Some(package), slot, next, now)?
                .completed.as_slice() != [slot.as_str()]
            {
                return Err(RuleError::internal("Managed construction failed to finish its validated phase"));
            }
            let mut proposed = staged.fork();
            if !project_prepared_room(&mut proposed, &mut scratch, package, slot, room, *level, next)? {
                *blocked = Some("incompatible_or_busy_room_runtime".into());
                continue;
            }
            if *level > 0 && matches!(room.as_str(), "MANUFACTURE" | "TRADING") {
                if let Some(reason) = verify_busy_room_continuity(&staged, &proposed, package, room, slot)? {
                    *blocked = Some(reason.into());
                    continue;
                }
            }
            staged = proposed;
            free = power_after;
            *level = next;
            *blocked = None;
            count += 1;
            progressed = true;
        }
        if !progressed { break; }
    }
    let mut changed = Vec::new();
    for (slot, room, previous, target, level, reason) in todo {
        if level > previous {
            changed.push(json!({"slot":slot,"roomId":room,"fromLevel":previous,"targetLevel":level}));
        }
        if level < target {
            deferred.push(json!({"slot":slot,"roomId":room,"currentLevel":level,
                "targetLevel":target,"reason":reason.unwrap_or_else(||"phase_not_validated".into())}));
        }
    }
    report["scope"] = json!("offline_managed_base_structure");
    report["validatedPhaseSteps"] = json!(count);
    report["appliedRoomLevels"] = json!(changed);
    report["deferredRoomPhases"] = json!(deferred);
    report["freePowerAtCandidate"] = json!(free);
    report["constructionOrderValidated"] = json!(count > 0);
    let incomplete = !deferred.is_empty()
        || report["roomTypeShortfall"].as_object().is_some_and(|rows| !rows.is_empty());
    report["candidateStatus"] = json!(match (count > 0, incomplete) {
        (true, true) => "partial",
        (true, false) => "ready",
        (false, true) => "blocked",
        (false, false) => "already_ready",
    });
    if count == 0 && incomplete {
        report["blocker"] = json!("no_safe_base_changes_now");
    }
    Ok((report, (count > 0).then_some(staged)))
}

fn project_prepared_room(
    candidate: &mut PlayerState,
    scratch: &mut PlayerState,
    package: &Package,
    slot: &str,
    room: &str,
    previous: i64,
    level: i64,
) -> Result<bool, RuleError> {
    let anchor = ["building", "roomSlots", slot];
    let props = ["building", "rooms", room, slot];
    let Some(before) = candidate.get(&anchor) else { return Ok(false) };
    let Some(after) = scratch.get(&anchor) else { return Ok(false) };
    if after["state"] != 2 || after["roomId"] != room || after["level"] != level
        || !before["charInstIds"].is_array() || before["charInstIds"] != after["charInstIds"]
    {
        return Ok(false);
    }
    let Some(rooms) = candidate.get(&["building", "rooms"]) else {
        return Ok(false);
    };
    if !rooms.as_object().is_some_and(|types| types.iter().all(|(kind, rows)| {
        rows.as_object().is_some_and(|existing| kind == room || !existing.contains_key(slot))
    })) {
        return Ok(false);
    }
    let old = candidate.get(&props);
    let mut expected = if previous == 0 {
        if before["state"] != 0 || before["level"] != 0 || before["roomId"] != "NONE"
            || !before["charInstIds"].as_array().is_some_and(Vec::is_empty)
            || !before["completeConstructTime"].as_i64().is_some_and(|ts|ts <= 0)
            || old.is_some()
        {
            return Ok(false);
        }
        match room {
            "TRAINING" => empty_training_runtime(),
            "TRADING" => json!({"state":1,"strategy":"O_GOLD"}),
            _ => json!({"state":1}),
        }
    } else {
        let Some(old) = old.filter(Value::is_object) else { return Ok(false) };
        if before["state"] != 2 || before["level"] != previous || before["roomId"] != room {
            return Ok(false);
        }
        old
    };
    if room == "MANUFACTURE" {
        let Some(capacity) = crate::manufacture::manufact_capacity(package, level) else { return Ok(false) };
        // Never touch a queue or its counters; the only derived room field is
        // the native output capacity for the new, rule-validated level.
        expected["capacity"] = json!(capacity);
    }
    if scratch.get(&props).as_ref() != Some(&expected) {
        return Ok(false);
    }
    if previous == 0 {
        candidate.set_value(&props, expected)?;
        candidate.set_value(&["building","roomSlots",slot,"roomId"],json!(room))?;
        candidate.set_i64(&["building","roomSlots",slot,"state"],2)?;
    } else if room == "MANUFACTURE" {
        candidate.set_value(&["building","rooms",room,slot,"capacity"], expected["capacity"].clone())?;
    }
    candidate.set_i64(&["building","roomSlots",slot,"level"],level)?;
    Ok(true)
}

/// Before changing an existing live room's phase, validate the pending operation
/// using the production clock on two throwaway forks. No projected queue is
/// persisted, and the scope is the named room and its already-running item.
fn verify_busy_room_continuity(
    original: &PlayerState, proposed: &PlayerState, package: &Package, room: &str, slot: &str,
) -> Result<Option<&'static str>, RuleError> {
    let mut before = original.fork();
    let mut after = proposed.fork();
    let path = ["building","rooms",room,slot];
    let Some(initial) = before.get(&path) else { return Ok(Some("production_runtime_missing")); };
    let manufacture = room == "MANUFACTURE";
    let active = if manufacture {
        initial["formulaId"].as_str().is_some_and(|v| !v.is_empty())
            && (initial["remainSolutionCnt"].as_i64().unwrap_or(0) > 0
                || initial["outputSolutionCnt"].as_i64().unwrap_or(0) > 0)
    } else {
        initial["next"].as_object().is_some_and(|v| !v.is_empty())
            || initial["stock"].as_array().is_some_and(|v| !v.is_empty())
    };
    if !active { return Ok(None); }
    let Some(clock) = crate::accrue::building_clock(&mut before) else {
        return Ok(Some("production_clock_missing"));
    };
    let Some(finish) = initial["completeWorkTime"].as_i64()
        .filter(|ts| *ts > clock && ts.saturating_sub(clock) <= 86_400)
    else { return Ok(Some("await_natural_production_boundary")); };
    let same_context = |a: &mut PlayerState, b: &mut PlayerState| {
        [["building","chars"].as_slice(),["inventory"].as_slice(),["status"].as_slice()]
            .into_iter().all(|path| a.get(path)==b.get(path))
    };
    let stock = initial["stock"].as_array().cloned();
    let output = initial["outputSolutionCnt"].as_i64();
    for when in [finish-1,finish,finish+1,finish+1] {
        crate::accrue::accrue_building_outputs_to(&mut before, Some(package), when)?;
        crate::accrue::accrue_building_outputs_to(&mut after, Some(package), when)?;
        let Some(a) = before.get(&path) else { return Ok(Some("production_runtime_missing")); };
        let Some(mut b) = after.get(&path) else { return Ok(Some("production_runtime_missing")); };
        if !same_context(&mut before, &mut after) { return Ok(Some("production_context_changed")); }
        let derived = if manufacture { "capacity" } else { "stockLimit" };
        if a.get(derived).is_some() && b.get(derived).is_some() { b[derived]=a[derived].clone(); }
        if manufacture {
            let Some(expected)=output.and_then(|count|count.checked_add(i64::from(when>=finish)))
            else { return Ok(Some("manufacture_count_unknown")); };
            if a["outputSolutionCnt"]!=expected || a!=b {
                return Ok(Some("manufacture_completion_changed"));
            }
        } else {
            let Some(initial_stock)=stock.as_ref() else { return Ok(Some("trade_stock_unknown")); };
            let Some(a_stock)=a["stock"].as_array() else { return Ok(Some("trade_stock_unknown")); };
            if a_stock.len()!=initial_stock.len()+usize::from(when>=finish)
                || !a_stock.starts_with(initial_stock) || a["stock"]!=b["stock"] {
                return Ok(Some("pending_trade_completion_changed"));
            }
            // Only after the original order has settled may the following
            // newly-started order use its new-level duration or payload.
            if when>=finish { b["next"]=a["next"].clone(); }
            if a!=b { return Ok(Some("pending_trade_runtime_changed")); }
        }
        if a["completeWorkTime"]!=finish {
            return Ok(Some("production_watcher_changed"));
        }
    }
    Ok(None)
}
