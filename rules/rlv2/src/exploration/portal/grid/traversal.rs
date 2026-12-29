use super::*;
use crate::{monthly, rogue_6_relics::triggers};

impl GridRoute<'_> {
    pub(super) fn record_visits(&self, draft: &mut RouteDraft<'_>) -> RuleResult {
        let plan = self.plan;
        let map_key = &plan.map_key;
        let map = &mut draft.map;
        if plan.wandering_resident {
            let target = &mut map["zones"][map_key]["nodes"][self.last];
            target["type"] = json!(plan.base_kind);
            if let Some(stage) = &plan.covered_stage {
                target["stage"] = stage.clone();
            } else {
                target
                    .as_object_mut()
                    .expect("validated map node")
                    .remove("stage");
            }
        }
        let node_type = |id: &str, destination: i64| {
            if id == self.last {
                Some(destination)
            } else {
                map["zones"][map_key]["nodes"][id]["type"].as_i64()
            }
        };
        let base_kinds = || {
            plan.path_without_origin()
                .filter_map(|id| node_type(id, plan.base_kind))
        };
        bands::record_geology_nodes(draft.state, self.pkg, &draft.current, base_kinds())?;
        triggers::record_visit_kinds(draft.state, self.pkg, base_kinds())?;
        // 在清图、移动流窜居民前按实际路径入账，包括载具改点和隧道出口。
        let mut trace = draft.current["player"]["trace"]
            .as_array_mut()
            .map(std::mem::take)
            .unwrap_or_default();
        for id in plan.path() {
            let kind = node_type(id, plan.kind).or_internal("网格路线节点缺少类型")?;
            let position = &map["zones"][map_key]["nodes"][id]["pos"];
            let cursor = json!({"zone": plan.zone, "position": position});
            crate::exploration::append_trace_step(draft.state, &mut trace, cursor, kind)?;
            monthly::visit_node(draft.state, self.pkg, kind);
        }
        draft.current["player"]["trace"] = Value::Array(trace);
        Ok(())
    }

    pub(super) fn clear_passed(&self, draft: &mut RouteDraft<'_>) -> RuleResult {
        let plan = self.plan;
        let map_key = &plan.map_key;
        let module_key = &plan.module_key;
        let mut passed = BTreeSet::from([plan.origin.as_str()]);
        passed.extend(plan.route.iter().map(String::as_str));
        passed.remove(self.last);
        for id in passed {
            let map_node = &mut draft.map["zones"][map_key]["nodes"][id];
            let grid_node =
                &mut draft.current["module"]["gridZone"]["zones"][module_key]["nodes"][id];
            let kind = node_kind(map_node, grid_node).unwrap_or(EMPTY_GLADE);
            if !is_revisitable(kind)
                && kind != EMPTY_GLADE
                && !deferred_story(map_node, grid_node)
                && !(self.ordinary_zone && self.weather.is_eye(id))
            {
                draft.changed.insert(id.to_string());
                map_node["type"] = json!(EMPTY_GLADE);
                map_node["visibility"] = json!(0);
                if map_node
                    .as_object_mut()
                    .and_then(|node| node.remove("stage"))
                    .is_some()
                {
                    draft.state.remove_value_with_delta(&[
                        "rlv2", "current", "map", "zones", map_key, "nodes", id, "stage",
                    ])?;
                }
                if grid_node.pointer("/content/savage").is_some() {
                    draft.state.remove_value_with_delta(&[
                        "rlv2", "current", "module", "gridZone", "zones", module_key, "nodes", id,
                        "content", "savage",
                    ])?;
                }
                grid_node["content"] = json!({});
                grid_node["state"] = json!(GRID_FINISHED);
            }
        }
        Ok(())
    }

    pub(super) fn traverse(&self, draft: &mut RouteDraft<'_>, radius: usize) {
        let plan = self.plan;
        let map_key = &plan.map_key;
        let module_key = &plan.module_key;
        let map = &mut draft.map;
        let current = &mut draft.current;
        let mut reveal = BTreeSet::new();
        let mut rain_ap = false;
        let opens_scene = current
            .pointer("/player/pending/0/type")
            .and_then(Value::as_str)
            == Some("SCENE");
        for id in plan.path() {
            let map_node = &mut map["zones"][map_key]["nodes"][id];
            map_node["fts"] = json!(self.now);
            let grid_node = &mut current["module"]["gridZone"]["zones"][module_key]["nodes"][id];
            let kind = if id == self.last {
                plan.base_kind
            } else {
                node_kind(map_node, grid_node).unwrap_or(EMPTY_GLADE)
            };
            if kind == RAIN_VIEW && grid_node["state"].as_i64() != Some(GRID_FINISHED) {
                rain_ap = true;
            }
            let next_state = if is_revisitable(kind)
                && kind != EMPTY_GLADE
                && (id == self.last || id == self.landing || grid_node["state"] == GRID_RECURSIVE)
            {
                GRID_RECURSIVE
            } else if id == self.last && opens_scene {
                // PC 2.7.91 的 CheckPending 按重载后的节点类型开页，FINISHED 会把事件节点视为林间空地。
                GRID_NOT_REACHED
            } else {
                GRID_FINISHED
            };
            if grid_node["state"].as_i64() != Some(next_state) {
                grid_node["state"] = json!(next_state);
                draft.changed.insert(id.clone());
            }
            reveal.insert(id.clone());
            if kind == RAIN_VIEW {
                let nodes = map["zones"][map_key]["nodes"]
                    .as_object()
                    .expect("validated map nodes");
                reveal.extend(dynamics::nearby(nodes, id, radius).cloned());
            } else {
                reveal.extend(
                    dynamics::neighbours(map_node)
                        .filter(|neighbour| !self.weather.blocks_natural_reveal(neighbour)),
                );
            }
        }
        if let Some(ap) = rain_ap.then(|| watchtower_ap(self.pkg)).flatten() {
            current["module"]["gridZone"]["stepRemain"] =
                json!(plan.remaining_ap.saturating_add(ap));
        }
        for id in reveal {
            if let Some(map_node) = map["zones"][map_key]["nodes"].get_mut(&id) {
                map_node["visibility"] = json!(0);
            }
        }
    }

    pub(super) fn refresh_zone(&self, draft: &mut RouteDraft<'_>) -> RuleResult<i64> {
        let plan = self.plan;
        let map_key = &plan.map_key;
        let module_key = &plan.module_key;
        let zone = plan.zone;
        let landing = self.landing;
        let map = &mut draft.map;
        let current = &mut draft.current;
        if plan
            .vehicle
            .as_ref()
            .is_some_and(|vehicle| vehicle.change_kind.is_some())
        {
            let content = if is_shop(plan.kind) {
                json!({"shop": {"goods": []}})
            } else {
                json!({})
            };
            current["module"]["gridZone"]["zones"][module_key]["nodes"][self.last]["content"] =
                content;
            map["zones"][map_key]["nodes"][self.last]["type"] = json!(plan.kind);
        }
        if let Some(exit) = &plan.tunnel_exit {
            draft.changed.insert(exit.clone());
        }
        if plan.route.iter().any(|id| id != &plan.origin) {
            dynamics::step_bandits(
                draft.state,
                self.pkg,
                map,
                current,
                map_key,
                landing,
                &mut draft.changed,
            )?;
            if !self.ordinary_zone {
                let detail = self
                    .pkg
                    .rogue_detail("rogue_6")
                    .or_internal("黑流树海主题缺失")?;
                refresh_blind_spot(
                    draft.state,
                    &detail,
                    plan,
                    map,
                    current,
                    &mut draft.changed,
                )?;
            }
        }
        draft.changed.extend(reveal_walkable(
            draft.state,
            map,
            &current["module"],
            map_key,
            landing,
            &self.weather,
        ));
        if plan.vehicle.is_some() {
            let nodes = map["zones"][map_key]["nodes"]
                .as_object_mut()
                .expect("validated map nodes");
            let move_seed = draw(
                draft.state, current, "rogue_6.vehicle-reveal",
                &format!("{zone}|{}|{landing}", plan.origin),
            )?;
            for id in bands::vehicle_reveals(self.pkg, current, nodes, move_seed) {
                nodes[&id]["visibility"] = json!(0);
                draft.changed.insert(id);
            }
        }
        let revealed: Vec<_> = plan.newly_revealed(map).collect();
        let reveals = revealed.len() as i64;
        draft.changed.extend(revealed);
        Ok(reveals)
    }
}
