use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde_json::{json, Value};

use super::{
    ids,
    map::{self, Pos},
    num, pairs, rows, table, text, Action, Goal, Run,
};

mod construct;
mod view;

pub(crate) use view::preview;

type Nodes = BTreeMap<i64, Node>;

struct Node {
    id: i64,
    pos: Pos,
    links: Vec<i64>,
    kind: i64,
    state: i64,
    visible: bool,
    resolved: bool,
    battle: bool,
    shop: bool,
    bank: bool,
    hint: bool,
    exit: bool,
    portal: bool,
    walkable: bool,
}

impl Node {
    fn goal(&self, goal: Goal, layer: i64, run: &Run) -> bool {
        match goal {
            Goal::Shop => self.bank || (self.hint && !run.hint_misses.contains(&(layer, self.id))),
            Goal::Exit => self.exit,
            Goal::Quit => false,
        }
    }
}

fn nodes(current: &Value) -> Nodes {
    let map = map::nodes(current);
    let grid = map::grid_nodes(current);
    let all: BTreeSet<_> = pairs(map)
        .chain(pairs(grid))
        .filter_map(|(k, _)| k.parse::<i64>().ok())
        .collect();
    let mut nodes = Nodes::new();
    for id in all {
        let key = id.to_string();
        let node = &map[&key];
        let cell = &grid[&key];
        let pos = Pos::parse(&node["pos"])
            .or_else(|| Pos::parse(&cell["pos"]))
            .unwrap_or(Pos(id / 100, id % 100));
        let links = rows(&node["next"])
            .iter()
            .filter(|link| link["key"] != true)
            .filter_map(Pos::parse)
            .map(Pos::id)
            .collect();
        let content = &cell["content"];
        let known = content["kind"].as_i64();
        let kind = known.or_else(|| node["type"].as_i64()).unwrap_or(-1);
        let state = cell["state"].as_i64().unwrap_or(-1);
        let visible = cell["show"] != false && num(&node["visibility"]) == 0;
        let resolved = cell["resolved"] == true || state == 2;
        let battle = matches!(kind, 1 | 2 | 4 | 134217728)
            || !text(&content["savage"]["stageId"]).is_empty()
            || (known.is_none() && !text(&node["stage"]).is_empty());
        let shop = content.get("shop").is_some() || matches!(kind, 4096 | 2097152 | 33554432);
        let bank = kind == 4096 || content["shop"].get("bank").is_some();
        let exit = node["zone_end"] == true || matches!(kind, 8388608 | 16777216);
        let portal = kind == 8192;
        let revisitable = matches!(
            kind,
            4096 | 2097152 | 33554432 | 268435456 | 8388608 | 16777216 | 4194304
        );
        let walkable = visible && !battle && !portal && (!resolved || revisitable);
        nodes.insert(
            id,
            Node {
                id,
                pos,
                links,
                kind,
                state,
                visible,
                resolved,
                battle,
                shop,
                bank,
                hint: false,
                exit,
                portal,
                walkable,
            },
        );
    }
    nodes
}

fn origin<'a>(current: &Value, nodes: &'a Nodes) -> Option<&'a Node> {
    if let Some(node) = Pos::parse(&current["player"]["cursor"]["position"])
        .and_then(|pos| nodes.get(&pos.id()))
        .or_else(|| map::last_position(current).and_then(|pos| nodes.get(&pos.id())))
    {
        return Some(node);
    }
    let mut resolved = nodes.values().filter(|n| n.state == 2);
    if let Some(start) = resolved.next().filter(|_| resolved.next().is_none()) {
        return Some(start);
    }
    let inbound: BTreeSet<_> = nodes
        .values()
        .flat_map(|node| node.links.iter().copied())
        .collect();
    nodes
        .values()
        .filter(|n| n.walkable)
        .min_by_key(|n| inbound.contains(&n.id))
}

fn shortest(nodes: &Nodes, from: &Node, target: impl Fn(&Node) -> bool) -> Option<(i64, i64)> {
    let mut queue = VecDeque::from([(from, from.id, 0)]);
    let mut visited = BTreeSet::from([from.id]);
    while let Some((node, first, distance)) = queue.pop_front() {
        for next in node.links.iter().filter_map(|id| nodes.get(id)) {
            if !next.walkable || !visited.insert(next.id) {
                continue;
            }
            let first = if distance == 0 { next.id } else { first };
            if target(next) {
                return Some((first, distance + 1));
            }
            queue.push_back((next, first, distance + 1));
        }
    }
    None
}

fn reveal(nodes: &Nodes, from: &Node, targets: &[&Node], last: Option<i64>) -> Option<i64> {
    let goal = targets
        .iter()
        .filter(|n| n.visible)
        .min_by_key(|n| (from.pos.distance(n.pos), n.id));
    from.links
        .iter()
        .filter_map(|id| nodes.get(id))
        .filter(|n| n.walkable && n.id != from.id && Some(n.id) != last)
        .max_by_key(|node| {
            let unknown = node
                .links
                .iter()
                .filter(|&&id| !nodes.get(&id).is_some_and(|n| n.visible))
                .count() as i64;
            let toward = goal.map_or(0, |goal| (100 - node.pos.distance(goal.pos)).max(0));
            (
                1000 * (!node.resolved) as i64 + unknown * 10 + toward,
                Reverse(node.id),
            )
        })
        .map(|n| n.id)
}

