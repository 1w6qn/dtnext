use super::*;

pub(super) fn explorer_available(state: &mut PlayerState, current: &Value) -> bool {
    if has_relic(current, PACT) {
        return false;
    }
    match crate::ext::ext_get_i64(state, EXPLORER).unwrap_or(0) {
        0 => true,
        1 => has_relic(current, OMEN),
        _ => false,
    }
}

pub(crate) fn register_island(
    state: &mut PlayerState,
    zone: &str,
    nodes: &[String],
) -> RuleResult {
    crate::ext::ext_set(state, &[ISLANDS, &[zone]].concat(), json!(nodes))?;
    Ok(())
}

pub(crate) fn is_island(state: &mut PlayerState, zone: &str, node: &str) -> bool {
    crate::ext::ext_get(state, &[ISLANDS, &[zone]].concat()).is_some_and(|nodes| {
        nodes.array_items()
            .any(|entry| entry.as_str() == Some(node))
    })
}

pub(crate) fn stage_scene(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    node: &Value,
    kind: i64,
) -> Option<String> {
    if let Some(attachments) = node["attach"].as_array() {
        let node_type = pkg.enum_name("enum__Torappu_RoguelikeEventType", kind)?;
        let mut scenes = attachments.iter().filter_map(Value::as_str)
            .filter_map(|id| relic_buffs(pkg, THEME, id))
            .flatten()
            .filter(|buff| buff.key == "change_node_content" && buff.label_value("node") == Some(node_type))
            .filter_map(|buff| buff.text("id"))
            .filter(|id| detail.dict_record("ChoiceScenes", id).is_some());
        let scene = scenes.next()?;
        return scenes.all(|other| other == scene).then_some(scene);
    }
    if kind != INCIDENT {
        return None;
    }
    if crate::ext::ext_get_i64(state, EXPLORER) == Some(1)
        && crate::ext::ext_get_i64(state, RESCUE_SEEN).is_none()
        && !has_relic(current, OMEN)
        && !has_relic(current, PACT)
    {
        return Some("scene_ro6_revive_enter".to_owned());
    }
    if has_relic(current, PILGRIMAGE)
        && !has_relic(current, BLUEPRINT)
        && node["fts"].is_null()
        && matches!(
            current["player"]["cursor"]["zone"].as_i64(),
            Some(1002..=1005)
        )
        && rng_below(
            &mut SeededRng::new(crate::random::keyed(
                state, current, "rogue_6.blueprint",
                &format!("{}|{}", current["player"]["cursor"]["zone"], node["index"]),
            )),
            4,
        ) == 0
    {
        return Some("scene_ro6_end5_enter".to_owned());
    }
    None
}

struct FloorAttachment<'a> {
    marker: &'a str,
    zone: &'a str,
    node: &'a str,
    count: usize,
    stage: Option<&'a str>,
    unlock_relic: Option<&'a str>,
    not_hold_relic: Option<&'a str>,
    not_hold_feature: Option<&'a str>,
}

impl<'a> FloorAttachment<'a> {
    fn read(row: Record<'a>) -> Option<Self> {
        if row.str("Key") != Some("zone_into_node_attach_buff") {
            return None;
        }
        let board = row.list("Blackboard")?;
        let text = |key| board.find_by_str("Key", key)?.nonempty_str("ValueStr");
        let count = board.find_by_str("Key", "limit")?.f32("Value")?;
        if !count.is_finite() || count.fract() != 0.0 || count < 1.0 || count > i16::MAX as f32 {
            return None;
        }
        Some(Self {
            marker: text("id")?, zone: text("zone_id")?, node: text("node")?,
            count: count as usize, stage: text("stage_id"), unlock_relic: text("unlock_relic_id"),
            not_hold_relic: text("not_hold_relic_id"), not_hold_feature: text("not_hold_feature_id"),
        })
    }
}

pub(crate) fn fate_marker<'a>(detail: &Record<'a>, zone: &str) -> Option<&'a str> {
    let feature = detail.dict_record("Relics", "rogue_6_end_2_trigger_1")?;
    let mut rows = feature.records("Buffs").filter_map(FloorAttachment::read)
        .filter(|row| row.zone == zone && row.node == "STORY_HIDDEN" && row.count == 1);
    let marker = rows.next()?.marker;
    detail.dict_record("Items", marker)?;
    rows.next().is_none().then_some(marker)
}

pub(crate) fn prepare_clues(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    nodes: &mut Map<String, Value>,
    zone: &str,
    map_seed: u64,
    pushes: &mut Vec<Value>,
) {
    let mut rng = SeededRng::new(map_seed ^ 0x616d_6f72_7068);
    let choose = |rng: &mut SeededRng, nodes: &Map<String, Value>, kind| {
        let candidates: Vec<_> = nodes
            .iter()
            .filter(|(_, node)| {
                node["type"].as_i64() == Some(kind)
                    && node["attach"].is_null()
                    && !node["stage"]
                        .as_str()
                        .is_some_and(|stage| stage.ends_with("_dlc1"))
            })
            .map(|(id, _)| id.clone())
            .collect();
        candidates.get(rng_below(rng, candidates.len())).cloned()
    };
    let informant = base_routes_unlocked(state, current)
        && crate::ext::ext_get_i64(state, INFORMANT).is_none();
    let expedition = has_expedition_ending_relic(pkg, current);
    let mut plans = Vec::new();
    for entry in detail.records("Relics") {
        let Some(feature) = entry.str("Key") else { continue };
        let pre_event = feature.starts_with("rogue_6_end_2_preEvent_layer_");
        if !(pre_event && informant || feature.starts_with("rogue_6_end_3_relic_trigger_") && expedition) {
            continue;
        }
        let Some(authored) = entry.table("Value") else { continue };
        for effect in authored.records("Buffs").filter_map(FloorAttachment::read) {
            if effect.zone != zone
                || detail.dict_record("Items", effect.marker).is_none()
                || effect.not_hold_relic.is_some_and(|id| has_relic(current, id))
                || effect.not_hold_feature.is_some_and(|id| has_relic(current, id))
                || effect.stage.is_some_and(|stage| detail.dict_record("Stages", stage).is_none())
            {
                continue;
            }
            // The pre-event unlocks this relic; it does not require holding it.
            // Keep the original normal-clear gate and stop once it was resolved.
            if pre_event && !effect.unlock_relic.is_some_and(|id| {
                detail.dict_record("Relics", id).is_some() && !has_relic(current, id)
            }) {
                continue;
            }
            let order = match (pre_event, effect.node) {
                (true, "INCIDENT") => 0,
                (false, "INCIDENT") => 1,
                (false, "BATTLE_NORMAL") => 2,
                (false, "SACRIFICE") => 3,
                _ => continue,
            };
            if let Some(kind) = pkg.enum_value("enum__Torappu_RoguelikeEventType", effect.node) {
                plans.push((order, kind, effect));
            }
        }
    }
    // Match the legacy first-roll order, not the serialization order.
    plans.sort_by_key(|(order, _, _)| *order);
    for (_, kind, effect) in plans {
        for _ in 0..effect.count {
            let Some(id) = choose(&mut rng, nodes, kind) else { break };
            let node = &mut nodes[&id];
            crate::rogue_6_mechanics::attach(node, effect.marker);
            pushes.push(push::buoy_appeared(effect.marker));
            if let Some(stage) = effect.stage {
                node["stage"] = json!(stage);
            }
        }
    }
}
