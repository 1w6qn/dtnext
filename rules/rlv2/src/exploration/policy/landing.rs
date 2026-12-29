use crate::exploration::*;
use map::{NodeCoord, ZoneGraph};

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum LandingIntent {
    Scene,
    Battle,
}

enum Route {
    Column { from: Value, entry_x: i64 },
    Grid,
}

/// Resolved destination shared by both public movement endpoints. Collections
/// and actions still use the original client event kinds and coordinates.
pub(crate) struct LandingPlan {
    pub(crate) zone: i64,
    pub(crate) zone_key: String,
    pub(crate) index: String,
    pub(crate) x: i64,
    pub(crate) y: i64,
    pub(crate) node: Value,
    pub(crate) kind: i64,
    pub(crate) public_kind: i64,
    pub(crate) public_stage: Option<String>,
    pub(crate) truth_stage: Option<String>,
    pub(crate) sky: bool,
    pub(crate) stage_zone: i64,
    intent: LandingIntent,
    route: Route,
    portal_entry: Option<(String, Value)>,
}

pub(crate) struct LandingCost {
    pub(crate) key_spend: Option<RouteKeySpend>,
    pub(crate) key_edge: bool,
    pub(crate) module_before_visit: Option<Value>,
}

pub(crate) fn plan_landing(
    state: &mut PlayerState,
    _pkg: &Package,
    current: &Value,
    theme: &str,
    to: &Value,
    intent: LandingIntent,
) -> RuleResult<LandingPlan> {
    resolve_landing(state, current, theme, to, intent, None)
}

/// A grid proof can only be constructed after the route, movement resource and
/// terminal were validated by the grid driver; callers cannot skip column edges.
pub(crate) fn plan_grid_landing(
    state: &mut PlayerState,
    current: &Value,
    target: crate::portal::GridLanding<'_>,
    intent: LandingIntent,
) -> RuleResult<LandingPlan> {
    let theme = current["game"]["theme"].as_str().or_bad_request("缺少当前主题")?;
    resolve_landing(state, current, theme, target.position(), intent, Some(&target))
}

