use std::cmp::Reverse;
use std::collections::BTreeSet;

use anyhow::{ensure, Context as _, Result};
use serde_json::{json, Value};

use super::{
    grid, id_string, ids, num, numeric, pairs, plan::finish_event, rows, text, Action, Play, Run,
    Stop,
};

#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(super) struct Pos(pub i64, pub i64);

impl Pos {
    pub(super) fn parse(value: &Value) -> Option<Self> {
        Some(Self(numeric(&value["x"])?, numeric(&value["y"])?))
    }

    pub(super) fn id(self) -> i64 {
        self.0 * 100 + self.1
    }

    pub(super) fn distance(self, other: Self) -> i64 {
        (self.0 - other.0).abs() + (self.1 - other.1).abs()
    }
}

pub(super) fn layer_of(value: &Value) -> i64 {
    let zone = numeric(value)
        .or_else(|| text(value).strip_prefix("zone_")?.parse().ok())
        .unwrap_or(0);
    if zone >= 1000 {
        zone - 999
    } else {
        zone
    }
}

pub(super) fn layer(current: &Value) -> i64 {
    let player = &current["player"];
    if !player["cursor"]["zone"].is_null() {
        return layer_of(&player["cursor"]["zone"]).max(1);
    }
    rows(&player["trace"])
        .iter()
        .rev()
        .find(|row| !row["zone"].is_null())
        .map_or(1, |row| layer_of(&row["zone"]).max(1))
}

pub(super) fn zone(current: &Value) -> &Value {
    let zones = &current["map"]["zones"];
    let layer = layer(current);
    let raw = numeric(&current["player"]["cursor"]["zone"]).unwrap_or(layer);
    for key in [raw, layer, layer + 999] {
        if let Some(zone) = zones.get(key.to_string()) {
            return zone;
        }
    }
    pairs(zones)
        .find(|(_, zone)| layer_of(&zone["index"]) == layer)
        .map(|(_, zone)| zone)
        .unwrap_or(&Value::Null)
}

pub(super) fn nodes(current: &Value) -> &Value {
    &zone(current)["nodes"]
}

pub(super) fn grid_nodes(current: &Value) -> &Value {
    &current["module"]["gridZone"]["zones"][format!("zone_{}", layer(current))]["nodes"]
}

pub(super) fn is_grid(current: &Value) -> bool {
    grid_nodes(current).is_object()
        || (current["game"]["theme"] == super::BLACKSTREAM
            && current["module"]["gridZone"].is_object())
}

pub(super) fn last_position(current: &Value) -> Option<Pos> {
    let zone = layer(current);
    rows(&current["player"]["trace"])
        .iter()
        .rev()
        .filter(|row| layer_of(&row["zone"]) == zone)
        .find_map(|row| Pos::parse(&row["position"]))
}

pub(super) fn position(current: &Value) -> Option<Pos> {
    Pos::parse(&current["player"]["cursor"]["position"]).or_else(|| last_position(current))
}

pub(super) fn battle_type(kind: i64) -> bool {
    matches!(kind, 1 | 2 | 4 | 262144)
}

pub(super) fn stage<'a>(node: &'a Value, grid: &'a Value) -> &'a str {
    grid["content"]["savage"]["stageId"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| text(&node["stage"]))
}

pub(super) fn current_stage(current: &Value) -> Option<&str> {
    let id = position(current)?.id().to_string();
    let stage = stage(&nodes(current)[&id], &grid_nodes(current)[&id]);
    (!stage.is_empty()).then_some(stage)
}

fn movement(pos: Pos, grid: bool, stage: Option<&str>) -> Action {
    let mut body = if grid {
        json!({"route": [pos.id().to_string()]})
    } else {
        json!({"to": {"x": pos.0, "y": pos.1}})
    };
    let path = if let Some(stage) = stage {
        if stage.is_empty() {
            return Action::Halt(Stop::Keep, "战斗节点缺少关卡 ID，保留当前对局".into());
        }
        body["stageId"] = json!(stage);
        body["squad"] = json!({"squadId": "", "name": "", "slots": []});
        if grid {
            "/rlv2/gridZone/moveAndBattleStart"
        } else {
            "/rlv2/moveAndBattleStart"
        }
    } else if grid {
        "/rlv2/gridZone/moveTo"
    } else {
        "/rlv2/moveTo"
    };
    Action::Send(path, body)
}

