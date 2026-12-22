use super::*;

pub(in crate::rlv2) enum ZoneFlow {
    Stay,
    Returned,
    Resume(Value),
    Enter(FloorEntry),
}

/// What happens after the current node resolves. Gameplay effects and queue
/// publication stay at their existing phase in the event reducer.
pub(in crate::rlv2) struct FloorEntry {
    pub(in crate::rlv2) next_zone: i64,
    pub(in crate::rlv2) recalled: bool,
    pub(in crate::rlv2) chased: bool,
    pub(in crate::rlv2) returning_to_rogue_1: bool,
    pub(in crate::rlv2) retained: bool,
    topology: map::MapTopology,
    source_zone: i64,
    source_map_key: String,
}

impl FloorEntry {
    pub(in crate::rlv2) fn is_grid(&self) -> bool {
        self.topology == map::MapTopology::WalkableGrid
    }

    pub(in crate::rlv2) fn generate_columns(
        &self, state: &mut PlayerState, pkg: &Package, theme: &str, seed: u64,
    ) -> RuleResult<(Value, Option<Value>)> {
        RuleError::internal_if(self.is_grid(), "网格区不能以列布局生成")?;
        if self.retained {
            return Ok((json!({"zones":{}}), None));
        }
        if self.returning_to_rogue_1 {
            return return_to_rogue_1_floor(state, pkg, self.source_zone, seed);
        }
        generate_run_zone(state, pkg, theme, self.next_zone, seed)
    }

    pub(in crate::rlv2) fn install_columns(
        &self, state: &mut PlayerState, current: &mut Value, player: &mut Value, generated: &Value,
    ) -> RuleResult {
        RuleError::internal_if(self.is_grid(), "网格区不能以列布局安装")?;
        if self.returning_to_rogue_1 {
            let key = self.source_map_key.as_str();
            let replacement = &generated["zones"][key]["nodes"];
            // A frenzy replacement reuses the wire zone key. Remove old node
            // fields explicitly so a delta consumer does not retain stale data.
            if let Some(nodes) = current["map"]["zones"][key]["nodes"].as_object() {
                for (index, node) in nodes {
                    let path = ["rlv2", "current", "map", "zones", key, "nodes", index.as_str()];
                    if replacement.get(index).is_none() {
                        state.remove_value_with_delta(&path)?;
                    } else if let Some(fields) = node.as_object() {
                        for field in fields.keys().filter(|field| replacement[index].get(*field).is_none()) {
                            state.remove_value_with_delta(&[
                                "rlv2", "current", "map", "zones", key, "nodes", index, field,
                            ])?;
                        }
                    }
                }
            }
            crate::ext::ext_remove(state, &["rlv2", "truth", key])?;
        }
        let mut map = current.get("map").cloned().unwrap_or_else(|| json!({"zones":{}}));
        super::super::choice::merge_generated_zones(&mut map, generated);
        current["map"] = map;
        player["cursor"] = json!({"zone":self.next_zone,"position":null});
        Ok(())
    }
}

/// Called under the existing scene/battle reward transaction. Keeps special
/// exits and same-region recalls distinct from ordinary floor advancement.
pub(in crate::rlv2) fn advance_zone_flow(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    current: &mut Value,
    player: &mut Value,
    quiet_room: bool,
) -> RuleResult<ZoneFlow> {
    use super::super::{event_kind::{BATTLE_BOSS, VISIBLE_END, VISIBLE_PATH}, rogue_6_mechanics};
    let Some(cursor) = super::super::choice::cursor_node(current) else { return Ok(ZoneFlow::Stay) };
    let topology = map::topology(theme).or_bad_request("缺少当前主题的地图驱动")?;
    let map_key = cursor.zone_key;
    let x = cursor.x;
    let kind = cursor.node.field_i64("type");
    let beaten_boss = kind == Some(BATTLE_BOSS) && cursor.node["zone_end"] == true;
    let zone = player["cursor"]["zone"].as_i64().or_internal("离开节点时玩家游标缺少区域编号")?;
    let mut chased = false;
    match topology {
        map::MapTopology::WalkableGrid => {
            if super::super::portal::in_grid_portal(state, zone) {
                return Ok(ZoneFlow::Stay);
            }
            chased = rogue_6_mechanics::take_hunt_clear(state, zone)?;
            if !quiet_room && !chased && !beaten_boss && !matches!(kind, Some(VISIBLE_END | VISIBLE_PATH)) {
                return Ok(ZoneFlow::Stay);
            }
        }
        map::MapTopology::DirectedColumns => {
            let end = current["map"]["zones"][&map_key]["nodes"].object_values()
                .filter_map(node_pos_x).max().unwrap_or(x);
            if x < end {
                return Ok(ZoneFlow::Stay);
            }
        }
    }
    if super::super::portal::leave_hidden(state, pkg, current, player, zone)? {
        return Ok(ZoneFlow::Returned);
    }
    let map_id = current["map"]["zones"][&map_key].field_str("id").unwrap_or_default();
    if map_id.starts_with("zone_s_") {
        if theme == super::super::rogue_3_story::THEME {
            run_counter_add(state, &["passedZones"], 1);
        }
        let origin = super::super::portal::trace_origin(player, zone)
            .or_bad_request("传送区域缺少返回位置")?;
        player["cursor"] = origin;
        return Ok(ZoneFlow::Returned);
    }
    let returning_to_rogue_1 = theme == "rogue_1" && map_id.starts_with("portal_zone_");
    let recalled = topology == map::MapTopology::WalkableGrid && (1000..1004).contains(&zone)
        && rogue_6_mechanics::take_recall(state, current)?;
    let Some(next_zone) = map::next_main_floor(theme, current, zone, recalled, returning_to_rogue_1) else {
        return Ok(ZoneFlow::Stay);
    };
    let target = topology.zone_index(next_zone).or_internal("目标区域编号溢出")?;
    let retained = if recalled || returning_to_rogue_1 {
        None
    } else {
        saved_floor_cursor(current, player, target, topology == map::MapTopology::WalkableGrid)?
    };
    if let Some(cursor) = retained.as_ref().filter(|cursor| cursor["position"].is_object()) {
        return Ok(ZoneFlow::Resume(cursor.clone()));
    }
    Ok(ZoneFlow::Enter(FloorEntry {
        next_zone, recalled, chased, returning_to_rogue_1,
        retained: retained.is_some(), topology, source_zone: zone, source_map_key: map_key,
    }))
}