fn resolve_landing(
    state: &mut PlayerState,
    current: &Value,
    theme: &str,
    to: &Value,
    intent: LandingIntent,
    grid: Option<&crate::portal::GridLanding<'_>>,
) -> RuleResult<LandingPlan> {
    let topology = map::topology(theme).or_bad_request("缺少当前主题的地图驱动")?;
    let profile = policy::require(theme)?;
    let rules = &profile.movement;
    RuleError::reject_if((topology == map::MapTopology::WalkableGrid) != grid.is_some(),"当前主题不支持这条移动入口")?;
    let player = current.get("player").or_bad_request("当前没有进行中的集成战略对局")?;
    RuleError::reject_if(player.field_str("state") != Some("WAIT_MOVE"), "当前不处于可移动状态")?;
    RuleError::reject_if(!common::pending_slice(player).is_empty(), "当前还有未处理的事件")?;
    let zone = player["cursor"]["zone"].as_i64().filter(|zone| *zone > 0)
        .or_bad_request("当前不在地图层")?;
    let (Some(x), Some(y)) = (to.field_i64("x"), to.field_i64("y")) else {
        return Err(RuleError::bad_request("目标坐标不完整"));
    };
    let zone_key = zone.to_string();
    let zone_map = &current["map"]["zones"][&zone_key];
    let nodes = zone_map["nodes"].as_object().or_bad_request("当前层地图不存在")?;
    let graph = ZoneGraph::new(nodes);
    let portal_zone = zone_map.field_str("id").is_some_and(|id| id.starts_with("zone_s_"));
    let (index, node): (String, Value) = if let Some(grid) = grid {
        RuleError::reject_if(zone != grid.zone(), "当前网格区域已改变")?;
        let index = grid.id();
        let node = nodes.get(index).filter(|node| node_position_is(node, x, y))
            .or_bad_request("目标网格节点不存在")?;
        (index.to_owned(), node.clone())
    } else {
        graph.at(NodeCoord::new(x,y)).map(|(id, node)| (id.clone(), node.clone())).or_bad_request("目标节点不存在")?
    };
    let mut node = node;
    if let Some(grid) = grid {
        node["type"] = json!(grid.kind());
        node["visibility"] = json!(0);
        if let Some(stage) = grid.stage() {
            node["stage"] = json!(stage);
        } else if grid.replaces_kind() {
            if let Some(fields) = node.as_object_mut() {
                fields.remove("stage");
            }
        }
    }
    let public_kind = node.field_i64("type").unwrap_or(0);
    let public_stage = node.field_str("stage").map(str::to_owned);
    let (kind, truth_stage) = if grid.is_some() {
        (public_kind, None)
    } else {
        truth_node(state, &zone_key, &index).unwrap_or((public_kind, None))
    };
    use crate::event_kind::{DUEL, RESIDENT};
    let base_battle = (kind | public_kind) & 0b111 != 0;
    let hidden = node.field_i64("visibility") == Some(HIDE_BATTLE);
    match intent {
        LandingIntent::Scene => RuleError::reject_if(
            base_battle || (hidden && !portal_zone && !(rules.hidden_duel_is_scene && kind == DUEL)),
            "目标节点需要开战，请使用 /rlv2/moveAndBattleStart",
        )?,
        LandingIntent::Battle => {
            let duel = rules.duel_is_battle && [kind, public_kind].contains(&DUEL);
            let resident = rules.resident_is_battle && [kind, public_kind].contains(&RESIDENT);
            RuleError::reject_if(!(base_battle || duel || resident || hidden), "目标节点不是战斗节点")?;
        }
    }
    let sky = profile.portal.branch.as_ref().is_some_and(|branch| (branch.contains)(current, zone));
    let stage_zone = if intent == LandingIntent::Battle && zone_map["type"] == "SP" {
        profile.portal.branch.as_ref().and_then(|branch| (branch.origin)(state))
            .or_else(|| crate::ext::ext_get(state, &["rlv2", "portal", "hidden", &zone_key])
                .and_then(|origin| origin.field_i64("returnZone")))
            .unwrap_or(zone)
    } else { zone };
    let (route, portal_entry) = if grid.is_some() {
        // Origin movement has been proved by the grid. Preserve the event-node
        // first-entry rule previously enforced by the column adapter.
        RuleError::reject_if(node.get("fts").is_some(), "目标节点已经过")?;
        (Route::Grid, None)
    } else {
        let entry_x = graph.left().unwrap_or(x);
        let from = &player["cursor"]["position"];
        let portal_entry = if intent == LandingIntent::Scene && portal_zone && from.is_null() && x > entry_x {
            graph.at(NodeCoord::new(entry_x,0))
                .map(|(id, node)| (id.clone(), node.clone()))
        } else { None };
        let reach_from = portal_entry.as_ref().map(|(_, node)| &node["pos"]).unwrap_or(from).clone();
        (Route::Column { from: reach_from, entry_x }, portal_entry)
    };
    Ok(LandingPlan {
        zone, zone_key, index, x, y, node, kind, public_kind, public_stage, truth_stage,
        sky, stage_zone, intent, route, portal_entry,
    })
}

