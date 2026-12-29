use crate::development::effects::{self as native_growth, Effect as Growth};
use dtnext_rules_core::prelude::*;
use crate::*;

fn pool<'a>(detail: &Record<'a>, zone: &str) -> Option<dtnext_data::List<'a>> {
    detail.dict_record("RollNodeData", zone)?.list("Groups")
}

pub(crate) fn forced_shop(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    zone: &str,
) -> Option<i64> {
    if crate::ext::ext_get_i64(state, &["rlv2", "run", "sarkaz", "shopRefresh", zone]) == Some(1) {
        return None;
    }
    rogue_4_mechanics::buffs(pkg, current)
        .filter(|buff| {
            buff.key == "zone_node_refresh"
                && buff.text("node_type").as_deref() == Some("BATTLE_SHOP")
        })
        .filter_map(|buff| buff.num("cost"))
        .map(|cost| (cost as i64).max(0))
        .min()
}

pub(crate) fn mark_shop_used(state: &mut PlayerState, zone: &str) -> RuleResult {
    crate::ext::ext_set_i64(state, &["rlv2", "run", "sarkaz", "shopRefresh", zone], 1)?;
    Ok(())
}

pub(crate) fn project(state: &mut PlayerState, pkg: &Package, current: &Value, zone: &mut Value) {
    if crate::rogue_4::upgrade::unlocked(current, "REST", "node_update_5") {
        crate::rogue_4::upgrade::open_rest_routes(zone);
    }
    let count = rogue_4_mechanics::buff_amount(pkg, current, "add_node_refresh_count", "count");
    let base = i64::from(crate::rogue_4_challenge::id(current) != Some(5));
    let free_shop = zone["id"]
        .as_str()
        .and_then(|id| forced_shop(state, pkg, current, id));
    if let Some(nodes) = zone["nodes"].as_object_mut() {
        for node in nodes.values_mut() {
            let shop = node["type"].as_i64() == Some(EV_BATTLE_SHOP);
            if let Some(refresh) = node.get_mut("refresh").and_then(Value::as_object_mut) {
                let used = refresh["usedCount"].i64_or_zero();
                refresh.insert("count".into(), json!((base + count).max(0)));
                let price = free_shop
                    .filter(|_| !shop)
                    .unwrap_or_else(|| cost(pkg, current, used));
                refresh.insert("cost".into(), json!(price));
            }
        }
    }
}

pub(crate) fn refresh_projection(state: &mut PlayerState, pkg: &Package, current: &mut Value) {
    let mut map = current["map"].take();
    if let Some(zones) = map.get_mut("zones").and_then(Value::as_object_mut) {
        for zone in zones.values_mut() {
            project(state, pkg, current, zone);
        }
    }
    current["map"] = map;
}

pub(crate) fn cost(pkg: &Package, current: &Value, used: i64) -> i64 {
    let used = used.max(0) as usize;
    rogue_4_mechanics::buffs(pkg, current)
        .filter(|buff| buff.key == "set_node_refresh_cost")
        .filter_map(|buff| buff.text("cost"))
        .filter_map(|schedule| {
            let costs: Vec<_> = schedule
                .split(',')
                .filter_map(|entry| entry.parse::<i64>().ok())
                .collect();
            costs.get(used).or_else(|| costs.last()).copied()
        })
        .min()
        .unwrap_or(1)
        .max(0)
}

pub(crate) fn pick(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    zone: &str,
    previous: i64,
    rng: &mut SeededRng,
) -> Option<i64> {
    let groups = pool(detail, zone)?;
    let unlocked = crate::development::run_nodes(state, rogue_4_mechanics::THEME);
    let weights: std::collections::BTreeMap<_, _> = rogue_4_mechanics::buffs(pkg, current)
        .filter(|buff| buff.key == "set_node_refresh_weight")
        .filter_map(|buff| {
            Some((
                buff.text("node_type")?,
                buff.num("weight")?.max(0.0) as usize,
            ))
        })
        .collect();
    let mut candidates = Vec::new();
    for index in 0..groups.len() {
        let Some((name, kind)) = groups
            .table(index)
            .and_then(|entry| Some((entry.str("Key")?, entry.table("Value")?.i64("NodeType")?)))
        else {
            continue;
        };
        if kind == previous
            || !matches!(kind, 1 | 2 | 16 | 32 | 512 | 1024 | 2048)
            || kind == EV_SACRIFICE && native_growth::amount(pkg, rogue_4_mechanics::THEME, unlocked.as_ref(), Growth::Sacrifice, None) == 0
            || kind == EV_EXPEDITION && native_growth::amount(pkg, rogue_4_mechanics::THEME, unlocked.as_ref(), Growth::Expedition, None) == 0
        {
            continue;
        }
        let weight = weights.get(name).copied().unwrap_or(1);
        candidates.push((kind, weight));
    }
    let total = candidates.iter().map(|&(_, weight)| weight).sum();
    dtnext_rules_core::random::weighted_pick(rng, total, candidates)
}
