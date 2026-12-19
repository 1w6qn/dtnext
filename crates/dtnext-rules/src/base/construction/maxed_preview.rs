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
    let mut draft = source.fork();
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
    let occupied = slots(&mut draft);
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
                            && blueprint_allows(&mut draft, package, id, room)
                            && !blueprint_allows(&mut draft, package, id, "MANUFACTURE")
                            && !blueprint_allows(&mut draft, package, id, "TRADING"))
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
                    let valid = |id: &str| report.office_slot_choices.iter().any(|v| v == id);
                    let reserved = |id: &str| {
                        standard.iter().any(|(kind, slot)| *kind != "HIRE" && slot == id)
                    };
                    let selected = if let Some(selected) = office_slot {
                        (valid(selected) && !reserved(selected)).then_some(selected)
                    } else if valid(standard_office) {
                        Some(standard_office)
                    } else {
                        report.office_slot_choices.iter().map(String::as_str).find(|id| !reserved(id))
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
        if !blueprint_allows(&mut draft, package, slot, room)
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

    // Simulate ordinary sequential prices on the fork. The same recorded drone
    // balance is available after natural regeneration between independent works;
    // a phase may not consume more drones than that checked balance. Materials
    // and currency, unlike drone regeneration, are checked cumulatively.
    let labor_path = ["building", "status", "labor", "value"];
    let labor = draft.get_i64(&labor_path).unwrap_or(0).max(0);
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
        draft.set_i64(&labor_path, labor)?;
        let start = now.saturating_sub(step.ordinary_cost.time.max(1));
        let reject = if step.target_level == 1 {
            let result = build_room(&mut draft, Some(package), &step.slot, step.room, start)?;
            (!result.built).then(|| format!("{:?}", result.reject))
        } else {
            let result = upgrade_room(&mut draft, Some(package), start, &step.slot, step.target_level)?;
            (!result.upgraded).then(|| format!("{:?}", result.reject))
        };
        if let Some(reason) = reject {
            report.blocker = Some(format!("{} Lv.{}: {reason}", step.room, step.target_level));
            return Ok(report);
        }
        if complete_upgrade_room_targeted(&mut draft, Some(package), &step.slot, step.target_level, now)?
            .completed.len() != 1
        {
            report.blocker = Some(format!("{} cannot be completed with the normal construction rule", step.room));
            return Ok(report);
        }
        report.validated_steps += 1;
    }
    Ok(report)
}
