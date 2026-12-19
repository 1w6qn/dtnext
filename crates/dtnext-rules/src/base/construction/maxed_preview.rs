use super::*;

#[derive(Debug, PartialEq, Eq)]
pub struct ManagedBaseSlotStep {
    pub room: &'static str,
    pub slot: String,
    pub target_level: i64,
    pub ordinary_cost: BuildCost,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ManagedBasePreview {
    pub steps: Vec<ManagedBaseSlotStep>,
    pub validated_steps: usize,
    pub office_slot_choices: Vec<String>,
    pub current_free_power: Option<i64>,
    pub final_free_power: Option<i64>,
    pub blocker: Option<String>,
}

/// 来源由离线调用方选定。旧启动器槽必须先由本机控制面核对为托管满配，
/// 此枚举不是鉴权凭据，不能由请求参数或用户档自述构造资格。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManagedBasePreviewSource<'a> {
    StoredManagedTemplate,
    VerifiedLauncherSelection { package_hash: &'a str },
}

/// Preview an explicit offline operation on an existing managed test template.
/// The input is never modified and no usable patch is returned. The construction
/// rules run on a private fork; ordinary prices are quotes, not a receipt.
pub fn preview_managed_base_office_and_meeting(
    source: &PlayerState,
    package: &Package,
    eligibility: ManagedBasePreviewSource<'_>,
    office_slot: Option<&str>,
    now: i64,
) -> Result<ManagedBasePreview, RuleError> {
    simulate_managed_base(&mut source.fork(), package, eligibility, office_slot, now)
}

/// Prepare an all-or-nothing, offline managed-template change. The outer
/// launcher must establish eligibility and hold the committed-save lease.
/// Ordinary construction on the scratch fork validates the plan; no debit,
/// event, timer, or unrelated change produced by that simulation is applied.
pub fn prepare_managed_base_office_and_meeting(
    source: &PlayerState,
    package: &Package,
    eligibility: ManagedBasePreviewSource<'_>,
    office_slot: Option<&str>,
    now: i64,
) -> Result<(ManagedBasePreview, Option<PlayerState>), RuleError> {
    let mut simulation = source.fork();
    let mut report = simulate_managed_base(&mut simulation, package, eligibility, office_slot, now)?;
    if report.blocker.is_some() || report.steps.is_empty() {
        return Ok((report, None));
    }
    if report.validated_steps != report.steps.len() {
        return Err(RuleError::internal("Managed base simulation did not validate every phase"));
    }
    let mut staged = source.fork();
    for room in ["MEETING", "HIRE"] {
        let Some(last) = report.steps.iter().rfind(|step| step.room == room) else {
            continue;
        };
        if let Err(reason) = stage_managed_room(source, &mut simulation, &mut staged, last)? {
            report.blocker = Some(reason);
            return Ok((report, None));
        }
    }
    Ok((report, Some(staged)))
}

fn stage_managed_room(
    source: &PlayerState,
    simulation: &mut PlayerState,
    staged: &mut PlayerState,
    step: &ManagedBaseSlotStep,
) -> Result<Result<(), String>, RuleError> {
    // PlayerState::get may decode lazy partitions; only read from a private fork.
    let mut original = source.fork();
    let room = step.room;
    let slot = step.slot.as_str();
    let slot_path = ["building", "roomSlots", slot];
    let runtime_path = ["building", "rooms", room, slot];
    let before = original.get(&slot_path);
    let after = simulation.get(&slot_path);
    let runtime_before = original.get(&runtime_path);
    let runtime_after = simulation.get(&runtime_path);
    let reject = || format!("{room} {slot} has incompatible or conflicting runtime data");
    let Some((before, after)) = before.zip(after) else {
        return Ok(Err(reject()));
    };
    if after["state"] != 2 || after["roomId"] != room || after["level"] != step.target_level {
        return Ok(Err(reject()));
    }
    if before["roomId"] == "NONE" {
        if before["state"] != 0
            || before["level"] != 0
            || !before["completeConstructTime"].as_i64().is_some_and(|time| time <= 0)
            || !before["charInstIds"].as_array().is_some_and(Vec::is_empty)
            || runtime_before.is_some()
            || runtime_after.as_ref() != Some(&serde_json::json!({"state":1}))
        {
            return Ok(Err(reject()));
        }
        let Some(rooms) = original.get(&["building", "rooms"]) else {
            return Ok(Err(reject()));
        };
        if !rooms.as_object().is_some_and(|types| types.values().all(|rows| {
            rows.as_object().is_some_and(|rows| !rows.contains_key(slot))
        })) {
            return Ok(Err(reject()));
        }
        staged.set_i64(&["building", "rooms", room, slot, "state"], 1)?;
        staged.set_value(&["building", "roomSlots", slot, "roomId"], Value::from(room))?;
        staged.set_i64(&["building", "roomSlots", slot, "state"], 2)?;
    } else if before["roomId"] != room || before["state"] != 2
        || !runtime_before.as_ref().is_some_and(Value::is_object)
        || runtime_before != runtime_after
    {
        return Ok(Err(reject()));
    }
    staged.set_i64(&["building", "roomSlots", slot, "level"], step.target_level)?;
    let history_path = ["building", "maxLevelReached", room];
    if ext_get(staged, &history_path).is_some_and(|value| !value.is_i64()) {
        return Ok(Err(reject()));
    }
    touch_max_level(staged, room, step.target_level)?;
    Ok(Ok(()))
}

fn simulate_managed_base(
    draft: &mut PlayerState,
    package: &Package,
    eligibility: ManagedBasePreviewSource<'_>,
    office_slot: Option<&str>,
    now: i64,
) -> Result<ManagedBasePreview, RuleError> {
    let mut report = ManagedBasePreview::default();
    let matches = match eligibility {
        ManagedBasePreviewSource::StoredManagedTemplate => {
            draft.get_str(crate::version_test_save::MANAGED_ROSTER).as_deref()
                == Some(package.content_hash.as_str())
        }
        ManagedBasePreviewSource::VerifiedLauncherSelection { package_hash } => {
            package_hash == package.content_hash
        }
    };
    if !matches || package.content_hash.is_empty() {
        report.blocker = Some("仅可预览对应此资源包的已核实托管满配档".into());
        return Ok(report);
    }
    let occupied = slots(draft);
    let Some(meeting) = package.root_record(BUILDING_TABLE, "clz_Torappu_BuildingData")
        .and_then(|root| root.str("MeetingSlotId"))
    else {
        report.blocker = Some("Content does not identify a unique reception room slot".into());
        return Ok(report);
    };
    if occupied.is_empty() {
        report.blocker = Some("Existing base layout unavailable".into());
        return Ok(report);
    }

    // Never spend power that an unfinished generator might produce later.
    // Reserve the full draw of an unfinished load, so the candidate remains
    // valid both before and after that unrelated work finishes.
    let mut free = 0i64;
    for room in occupied.values() {
        let Some(id) = room["roomId"].as_str() else {
            report.blocker = Some("Existing room blueprint is unknown".into());
            return Ok(report);
        };
        if id == "NONE" {
            continue;
        }
        let Some(level) = room["level"].as_i64().filter(|n| *n > 0) else {
            report.blocker = Some("Existing room phase is unknown".into());
            return Ok(report);
        };
        let Some(phase) = room_phase(package, id, level) else {
            report.blocker = Some("Existing room phase is absent in this resource package".into());
            return Ok(report);
        };
        let status = room["state"].as_i64().unwrap_or(-1);
        let power = match status {
            2 => phase.electricity,
            1 => {
                let previous = room_phase(package, id, completed_slot_level(status, level))
                    .map_or(0, |p| p.electricity);
                previous.min(phase.electricity)
            }
            _ => {
                report.blocker = Some("Existing room construction status is unknown".into());
                return Ok(report);
            }
        };
        free = free.saturating_add(power);
    }
    report.current_free_power = Some(free);
    let mut final_free = free;
    for room in ["MEETING", "HIRE"] {
        let existing: Vec<_> = occupied.iter().filter(|(_, v)| v["roomId"].as_str() == Some(room)).collect();
        let (slot, level) = match existing.as_slice() {
            [(id, v)] if v["state"].as_i64() == Some(2) => {
                let level = v["level"].as_i64().unwrap_or(0);
                if (room == "MEETING" && id.as_str() != meeting)
                    || (room == "HIRE" && office_slot.is_some_and(|requested| requested != id.as_str()))
                {
                    report.blocker = Some(format!("Existing {room} must not be moved"));
                    return Ok(report);
                }
                (id.as_str(), level)
            }
            [] => {
                if room == "MEETING" {
                    (meeting, 0)
                } else {
                    report.office_slot_choices = occupied.iter().filter_map(|(id, v)| {
                        (id != meeting && v["state"].as_i64() == Some(0)
                            && v["roomId"].as_str() == Some("NONE")
                            && blueprint_allows(draft, package, id, room)
                            && !blueprint_allows(draft, package, id, "MANUFACTURE")
                            && !blueprint_allows(draft, package, id, "TRADING"))
                            .then_some(id.clone())
                    }).collect();
                    report.office_slot_choices.sort_unstable();
                    let mut baseline = PlayerState::default_minimal();
                    if let Some(layout) = draft.get_str(&["building", "layout"]) {
                        baseline.set_value(&["building", "layout"], Value::String(layout))?;
                    }
                    seed_maxed_slots(&mut baseline, package, now)?;
                    let standard = plan_maxed_base_layout(&mut baseline, package, meeting)?;
                    let standard_office = standard.iter().find_map(|(kind, id)| {
                        (*kind == "HIRE").then_some(id.as_str())
                    });
                    let Some(standard_office) = standard_office else {
                        report.blocker = Some("同版满配布局没有可验证的办公室位置".into());
                        return Ok(report);
                    };
                    let reserved = |id: &str| {
                        standard.iter().any(|(kind, slot)| *kind != "HIRE" && slot == id)
                    };
                    let mut available = report.office_slot_choices.iter().map(String::as_str)
                        .filter(|id| !reserved(id));
                    let selected = if let Some(requested) = office_slot {
                        available.find(|id| *id == requested)
                    } else {
                        available.clone().find(|id| *id == standard_office)
                            .or_else(|| available.next())
                    };
                    let Some(selected) = selected else {
                        report.blocker = Some("No compatible office slot outside the occupied or otherwise reserved layout".into());
                        return Ok(report);
                    };
                    (selected, 0)
                }
            }
            _ => {
                report.blocker = Some(format!("{room} is under construction or has ambiguous existing slots"));
                return Ok(report);
            }
        };
        if !blueprint_allows(draft, package, slot, room)
            || level == 0 && !occupied.get(slot).is_some_and(|v| v["state"] == 0 && v["roomId"] == "NONE")
            || !existing.is_empty() && level < 1
        {
            report.blocker = Some(format!("{room} does not have a confirmed compatible slot"));
            return Ok(report);
        }
        let max = room_max_level(package, room);
        let Some(top) = room_phase(package, room, max).filter(|_| max >= level) else {
            report.blocker = Some(format!("{room} has no compatible maximum phase"));
            return Ok(report);
        };
        let prior = room_phase(package, room, level).map_or(0, |p| p.electricity);
        final_free += top.electricity - prior;
        for phase in level+1..=max {
            let Some(phase_def) = room_phase(package, room, phase) else {
                report.blocker = Some(format!("{room} phase {phase} is missing"));
                return Ok(report);
            };
            report.steps.push(ManagedBaseSlotStep {
                room, slot: slot.to_owned(), target_level: phase, ordinary_cost: phase_def.build_cost,
            });
        }
    }
    report.final_free_power = Some(final_free);
    // Check both entry phases first. If the layout cannot accommodate all upgrades,
    // the reported prefix still distinguishes immediately reachable prerequisites
    // from later phases which must not be entered.
    report.steps.sort_by_key(|step| step.target_level);

    // The preset does not purchase a room with the player's balance.
    // Feed ordinary construction its exact same-content prices privately;
    // the physical drone limit is still computed from actual unlocked slots.
    let Some(labor_capacity) = managed_layout_labor_capacity(draft, package, &occupied) else {
        if !report.steps.is_empty() {
            report.blocker = Some("Cannot verify drone capacity for the existing layout".into());
        }
        return Ok(report);
    };
    let mut safe_free = free;
    for step in &report.steps {
        let previous = room_phase(package, step.room, step.target_level - 1).map_or(0, |p| p.electricity);
        let target = room_phase(package, step.room, step.target_level)
            .ok_or_else(|| RuleError::internal("Missing known managed room phase"))?.electricity;
        safe_free = safe_free.saturating_add(target.saturating_sub(previous));
        if safe_free < 0 {
            report.blocker = Some(format!("{} Lv.{} needs {} more available power",
                step.room, step.target_level, -safe_free));
            return Ok(report);
        }
        if let Some(reason) = supply_managed_quote(draft, package, &step.ordinary_cost, labor_capacity)? {
            report.blocker = Some(format!("{} Lv.{}: {reason}", step.room, step.target_level));
            return Ok(report);
        }
        let start = now.saturating_sub(step.ordinary_cost.time.max(1));
        let reject = if step.target_level == 1 {
            let result = build_room(draft, Some(package), &step.slot, step.room, start)?;
            (!result.built).then(|| format!("{:?}", result.reject))
        } else {
            let result = upgrade_room(draft, Some(package), start, &step.slot, step.target_level)?;
            (!result.upgraded).then(|| format!("{:?}", result.reject))
        };
        if let Some(reason) = reject {
            report.blocker = Some(format!("{} Lv.{}: {reason}", step.room, step.target_level));
            return Ok(report);
        }
        if complete_upgrade_room_targeted(draft, Some(package), &step.slot, step.target_level, now)?
            .completed.len() != 1
        {
            report.blocker = Some(format!("{} cannot be completed with the normal construction rule", step.room));
            return Ok(report);
        }
        report.validated_steps += 1;
    }
    Ok(report)
}

pub(super) fn managed_layout_labor_capacity(
    draft: &mut PlayerState,
    package: &Package,
    occupied: &serde_json::Map<String, Value>,
) -> Option<i64> {
    let root = package.root_record(BUILDING_TABLE, "clz_Torappu_BuildingData")?;
    let control = root.str("ControlSlotId")?;
    // FlatBuffers omits the ordinary zero default, as in seed_maxed_slots.
    let mut capacity = root.i64("InitMaxLabor").unwrap_or(0).max(0);
    let layout = draft.get_str(&["building", "layout"]).unwrap_or_else(|| "v0".into());
    let definitions = package.record(BUILDING_TABLE, "Layouts", &layout)?.list("Slots")?;
    let mut seen = std::collections::HashSet::new();
    for i in 0..definitions.len() {
        let Some(definition) = definitions.table(i).and_then(|row| row.table("Value")) else {
            continue;
        };
        let Some(slot) = definition.str("Id").filter(|id| !id.is_empty()) else {
            continue;
        };
        if !seen.insert(slot) {
            return None;
        }
        if slot != control && occupied.contains_key(slot) {
            capacity = capacity.checked_add(definition.i64("ProvideLabor").unwrap_or(0).max(0))?;
        }
    }
    Some(capacity)
}

pub(super) fn supply_managed_quote(
    draft: &mut PlayerState,
    package: &Package,
    cost: &BuildCost,
    labor_capacity: i64,
) -> Result<Option<&'static str>, RuleError> {
    use dtnext_rules_core::item::{Resource, item_type_name};
    use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
    if cost.labor < 0 || cost.labor > labor_capacity {
        return Ok(Some("phase exceeds the legal drone capacity of the existing layout"));
    }
    for item in &cost.items {
        let ty = package.enum_name(ITEM_TYPE_ENUM, item.ty);
        let metadata = item_type_name(package, &item.id);
        let ordinary = match ty {
            Some("GOLD") => item.ty == ITEM_TYPE_GOLD && metadata.as_deref() == Some("GOLD"),
            Some("MATERIAL") => metadata.as_deref() == Some("MATERIAL"),
            _ => false,
        };
        if item.count <= 0 || !ordinary {
            return Ok(Some("phase has an unsupported ordinary construction cost"));
        }
    }
    let Some(totals) = Resource::totals(cost.items.iter().map(|item| {
        (Resource::material(&item.id, item.ty == ITEM_TYPE_GOLD), item.count)
    })) else {
        return Ok(Some("phase construction cost is too large"));
    };
    for (resource, count) in totals {
        match resource {
            Resource::Wallet(currency) => { draft.wallet_set(currency, count)?; }
            Resource::Inventory(id) => { draft.inventory_set(id, count)?; }
            Resource::Consumable(_, _) => return Ok(Some("consumables are not valid construction costs")),
        }
    }
    draft.set_i64(&["building", "status", "labor", "value"], cost.labor)?;
    Ok(None)
}
