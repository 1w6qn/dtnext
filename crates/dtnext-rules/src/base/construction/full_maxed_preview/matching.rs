use std::collections::{BTreeMap, BTreeSet};

struct Edge {
    to: usize,
    reverse: usize,
    capacity: usize,
    cost: i64,
}

fn connect(graph: &mut [Vec<Edge>], from: usize, to: usize, capacity: usize, cost: i64) {
    let forward = graph[from].len();
    let reverse = graph[to].len();
    graph[from].push(Edge {
        to,
        reverse,
        capacity,
        cost,
    });
    graph[to].push(Edge {
        to: from,
        reverse: forward,
        capacity: 0,
        cost: -cost,
    });
}

/// Capacity-constrained assignment: maximize filled slots, then maximize the
/// count that retain their standard room type. The caller owns all room gates.
pub(super) fn match_empty_rooms(
    slots: &[(String, Vec<&'static str>)],
    needs: &[(&'static str, usize)],
    canonical: &BTreeMap<String, &'static str>,
) -> Vec<(String, &'static str)> {
    let mut choices = BTreeMap::<&str, BTreeSet<_>>::new();
    for (slot, rooms) in slots {
        choices
            .entry(slot)
            .or_default()
            .extend(rooms.iter().copied());
    }
    let choices = choices.into_iter().collect::<Vec<_>>();
    let mut demand = BTreeMap::<&str, usize>::new();
    for &(room, count) in needs {
        if count > 0 {
            let total = demand.entry(room).or_default();
            *total = total.saturating_add(count).min(choices.len());
        }
    }
    let source = 0;
    let room_start = 1 + choices.len();
    let room_nodes = demand
        .keys()
        .copied()
        .enumerate()
        .map(|(i, room)| (room, room_start + i))
        .collect::<BTreeMap<_, _>>();
    let sink = room_start + room_nodes.len();
    let mut graph = (0..=sink).map(|_| Vec::new()).collect::<Vec<_>>();
    for (i, (slot, allowed)) in choices.iter().enumerate() {
        let node = i + 1;
        connect(&mut graph, source, node, 1, 0);
        for &room in allowed {
            if let Some(&to) = room_nodes.get(room) {
                let cost = i64::from(canonical.get(*slot).copied() != Some(room));
                connect(&mut graph, node, to, 1, cost);
            }
        }
    }
    for (room, count) in demand {
        connect(&mut graph, room_nodes[room], sink, count, 0);
    }

    // Negative residual edges let later assignments move earlier choices.
    // Iterate ordered nodes/edges and keep the first equal-cost path.
    loop {
        let mut distances = vec![None; graph.len()];
        let mut previous = vec![None; graph.len()];
        distances[source] = Some(0i64);
        for _ in 1..graph.len() {
            let mut changed = false;
            for (from, edges) in graph.iter().enumerate() {
                let Some(distance) = distances[from] else {
                    continue;
                };
                for (index, edge) in edges.iter().enumerate() {
                    let next = distance + edge.cost;
                    if edge.capacity > 0 && distances[edge.to].is_none_or(|old| next < old) {
                        distances[edge.to] = Some(next);
                        previous[edge.to] = Some((from, index));
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        if previous[sink].is_none() {
            break;
        }
        let mut to = sink;
        while to != source {
            let (from, index) = previous[to].expect("augmenting path reaches its source");
            let reverse = graph[from][index].reverse;
            graph[from][index].capacity -= 1;
            graph[to][reverse].capacity += 1;
            to = from;
        }
    }

    let rooms = room_nodes.keys().copied().collect::<Vec<_>>();
    choices
        .iter()
        .enumerate()
        .filter_map(|(i, (slot, _))| {
            graph[i + 1]
                .iter()
                .find(|edge| (room_start..sink).contains(&edge.to) && edge.capacity == 0)
                .map(|edge| ((*slot).to_owned(), rooms[edge.to - room_start]))
        })
        .collect()
}