fn movement(id: i64) -> Action {
    Action::Send("/rlv2/gridZone/moveTo", json!({"route": [id.to_string()]}))
}

fn vehicle(id: &str) -> Action {
    Action::Send(
        "/rlv2/scrap/changeVehicle",
        json!({"scrapInstId": id, "toWalk": i64::from(id.is_empty())}),
    )
}

pub(super) fn riding(current: &Value) -> bool {
    !text(&current["module"]["scrap"]["activeVehicle"]["instId"]).is_empty()
}

pub(super) fn has_vehicle(current: &Value) -> bool {
    riding(current)
        || pairs(&current["module"]["scrap"]["inventory"])
            .any(|(_, item)| text(&item["id"]).starts_with("rogue_6_scrap_M_"))
}

struct Part<'a> {
    inst: &'a str,
    def: &'a Value,
    active: bool,
    uses: i64,
}

impl Part<'_> {
    fn mechanist(&self) -> bool {
        self.def["isRandomMove"] != true
            && self.def["rangeType"] == "FULL_MAP"
            && num(&self.def["count"]) >= 3
            && ids(&self.def["node"]).any(|filter| filter == "ALL")
    }

    fn usable(&self, remaining: Option<bool>) -> bool {
        let max = num(&self.def["count"]);
        if max <= 0 {
            return true;
        }
        match remaining {
            Some(true) => self.uses > 0,
            Some(false) => self.uses < max,
            None => (0..=max).contains(&self.uses),
        }
    }

    fn reaches(&self, from: &Node, node: &Node, steps: i64, ranges: &Value) -> bool {
        if self.def["isRandomMove"] == true || num(&self.def["step"]) > steps {
            return false;
        }
        let accepted = rows(&self.def["node"]).is_empty()
            || ids(&self.def["node"]).any(|filter| match filter {
                "ALL" => true,
                "BATTLE_SHOP" | "SCRAP_SHOP" => node.shop,
                "EVENTS" => !node.battle && node.kind != 268435456,
                _ => false,
            });
        if !accepted {
            return false;
        }
        match text(&self.def["rangeType"]) {
            "FULL_MAP" => true,
            "RANGE" => rows(&ranges[text(&self.def["range"])]["grids"])
                .iter()
                .any(|cell| {
                    cell["col"] == node.pos.0 - from.pos.0 && cell["row"] == node.pos.1 - from.pos.1
                }),
            _ => false,
        }
    }

    fn jump(&self, target: i64) -> Action {
        if self.active {
            movement(target)
        } else {
            vehicle(self.inst)
        }
    }
}

fn parts<'a>(scrap: &'a Value, run: &mut Run) -> Vec<Part<'a>> {
    let defs = &run.theme["scrap"]["moveScrapData"];
    let active = text(&scrap["activeVehicle"]["instId"]);
    let mut parts = Vec::new();
    for (key, entry) in pairs(&scrap["inventory"]) {
        let id = text(&entry["id"]);
        if !id.starts_with("rogue_6_scrap_M_") {
            continue;
        }
        let inst = entry["instId"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(key);
        let def = &defs[id];
        if def.is_object() {
            parts.push(Part {
                inst,
                def,
                active: inst == active,
                uses: num(&entry["useCnt"]),
            });
        }
    }
    // 官服 useCnt 表示剩余次数，部分旧存档表示已用次数。首个边界值确定本局口径。
    if run.remaining_counts.is_none() {
        if parts
            .iter()
            .any(|p| p.uses > 0 && p.uses == num(&p.def["count"]))
        {
            run.remaining_counts = Some(true);
        } else if parts
            .iter()
            .any(|p| p.uses == 0 && num(&p.def["count"]) > 0)
        {
            run.remaining_counts = Some(false);
        }
    }
    parts.retain(|p| p.usable(run.remaining_counts));
    parts.sort_by_key(|p| {
        let priority = if p.mechanist() {
            0
        } else if p.active {
            1
        } else {
            2
        };
        let uses = if run.remaining_counts == Some(true) {
            -p.uses
        } else {
            p.uses
        };
        (priority, uses, p.inst)
    });
    parts
}

