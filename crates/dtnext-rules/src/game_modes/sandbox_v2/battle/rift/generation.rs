use std::collections::{BTreeSet, VecDeque};
use dtnext_rules_core::prelude::*;
use super::{num, strings, Context};

pub(super) fn terrain_pool(id: &str) -> &'static str {
    match id.rsplit('_').next() {
        Some("01") => "plain",
        Some("02") => "reach",
        _ => "normal",
    }
}

pub(super) fn move_hunt_targets(ctx: &mut Context<'_>, from: &str, statuses: &Value) {
    let map = &ctx.save["rift"]["map"]["node"];
    let mut visited = BTreeSet::from([from]);
    let mut queue = VecDeque::from([(from, 0)]);
    while let Some((node, hops)) = queue.pop_front() {
        if hops == 2 {
            continue;
        }
        for neighbor in strings(&map[node]["relate"]["adj"]) {
            if visited.insert(neighbor) {
                queue.push_back((neighbor, hops + 1));
            }
        }
    }
    let candidates: Vec<_> = visited
        .into_iter()
        .filter(|&node| node != from && matches!(num(&map[node]["type"]), 5 | 6))
        .map(str::to_owned)
        .collect();
    if candidates.is_empty() {
        return;
    }
    let sequence = num(&ctx.private["battleSeq"]).max(0) as u64;
    let day = num(&ctx.save["rift"]["game"]["day"]);
    let rares = some_or!(ctx.save["rift"]["enemy"]["rareAnimal"].as_object_mut(), return);
    for (id, status) in statuses.object_entries() {
        let hp = num(&status["hpRatio"]);
        if hp <= 0 || !ctx.private["riftRare"][id].is_object() {
            continue;
        }
        if let Some(rare) = rares.get_mut(id).filter(|rare| rare["path"][0] == from) {
            let seed = crate::tower::tower_seed(ctx.uid, sequence, day, id);
            rare["path"] = json!([candidates[seed as usize % candidates.len()]]);
            rare["extra"]["hpRatio"] = json!(hp.saturating_add(2000).min(10000));
        }
    }
}
