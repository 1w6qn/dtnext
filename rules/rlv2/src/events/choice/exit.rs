use super::*;

pub(crate) struct CursorNode<'a> {
    pub zone_key: String,
    pub index: String,
    pub zone: i64,
    pub x: i64,
    pub y: i64,
    pub node: &'a Value,
}

pub(crate) fn cursor_node(current: &Value) -> Option<CursorNode<'_>> {
    let cursor = &current["player"]["cursor"];
    let zone = cursor["zone"].as_i64()?;
    let x = cursor["position"]["x"].as_i64()?;
    let y = cursor["position"]["y"].as_i64()?;
    let zone_key = zone.to_string();
    let nodes = current["map"]["zones"][&zone_key]["nodes"].as_object()?;
    let (index, node) = nodes.iter().find(|(_, node)| node_position_is(node, x, y))?;
    Some(CursorNode { zone_key, index: index.clone(), zone, x, y, node })
}

pub(crate) fn merge_generated_zones(map: &mut Value, generated: &Value) {
    if map.field_object("zones").is_none() {
        map["zones"] = json!({});
    }
    if let (Some(dst), Some(src)) = (
        map.get_mut("zones").and_then(Value::as_object_mut),
        generated.field_object("zones"),
    ) {
        for (key, zone) in src {
            dst.insert(key.clone(), zone.clone());
        }
    }
}

pub(crate) struct LeaveAdvance {
    pub(crate) map_changed: bool,
    pub(crate) next_state: &'static str,
    pub(crate) events: Vec<Value>,
    pub(crate) pushes: Vec<Value>,
}

impl LeaveAdvance {
    pub(crate) fn apply_transition(self, player: &mut Value, pushes: &mut Vec<Value>) -> bool {
        pushes.extend(self.pushes);
        if self.map_changed {
            let mut pending = PendingQueue::take(player);
            pending.extend(self.events);
            pending.resume(player);
        }
        self.map_changed
    }
}

pub(crate) fn advance_after_node_leave(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    theme: &str,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    seed_event_index: &str,
) -> RuleResult<LeaveAdvance> {
    advance_after_exit(state, pkg, now, theme, detail, current, player, seed_event_index, false)
}

pub(crate) fn advance_after_sky_return(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    seed_event_index: &str,
) -> RuleResult<LeaveAdvance> {
    current["player"]["cursor"] = player["cursor"].clone();
    let mut advance = advance_after_exit(
        state, pkg, now, "rogue_5", detail, current, player, seed_event_index, false,
    )?;
    if !advance.map_changed {
        advance.events.push(coin::transition_draw(
            state, pkg, current, now, "sky-leave",
        )?);
        advance.next_state = "PENDING";
    }
    advance.map_changed = true;
    Ok(advance)
}

pub(crate) fn advance_after_sky_entry(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    event: &str,
) -> RuleResult<LeaveAdvance> {
    if let Some(advance) = sky_return_if_exhausted(state, pkg, now, detail, current, player, event)? {
        return Ok(advance);
    }
    current["player"]["cursor"] = player["cursor"].clone();
    Ok(LeaveAdvance {
        map_changed: true,
        next_state: "PENDING",
        events: vec![coin::transition_draw(state, pkg, current, now, "sky-enter")?],
        pushes: Vec::new(),
    })
}

pub(crate) fn sky_return_if_exhausted(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    seed_event_index: &str,
) -> RuleResult<Option<LeaveAdvance>> {
    let zone = player["cursor"]["zone"].i64_or_zero();
    if !crate::portal::sky_leave_if_exhausted(state, pkg, current, player, zone)? {
        return Ok(None);
    }
    advance_after_sky_return(state, pkg, now, detail, current, player, seed_event_index).map(Some)
}