fn candidates(current: &Value, grid: bool) -> Vec<&Value> {
    let nodes = nodes(current);
    let from = position(current).and_then(|pos| nodes.get(pos.id().to_string()));
    if let Some(from) = from {
        return rows(&from["next"])
            .iter()
            .filter(|link| link["key"] != true)
            .filter_map(Pos::parse)
            .filter_map(|pos| nodes.get(pos.id().to_string()))
            .collect();
    }
    let referenced: BTreeSet<_> = pairs(nodes)
        .flat_map(|(_, node)| {
            rows(&node["next"])
                .iter()
                .filter_map(Pos::parse)
                .map(Pos::id)
        })
        .collect();
    let mut roots: Vec<_> = pairs(nodes)
        .filter_map(|(key, node)| {
            let id = key.parse::<i64>().ok()?;
            (!referenced.contains(&id)).then_some(node)
        })
        .collect();
    if roots.is_empty() && !grid {
        roots.extend(pairs(nodes).map(|(_, node)| node));
    }
    roots
}

fn collapse_reached(current: &Value, run: &Run) -> bool {
    if run.play != Play::Collapse {
        return false;
    }
    let desired: Vec<_> = ids(&run.cfg["expectedCollapsalParadigms"])
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    rows(&current["module"]["chaos"]["chaosList"])
        .iter()
        .filter_map(id_string)
        .any(|id| {
            let name = rows(&run.theme["collapseParadigms"])
                .iter()
                .find(|r| r["id"] == id || r["name"] == id)
                .map(|r| text(&r["name"]))
                .unwrap_or_default();
            let (id, name) = (id.to_lowercase(), name.to_lowercase());
            desired
                .iter()
                .any(|needle| id.contains(needle) || name.contains(needle))
        })
}

fn normal(current: &Value, run: &Run) -> Action {
    let fast = run.cfg["strategy"] == "fast";
    let zone = layer(current);
    let mut visited: BTreeSet<_> = rows(&current["player"]["trace"])
        .iter()
        .filter(|e| layer_of(&e["zone"]) == zone)
        .filter_map(|e| Pos::parse(&e["position"]))
        .collect();
    if let Some(pos) = position(current) {
        visited.insert(pos);
    }
    let mut ranked = Vec::new();
    for node in candidates(current, false) {
        let Some(pos) = Pos::parse(&node["pos"]) else {
            continue;
        };
        let kind = num(&node["type"]);
        let shop = run.wants_bank() && matches!(kind, 8 | 4096);
        let battle = battle_type(kind);
        let end = node["zone_end"] == true;
        let score = if fast {
            1000 * end as i64 + 200 * shop as i64 + 10 * pos.0 - 5 * battle as i64
        } else {
            200 * shop as i64 + 100 * battle as i64 + 20 * end as i64 + pos.0
        };
        ranked.push((
            (
                visited.contains(&pos),
                Reverse(score),
                Reverse(pos.0),
                pos.1,
            ),
            node,
            pos,
        ));
    }
    let Some((_, target, pos)) = ranked.into_iter().min_by_key(|r| r.0) else {
        return finish_event();
    };
    if run.cfg["stopAtFinalBoss"] == true && target["type"] == 4 && target["zone_end"] == true {
        return Action::Halt(Stop::Keep, "已到达最终 Boss 节点，按配置保留对局".into());
    }
    movement(
        pos,
        false,
        battle_type(num(&target["type"])).then(|| text(&target["stage"])),
    )
}

