use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::{num, rows, text, Nodes, Pos};

fn transform(slot: &Value, variant: usize) -> Pos {
    let x = num(&slot[0]);
    let y = num(&slot[1]);
    [
        Pos(x, y),
        Pos(-y, x),
        Pos(-x, -y),
        Pos(y, -x),
        Pos(-x, y),
        Pos(x, -y),
        Pos(y, x),
        Pos(-y, -x),
    ][variant]
}

fn edge(a: Pos, b: Pos) -> (Pos, Pos) {
    (a.min(b), a.max(b))
}

struct Layout {
    score: i64,
    recognition: Recognition,
    traders: Vec<Pos>,
    exits: Vec<Pos>,
}

pub(super) struct Recognition {
    pub id: String,
    pub source: String,
    pub count: i64,
    pub links: i64,
    pub confidence: i64,
}

impl Recognition {
    pub fn describe(&self, layer: i64) -> String {
        let id = if self.source.is_empty() {
            &self.id
        } else {
            &self.source
        };
        format!(
            "第 {layer} 层识别到构造 {id}（{} 个节点，{} 条边，置信度 {}%）",
            self.count, self.links, self.confidence
        )
    }
}

pub(super) fn recognize(nodes: &mut Nodes, templates: &[Value], layer: i64) -> Option<Recognition> {
    let observed: BTreeMap<_, _> = nodes.values().map(|node| (node.pos, node)).collect();
    let mut edges = BTreeSet::new();
    for node in nodes.values() {
        for next in node.links.iter().filter_map(|id| nodes.get(id)) {
            edges.insert(edge(node.pos, next.pos));
        }
    }
    let (count, links) = (observed.len() as i64, edges.len() as i64);
    if count < 4 || links < 3 {
        return None;
    }
    let confidence = (25
        + count.min(14) * 4
        + links.min(14) * 3
        + 8 * nodes.values().any(|n| n.exit) as i64
        + 5 * nodes.values().any(|n| n.shop) as i64)
        .min(100);
    if confidence < 50 {
        return None;
    }
    let mut best: Option<Layout> = None;
    for template in templates.iter().filter(|t| t["layerIndex"] == layer - 1) {
        if rows(&template["occupiedSlots"]).len() < observed.len()
            || rows(&template["edges"]).len() < edges.len()
        {
            continue;
        }
        for variant in 0..8 {
            let to_pos = |slot: &Value| transform(slot, variant);
            let occupied: BTreeSet<_> = rows(&template["occupiedSlots"])
                .iter()
                .map(to_pos)
                .collect();
            let roads: BTreeSet<_> = rows(&template["edges"])
                .iter()
                .map(|e| edge(to_pos(&e[0]), to_pos(&e[1])))
                .collect();
            let terminals: BTreeSet<_> = rows(&template["terminalSlots"])
                .iter()
                .map(to_pos)
                .collect();
            let start = to_pos(&template["startSlot"]);
            for &root in observed.keys() {
                let (dx, dy) = (root.0 - start.0, root.1 - start.1);
                let local = |p: Pos| Pos(p.0 - dx, p.1 - dy);
                let world = |p: Pos| Pos(p.0 + dx, p.1 + dy);
                if observed.iter().any(|(&p, node)| {
                    let slot = local(p);
                    !occupied.contains(&slot) || (node.exit && !terminals.contains(&slot))
                }) {
                    continue;
                }
                if edges
                    .iter()
                    .any(|&(a, b)| !roads.contains(&edge(local(a), local(b))))
                {
                    continue;
                }
                if roads.iter().any(|&(a, b)| {
                    let (a, b) = (world(a), world(b));
                    observed.contains_key(&a)
                        && observed.contains_key(&b)
                        && !edges.contains(&edge(a, b))
                }) {
                    continue;
                }
                let mut score = confidence * 10 + count * 3 + links * 2;
                let mut traders = Vec::new();
                for fixed in rows(&template["fixedNodes"]) {
                    let pos = world(to_pos(&fixed["slot"]));
                    let trader = fixed["type"] == "rogue-trader";
                    if trader {
                        traders.push(pos);
                    }
                    if let Some(node) = observed.get(&pos).filter(|n| n.resolved) {
                        score += match (trader, node.shop) {
                            (true, true) => 90,
                            (true, false) => -90,
                            (false, true) => 30,
                            _ => 0,
                        };
                    }
                }
                let mut exits = Vec::new();
                for &slot in &terminals {
                    let pos = world(slot);
                    if template["terminalType"] == "danger-end" {
                        exits.push(pos);
                    }
                    if let Some(node) = observed.get(&pos).filter(|n| n.resolved) {
                        score += if node.exit { 30 } else { -60 };
                    }
                }
                if best.as_ref().map_or(true, |prev| score > prev.score) {
                    best = Some(Layout {
                        score,
                        recognition: Recognition {
                            id: text(&template["id"]).into(),
                            source: text(&template["sourceId"]).into(),
                            count,
                            links,
                            confidence,
                        },
                        traders,
                        exits,
                    });
                }
            }
        }
    }
    let best = best?;
    // 构造推测仅作寻路提示。到达节点后仍由真实商店待办和银行状态决定是否存钱。
    for pos in best.traders {
        if let Some(node) = nodes.get_mut(&pos.id()).filter(|n| !n.resolved || n.bank) {
            node.shop = true;
            node.hint = true;
            if node.kind < 0 {
                node.kind = 4096;
            }
        }
    }
    for pos in best.exits {
        if let Some(node) = nodes.get_mut(&pos.id()) {
            node.exit = true;
            if node.kind < 0 {
                node.kind = 8388608;
            }
        }
    }
    Some(best.recognition)
}
