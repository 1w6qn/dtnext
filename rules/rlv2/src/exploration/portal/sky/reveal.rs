use super::*;

pub(super) fn reveal_nodes(
    zone: &mut Value,
    kind: Option<i64>,
    count: usize,
    rng: &mut SeededRng,
) {
    let nodes = some_or!(zone["nodes"].as_object_mut(), return);
    let mut hidden: Vec<_> = nodes.iter_mut()
        .filter(|(_, node)| node["state"].as_i64() == Some(0)
            && kind.is_none_or(|kind| node["type"].as_i64() == Some(kind)))
        .map(|(_, node)| node)
        .collect();
    dtnext_rules_core::random::shuffle(rng, &mut hidden);
    for node in hidden.into_iter().take(count) {
        node["state"] = json!(SKY_UNLOCK);
    }
}

pub(super) fn reveal_feature(pkg: &Package, item: &str, zone: &mut Value, rng: &mut SeededRng) -> bool {
    let mut applied = false;
    for effect in relic_buffs(pkg, "rogue_5", item).into_iter().flatten() {
        if effect.key != "spzone_node_rand_unlock"
            || effect.text("zone").is_some_and(|id| zone["id"] != id)
        {
            continue;
        }
        let kind = effect.text("node_sky").and_then(|name| {
            KINDS.into_iter().find(|kind| kind.name == name).map(|kind| kind.value)
        });
        let count = effect.num("count").unwrap_or(1.).clamp(0., 99.) as usize;
        reveal_nodes(zone, kind, count, rng);
        applied = true;
    }
    applied
}

pub(crate) fn reveal_current_shops(
    state: &mut PlayerState, pkg: &Package, current: &mut Value, player: &Value,
) -> RuleResult {
    let Some(key) = player["cursor"]["zone"].as_i64() else { return Ok(()) };
    let id = rogue_5_mechanics::SHUTTLE;
    let mut rng = SeededRng::new(random::keyed(state, current, "sky-reveal", &format!("{id}|{key}")));
    let Some(zone) = current.pointer_mut(&zone_path(key)) else { return Ok(()) };
    let before = revealed(zone);
    for buff in relic_buffs(pkg, "rogue_5", id).into_iter().flatten() {
        if buff.key == "immediate_reward" && buff.text("zone_type").as_deref() == Some("SPZONE")
            && buff.text("id").is_some_and(|item| reveal_feature(pkg, &item, zone, &mut rng))
        {
            crate::ext::ext_set_i64(state, &["rlv2", "run", "sky", "entryRewards", id], 1)?;
            run_counter_add(state, &["skyUnlockedNodes"], revealed(zone) - before);
            break;
        }
    }
    Ok(())
}