fn jump(
    nodes: &Nodes,
    from: &Node,
    goals: &[&Node],
    parts: &[Part<'_>],
    steps: i64,
    ranges: &Value,
) -> Option<Action> {
    for goal in goals {
        for part in parts {
            if part.reaches(from, goal, steps, ranges) {
                return Some(part.jump(goal.id));
            }
        }
    }
    let mut best: Option<(i64, Action)> = None;
    for goal in goals {
        let distance = from.pos.distance(goal.pos);
        for part in parts {
            for node in nodes.values().filter(|n| n.walkable && n.id != from.id) {
                let d = node.pos.distance(goal.pos);
                if d >= distance || best.as_ref().is_some_and(|(current, _)| d >= *current) {
                    continue;
                }
                if part.reaches(from, node, steps, ranges) {
                    best = Some((d, part.jump(node.id)));
                }
            }
        }
    }
    best.map(|(_, action)| action)
}

// 缺少零件表的主题数据只能据服务端背包选择移动加工品，无法推算中间落点。
fn jump_without_ranges(scrap: &Value, goals: &[&Node]) -> Option<Action> {
    let target = goals.first()?;
    if !text(&scrap["activeVehicle"]["instId"]).is_empty() {
        return Some(movement(target.id));
    }
    pairs(&scrap["inventory"])
        .filter(|(_, item)| text(&item["id"]).starts_with("rogue_6_scrap_M_"))
        .map(|(key, item)| {
            let inst = item["instId"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or(key);
            (num(&item["useCnt"]), inst)
        })
        .min()
        .map(|(_, inst)| vehicle(inst))
}

pub(super) fn next(current: &Value, run: &mut Run, objective: Goal) -> Action {
    if objective == Goal::Quit {
        return Action::GiveUp("无战斗刷开局已完成本局目标".into());
    }
    let layer = map::layer(current);
    let mut nodes = nodes(current);
    if nodes.is_empty() {
        return super::plan::finish_event();
    }
    match table("blackstream-constructs") {
        Ok(table) => {
            if let Some(note) = construct::recognize(&mut nodes, rows(&table["constructs"]), layer)
            {
                if run.reported.insert(layer) {
                    run.notes.push(note.describe(layer));
                }
            }
        }
        Err(error) => return Action::stuck(format!("无法加载黑流树海地图构造（{error}）")),
    }
    let Some(from) = origin(current, &nodes) else {
        return Action::stuck("无战斗模式当前层缺少可走节点");
    };
    if objective == Goal::Shop && from.hint && !from.bank {
        run.hint_misses.insert((layer, from.id));
    }
    let max_layer = run.cfg["battleFreeMaxZone"]
        .as_i64()
        .unwrap_or(3)
        .clamp(1, 6);
    let exists = |goal| {
        nodes
            .values()
            .any(|n| n.id != from.id && n.goal(goal, layer, run))
    };
    let goal = if objective == Goal::Exit {
        Goal::Exit
    } else if !from.bank && exists(Goal::Shop) {
        Goal::Shop
    } else if layer < max_layer && exists(Goal::Exit) {
        Goal::Exit
    } else if from.bank {
        return Action::GiveUp(format!("第 {layer} 层商店存取完成，本局不再下潜"));
    } else {
        return Action::GiveUp(format!("第 {layer} 层没有可用的诡意行商或下潜出口"));
    };
    let scrap = &current["module"]["scrap"];
    let limit = num(&scrap["limit"]);
    if limit > 0
        && pairs(&scrap["inventory"])
            .filter(|(_, item)| item.is_object())
            .count() as i64
            > limit
    {
        return Action::GiveUp("零件箱超载，无法移动".into());
    }
    let parts = parts(scrap, run);
    let steps = current["module"]["gridZone"]["stepRemain"]
        .as_i64()
        .unwrap_or(i64::MAX)
        .max(0);
    let mut goals: Vec<_> = nodes
        .values()
        .filter(|n| n.id != from.id && !n.battle && !n.portal && n.goal(goal, layer, run))
        .collect();
    goals.sort_by_key(|n| {
        (
            goal == Goal::Shop && !n.bank,
            !n.visible,
            from.pos.distance(n.pos),
            n.id,
        )
    });
    let walk = (steps > 0)
        .then(|| shortest(&nodes, from, |node| node.goal(goal, layer, run)))
        .flatten();
    let walk_action = |id| {
        if riding(current) {
            vehicle("")
        } else {
            movement(id)
        }
    };
    if layer > 2 && !parts.iter().any(Part::mechanist) {
        if let Some((first, distance)) = walk {
            if distance <= steps {
                return walk_action(first);
            }
        }
    }
    let jump = if run.theme["scrap"].is_object() {
        jump(
            &nodes,
            from,
            &goals,
            &parts,
            steps,
            &run.theme["scrap"]["moveScrapRangeData"],
        )
    } else {
        jump_without_ranges(scrap, &goals)
    };
    if let Some(action) = jump {
        return action;
    }
    if let Some((first, distance)) = walk {
        return if distance <= steps {
            walk_action(first)
        } else {
            Action::GiveUp("行动力不足以在不战斗的前提下到达目标".into())
        };
    }
    if steps > 0 {
        if let Some(id) = reveal(&nodes, from, &goals, run.last_node) {
            return walk_action(id);
        }
    }
    let reason = if steps == 0 {
        "行动力耗尽且无可用载具"
    } else if from
        .links
        .iter()
        .any(|id| nodes.get(id).is_some_and(|n| n.battle))
    {
        if has_vehicle(current) {
            "相邻节点为战斗节点，载具没有可跳格的目标"
        } else {
            "相邻节点为战斗节点，背包没有移动加工品"
        }
    } else {
        "当前层无法在不战斗的前提下到达目标"
    };
    Action::GiveUp(format!("无战斗模式第 {layer} 层{reason}"))
}