pub(super) fn advance_after_exit(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    theme: &str,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    seed_event_index: &str,
    quiet_room: bool,
) -> RuleResult<LeaveAdvance> {
    let pool_config = active_pool_config(state, theme)?;
    let mut advance = LeaveAdvance {
        map_changed: false,
        next_state: "WAIT_MOVE",
        events: Vec::new(),
        pushes: Vec::new(),
    };
    let zone = player["cursor"]["zone"].i64_or_zero();
    let sky = crate::portal::is_sky_zone(current, zone);
    let failed = sky && crate::ext::ext_remove(state, &["rlv2", "run", "sky", "failedBattle"])?;
    if theme == "rogue_5" && !failed && player.pointer("/cursor/position/x").is_some() {
        let battle = state.get(&["rlv2", "current", "player", "pending"])
            .is_some_and(|events| events[0]["type"] == "BATTLE_REWARD");
        coin::finish_node_draw(state, pkg, current, player, battle);
    }
    if sky {
        if let (false, Some(x), Some(y)) = (
            failed,
            player["cursor"]["position"]["x"].as_i64(),
            player["cursor"]["position"]["y"].as_i64(),
        ) {
            advance.pushes = crate::portal::finish_sky(
                state, pkg, detail, current, player, zone, &(x * 100 + y).to_string(), now,
            )?;
        }
        if let Some(returned) = sky_return_if_exhausted(
            state, pkg, now, detail, current, player, seed_event_index,
        )? {
            advance.pushes.extend(returned.pushes);
            return Ok(LeaveAdvance { pushes: advance.pushes, ..returned });
        }
        return Ok(advance);
    }
    let Some(CursorNode { index, zone, node, .. }) = cursor_node(current) else {
        return Ok(advance);
    };
    let node_type = node["type"].as_i64();
    let before = exploration::policy::before_zone_flow(state, pkg, theme, detail, current, player, zone, &index, now)?;
    advance.pushes = before.pushes;
    if before.redirected {
        advance.map_changed = true;
        return Ok(advance);
    }
    let entry = match advance_zone_flow(state, pkg, theme, current, player, quiet_room)? {
        ZoneFlow::Stay | ZoneFlow::Returned => return Ok(advance),
        ZoneFlow::Resume(cursor) => {
            player["cursor"] = cursor;
            player["state"] = json!(advance.next_state);
            advance.map_changed = true;
            return Ok(advance);
        }
        ZoneFlow::Enter(entry) => entry,
    };
    advance.map_changed = true;
    let zone = player["cursor"].field_i64("zone").or_internal("离开节点时玩家游标缺少区域编号")?;
    let next_zone = entry.next_zone;
    let returning_to_entrance = entry.replacing_source;
    let map_seed = crate::random::keyed(state, current, "floor", &format!("{next_zone}|{seed_event_index}"));
    let mut floor = exploration::policy::NextFloor {
        state, pkg, theme, detail, current, player, entry: &entry, source_zone: zone,
        node_type, now, seed: map_seed, quiet_room, pool: pool_config.as_ref(),
    };
    if entry.is_grid() {
        advance.pushes.extend(floor.enter_grid()?);
        return Ok(advance);
    }
    let (mut generated, mut truth) = entry.generate_columns(floor.state, pkg, theme, map_seed)?;
    floor.prepare_columns(&mut generated, truth.as_mut())?;
    entry.install_columns(floor.state, floor.current, floor.player, &generated)?;
    floor.after_columns()?;
    if zone > 0 && !returning_to_entrance {
        if floor.count_passed_on_leaving() {
            run_counter_add(floor.state, &["passedZones"], 1);
        }
        crate::collection::pass_zone(floor.state, pkg, floor.current, zone, now)?;
    }
    let continuation = floor.continuation()?;
    advance.next_state = continuation.next_state();
    advance.events = continuation.events;
    advance.pushes.extend(continuation.pushes);
    if let Some(truth) = truth {
        crate::ext::ext_set(state, &["rlv2", "truth", &next_zone.to_string()], truth)?;
    }
    if !returning_to_entrance {
        crate::training::pass_zone(state, current, zone)?;
    }
    player["state"] = json!(advance.next_state);
    Ok(advance)
}