fn regular_grid(current: &Value, run: &Run) -> Action {
    let grid = grid_nodes(current);
    let from = position(current);
    let fast = run.cfg["strategy"] == "fast";
    let mut ranked = Vec::new();
    for node in candidates(current, true) {
        let Some(pos) = Pos::parse(&node["pos"]) else {
            continue;
        };
        let state = &grid[pos.id().to_string()];
        if Some(pos) == from
            || state["resolved"] == true
            || state["state"] == 2
            || state["show"] == false
        {
            continue;
        }
        let stage = stage(node, state);
        let shop = state["content"].get("shop").is_some();
        let base = match (fast, !stage.is_empty(), shop) {
            (true, true, _) => 10,
            (true, _, true) => 50,
            (true, _, _) => 30,
            (false, true, _) => 100,
            (false, _, true) => 40,
            (false, _, _) => 10,
        };
        let score = base + 20 * (node["zone_end"] == true) as i64 + pos.0;
        ranked.push(((score, pos.id()), pos, stage, node));
    }
    let Some((_, pos, stage, node)) = ranked.into_iter().max_by_key(|r| r.0) else {
        return finish_event();
    };
    if run.cfg["stopAtFinalBoss"] == true && node["type"] == 4 && node["zone_end"] == true {
        return Action::Halt(Stop::Keep, "已到达最终 Boss 节点，按配置保留对局".into());
    }
    movement(pos, true, (!stage.is_empty()).then_some(stage))
}

pub(super) fn next(current: &Value, run: &mut Run) -> Action {
    let grid = &current["module"]["gridZone"];
    if grid["needConfirmStepZero"] == true {
        return Action::Send("/rlv2/gridZone/readStepZero", json!({}));
    }
    if grid["portal"]["active"] == true {
        return Action::stuck("黑流树海隐藏区域暂不支持自动探索");
    }
    let state = text(&current["player"]["state"]);
    if state == "INIT" {
        return finish_event();
    }
    if !matches!(state, "WAIT_MOVE" | "PENDING") {
        return Action::stuck(format!("暂不支持玩家状态 {state}"));
    }
    if run.prep && layer(current) >= 3 {
        return Action::Halt(Stop::Prepared, "准备局已到第 3 层".into());
    }
    if collapse_reached(current, run) {
        return Action::Halt(Stop::Keep, "已刷到期望的坍缩范式".into());
    }
    if run.goal.is_some() && !grid.is_object() {
        return Action::stuck("无战斗模式缺少黑流树海网格数据");
    }
    if let Some(goal) = run.goal {
        return grid::next(current, run, goal);
    }
    if pairs(nodes(current)).next().is_none() {
        return if grid.is_object() {
            finish_event()
        } else {
            Action::stuck("当前层地图尚未生成")
        };
    }
    if is_grid(current) {
        regular_grid(current, run)
    } else {
        normal(current, run)
    }
}

pub(super) fn manual(current: &Value, to: &Value) -> Result<Action> {
    let player = &current["player"];
    ensure!(
        matches!(text(&player["state"]), "WAIT_MOVE" | "PENDING"),
        "当前阶段不能移动"
    );
    ensure!(rows(&player["pending"]).is_empty(), "请先处理待办事件");
    ensure!(
        current["module"]["gridZone"]["needConfirmStepZero"] != true,
        "请先确认行动力耗尽事件"
    );
    let pos = Pos::parse(to).context("移动目标坐标不合法")?;
    let nodes = nodes(current);
    let target = nodes.get(pos.id().to_string()).context("目标不在当前层")?;
    let from = position(current)
        .and_then(|p| nodes.get(p.id().to_string()))
        .context("当前位置未知")?;
    ensure!(
        rows(&from["next"])
            .iter()
            .any(|link| Pos::parse(link) == Some(pos)
                && link["key"] != true
                && !super::truthy(&link["hidden"])),
        "目标不是可达相邻节点"
    );
    let grid = grid_nodes(current);
    let cell = &grid[pos.id().to_string()];
    let grid_mode = is_grid(current);
    if grid_mode {
        ensure!(
            cell.is_object() && cell["show"] != false && num(&target["visibility"]) == 0,
            "目标格子尚未点亮"
        );
    }
    let kind = cell["content"]["kind"]
        .as_i64()
        .unwrap_or_else(|| num(&target["type"]));
    let stage = stage(target, cell);
    Ok(movement(
        pos,
        grid_mode,
        (battle_type(kind) || (grid_mode && kind == 134217728) || !stage.is_empty())
            .then_some(stage),
    ))
}