impl LandingPlan {
    pub(crate) fn begin(
        &self,
        state: &mut PlayerState,
        pkg: &Package,
        theme: &str,
        detail: &Record<'_>,
        current: &mut Value,
        now: i64,
    ) -> RuleResult<LandingCost> {
        let profile = policy::require(theme)?;
        let rules = &profile.movement;
        let (key_edge, vertical_key) = match &self.route {
            Route::Column { from, entry_x } if !self.sky => {
                let nodes = current["map"]["zones"][&self.zone_key]["nodes"].as_object()
                    .or_bad_request("当前层地图不存在")?;
                let locked = check_reachable(nodes, from, self.x, self.y, *entry_x, (rules.vertical)(pkg, current))?;
                let same_column = NodeCoord::parse(from).is_some_and(|origin| origin.x == self.x);
                (locked, locked && same_column)
            }
            _ => (false, false),
        };
        (rules.check_move)(current)?;
        let key_spend = if key_edge {
            let surcharge = if vertical_key { (rules.vertical_key_surcharge)(pkg, current) } else { 0 };
            spend_route_key(state, pkg, theme, detail, current, surcharge)?
        } else { None };
        let module_before_visit = (self.intent == LandingIntent::Battle)
            .then(|| current.get("module").cloned()).flatten();
        (rules.commit_move)(
            state, pkg, current, self, key_spend.is_some(), self.intent == LandingIntent::Scene, now,
        )?;
        if let Some(branch) = profile.portal.branch.as_ref() {
            (branch.visit)(state, pkg, current, self.zone, &self.index, self.intent == LandingIntent::Battle)?;
        }
        Ok(LandingCost { key_spend, key_edge, module_before_visit })
    }

    /// Stage-sensitive special handlers still receive their effective map, but a
    /// legal grid traversal never has to fabricate a link from its earlier cell.
    pub(crate) fn apply_grid_projection(&self, current: &mut Value) {
        if matches!(self.route, Route::Grid) {
            current["map"]["zones"][&self.zone_key]["nodes"][&self.index] = self.node.clone();
        }
    }

    pub(crate) fn project_node(
        &self, map: &mut Value, now: i64, battle_stage: Option<&str>,
    ) -> RuleResult {
        let nodes = map["zones"][&self.zone_key]["nodes"].as_object_mut().or_bad_request("当前层地图不存在")?;
        if let Some((id, _)) = &self.portal_entry {
            let entry = nodes.get_mut(id).or_bad_request("传送区域入口节点不存在")?;
            if entry.get("fts").is_none() {
                entry["fts"] = json!(now);
            }
        }
        let node = nodes.get_mut(&self.index).or_bad_request("目标节点不存在")?;
        if matches!(self.route, Route::Grid) {
            *node = self.node.clone();
        }
        if let Some(stage) = battle_stage {
            node["stage"] = json!(stage);
            node["fts"] = json!(now);
            if node.get("visibility").is_some() {
                node["visibility"] = json!(0);
            }
            if self.kind & 0b111 != 0 || self.kind == crate::event_kind::DUEL {
                node["type"] = json!(self.kind);
            }
        } else {
            if node.get("fts").is_none() {
                node["fts"] = json!(now);
            }
            if node.get("visibility").is_some() {
                node["visibility"] = json!(0);
                node["type"] = json!(self.kind);
            }
        }
        Ok(())
    }

    pub(crate) fn reveal(
        &self, state: &mut PlayerState, pkg: &Package, theme: &str, raw_vision: i64, map: &mut Value,
    ) -> RuleResult {
        let minimum = if self.intent == LandingIntent::Battle { 2 } else { 1 };
        let span = vision_distance(pkg, theme, raw_vision).map_or(minimum, |distance| distance.max(minimum));
        let columns = sight_columns(map, &self.zone_key, self.x, span);
        let position = NodeCoord::new(self.x, self.y).position();
        recompute_fog(state, &self.zone_key, map, &columns, Some(&position), false).map(|_| ())
    }

    pub(crate) fn install_cursor(&self, state: &mut PlayerState, player: &mut Value) -> RuleResult {
        let cursor = json!({"zone":self.zone,"position":NodeCoord::new(self.x,self.y).position()});
        if matches!(self.route, Route::Column { .. }) {
            let mut trace = player["trace"].as_array_mut().map(std::mem::take).unwrap_or_default();
            if let Some((_, entry)) = &self.portal_entry {
                let kind = entry.field_i64("type").or_internal("传送区域入口节点缺少类型")?;
                let position = json!({"zone":self.zone,"position":entry["pos"]});
                append_trace_step(state, &mut trace, position, kind)?;
            }
            append_trace_step(state, &mut trace, cursor.clone(), self.kind)?;
            player["trace"] = Value::Array(trace);
        }
        player["state"] = json!("PENDING");
        player["cursor"] = cursor;
        Ok(())
    }
}
