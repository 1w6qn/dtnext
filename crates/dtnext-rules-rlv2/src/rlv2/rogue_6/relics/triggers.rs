use dtnext_rules_core::some_or;
use super::*;

const VISITS: &[&str] = &["rlv2", "run", "relicVisitKinds"];
const HYDRA: &str = "rogue_6_start_4";
const HYDRA_LAYERS: &[&str] = &["rlv2", "run", "hydraLayers"];

fn active_entries(pkg: &Package, current: &Value, key: &str) -> Vec<(String, String, RelicBuff)> {
    instances(current)
        .filter(|(_, row)| row["used"].as_bool() != Some(true))
        .filter_map(|(slot, row)| Some((slot, row["id"].as_str()?)))
        .flat_map(|(slot, id)| {
            relic_buffs(pkg, THEME, id)
                .unwrap_or_default()
                .into_iter()
                .filter(move |effect| effect.key == key)
                .map(move |effect| (slot.to_owned(), id.to_owned(), effect))
        })
        .collect()
}

fn set_layer(current: &mut Value, slot: &str, layer: i64) {
    current["inventory"]["relic"][slot]["layer"] = json!(layer.max(0));
}

fn bump_layer(current: &mut Value, slot: &str, effect: &RelicBuff, delta: i64) -> i64 {
    let current_layer = current["inventory"]["relic"][slot]["layer"]
        .as_i64()
        .unwrap_or_else(|| effect.num("init").unwrap_or(0.) as i64);
    let layer = current_layer.saturating_add(delta).clamp(
        0,
        effect.num("max").map_or(i64::MAX, |max| max as i64).max(0),
    );
    set_layer(current, slot, layer);
    layer
}

fn positive(effect: &RelicBuff, key: &str) -> i64 {
    (effect.num(key).unwrap_or(0.) as i64).max(0)
}

pub(in crate::rlv2) fn init_layer(pkg: &Package, current: &mut Value, id: &str) {
    let slot = instances(current)
        .find(|(_, row)| row["id"].as_str() == Some(id))
        .map(|(slot, _)| slot.to_owned());
    let Some(slot) = slot else { return };
    let init = relic_buffs(pkg, THEME, id)
        .unwrap_or_default()
        .iter()
        .filter(|buff| buff.key.starts_with("layer_"))
        .find_map(|buff| buff.num("init"));
    if let Some(init) = init {
        set_layer(current, &slot, init as i64);
    }
}

pub(in crate::rlv2) fn dynamic_layers(state: &mut PlayerState, pkg: &Package, current: &mut Value) {
    let count = current["module"]["scrap"]["inventory"]
        .as_object()
        .map_or(0, Map::len) as i64;
    for (slot, _, effect) in active_entries(pkg, current, "layer_scrap_owned") {
        set_layer(current, &slot, count.min(positive(&effect, "max")));
    }
    let kinds = visited_count(state);
    for (slot, _, effect) in active_entries(pkg, current, "layer_meet_node_types") {
        if effect.text("node").as_deref() == Some("NOBAT,EMPTY") {
            set_layer(current, &slot, kinds.min(positive(&effect, "max")));
        }
    }
}

pub(in crate::rlv2) fn floor_entry_runes(state: &mut PlayerState, pkg: &Package) -> Vec<Value> {
    let count = crate::ext::ext_get_i64(state, HYDRA_LAYERS).unwrap_or(0);
    if count == 0 {
        return Vec::new();
    }
    relic_buffs(pkg, THEME, HYDRA)
        .unwrap_or_default()
        .into_iter()
        .filter(|buff| buff.key == "zone_into_buff")
        .filter_map(|buff| {
            let key = buff.text("buff")?;
            let blackboard: Vec<_> = buff
                .entries
                .into_iter()
                .filter_map(|(key, value, _)| {
                    Some(json!({"key":key,"value":value? * count as f64,"valueStr":null}))
                })
                .collect();
            Some(json!({"key":key,"blackboard":blackboard}))
        })
        .collect()
}

fn treasure_marker(detail: &Record<'_>, marker: &str) -> bool {
    dtnext_data::record::strings(detail.table("GameConst").and_then(|row| row.list("TreasureBuffs")))
        .any(|id| id == marker)
}

fn treasure_reward(pkg: &Package, marker: &str) -> Option<(String, i64)> {
    let buffs = relic_buffs(pkg, THEME, marker)?;
    let mut rows = buffs.iter().filter(|row| row.key == "immediate_reward");
    let row = rows.next()?;
    let id = row.text("id").filter(|id| !id.is_empty())?;
    let count = row.num("count").filter(|n| {
        n.is_finite() && n.fract() == 0.0 && *n > 0.0 && *n <= f64::from(i32::MAX)
    })? as i64;
    rows.next().is_none().then_some((id, count))
}

fn exact_scrap(pkg: &Package, detail: &Record<'_>, reward: &str) -> bool {
    detail.dict_record("Items", reward).is_some() && scrap::kind(pkg, reward).is_some()
}

pub(in crate::rlv2) fn prepare_nodes(
    pkg: &Package,
    current: &Value,
    zone_id: &str,
    nodes: &mut Map<String, Value>,
    seed: u64,
    pushes: &mut Vec<Value>,
) {
    for effect in buffs(pkg, current, "map_gen_delta") {
        let reveal_all = effect
            .text("force_clear_zones")
            .is_some_and(|zones| zones.split(',').any(|id| id == zone_id));
        let types = effect.text("force_clear_node_types").unwrap_or_default();
        for node in nodes.values_mut() {
            if reveal_all || matches_node(pkg, node["type"].i64_or_zero(), &types) {
                node["visibility"] = json!(0);
            }
        }
    }
    let Some(detail) = pkg.rogue_detail(THEME) else { return };
    for effect in buffs(pkg, current, "zone_into_node_attach_buff") {
        let Some(marker) = effect.text("id").filter(|marker| treasure_marker(&detail, marker)) else {
            continue;
        };
        // A named pool is not a member table. Do not place a reward node
        // unless this package gives an item we can actually award.
        if !treasure_reward(pkg, &marker).is_some_and(|(id, _)| exact_scrap(pkg, &detail, &id)) {
            continue;
        }
        let types = some_or!(effect.text("node"), continue);
        let candidates: Vec<_> = nodes
            .iter()
            .filter_map(|(id, node)| {
                let kind = node["type"].as_i64()?;
                (kind != 4
                    && matches_node(pkg, kind, &types)
                    && kind != 8192
                    && node["zone_end"].as_bool() != Some(true)
                    && node["attach"].is_null())
                .then(|| id.clone())
            })
            .collect();
        if let Some(node) = pick_n(seed, &candidates, 1).pop() {
            super::super::super::rogue_6_mechanics::attach(&mut nodes[&node], &marker);
            pushes.push(push::buoy_appeared(&marker));
        }
    }
}

fn matches_node(pkg: &Package, kind: i64, names: &str) -> bool {
    pkg.enum_name("enum__Torappu_RoguelikeEventType", kind)
        .is_some_and(|name| names.split(',').any(|candidate| candidate == name))
}

pub(in crate::rlv2) fn enter_floor(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    player: &mut Value,
    zone_id: &str,
    same_region: bool,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let detail = pkg.rogue_detail(THEME).or_internal("黑流树海主题缺失")?;
    let mut pushes = Vec::new();

    // FEATURE rewards already enter inventory.consumable through RunRewards.
    // Consume only held, package-authored AP receipts, on materializing a grid.
    let ap_item = "rogue_6_ap";
    if current["module"]["gridZone"]["stepRemain"].is_i64()
        && roguelike_item_type(pkg, &detail, ap_item).as_deref() == Some("SPECIAL_ZONE_AP")
    {
        let due: Vec<_> = current["inventory"]["consumable"]
            .object_entries()
            .filter_map(|(id, stored)| {
                let units = stored.as_i64().filter(|n| *n > 0)?;
                if roguelike_item_type(pkg, &detail, id).as_deref() != Some("FEATURE") {
                    return None;
                }
                let buffs = relic_buffs(pkg, THEME, id)?;
                let mut effects = buffs.iter().filter(|buff| buff.key == "zone_into_reward_once"
                    && buff.text("id").as_deref() == Some(ap_item));
                let amount = effects.next()?.num("count").filter(|n| {
                    n.is_finite() && n.fract() == 0.0 && *n > 0.0 && *n <= f64::from(i32::MAX)
                })? as i64;
                effects.next().is_none().then(|| (id.clone(), units, amount.saturating_mul(units)))
            })
            .collect();
        for (id, units, amount) in due {
            pushes.extend(grant_effect(
                state, pkg, &detail, current, player, ap_item, amount, now, "floor-entry-ap",
            )?);
            crate::rlv2::consumable_add(current, &id, -units);
        }
    }

    // 追忆重入原区域不算发现新区；zone_4_1 则有独立的原包入区条目。
    if same_region {
        return Ok(pushes);
    }
    for (ordinal, (slot, id, effect)) in active_entries(pkg, current, "zone_into_reward").into_iter().enumerate() {
        let reward = effect.text("id").unwrap_or_default();
        let selector = effect.text("zone");
        let count = positive(&effect, "count");
        match reward.as_str() {
            "rogue_6_ap" if selector.as_deref() == Some(zone_id) => {
                pushes.extend(grant_effect(
                    state, pkg, &detail, current, player, &reward, count, now,
                    &format!("entry|{zone_id}|{id}|{slot}"),
                )?);
            }
            "pool_treasure" if selector.as_deref() == Some(zone_id) => {
                super::reward_pools::defer(state, "area", zone_id, &format!("{slot}:{id}:{ordinal}"), &reward, Some(count))?;
            }
            "pool_scrap_6" if selector.as_deref().is_none_or(|zone| zone == zone_id) => {
                super::reward_pools::defer(state, "area", zone_id, &format!("{slot}:{id}:{ordinal}"), &reward, Some(count))?;
            }
            _ => {}
        }
    }
    if has_relic(current, HYDRA) {
        let layers = crate::ext::ext_get_i64(state, HYDRA_LAYERS)
            .unwrap_or(0)
            .saturating_add(1);
        crate::ext::ext_set_i64(state, HYDRA_LAYERS, layers)?;
    }
    for (slot, _, effect) in active_entries(pkg, current, "layer_zone_in_up_elite_down") {
        bump_layer(current, &slot, &effect, positive(&effect, "up_layer"));
    }
    Ok(pushes)
}

pub(in crate::rlv2) fn record_visit_kinds(
    state: &mut PlayerState,
    pkg: &Package,
    kinds: impl IntoIterator<Item = i64>,
) -> RuleResult {
    let mut visited = crate::ext::ext_read::<BTreeSet<i64>>(state, VISITS)?.unwrap_or_default();
    let before = visited.len();
    visited.extend(kinds.into_iter().filter_map(|kind| {
        match pkg.enum_name("enum__Torappu_RoguelikeEventType", kind) {
            Some("BATTLE_NORMAL" | "BATTLE_ELITE" | "BATTLE_BOSS" | "BATTLE_SAVAGE" | "DUEL")
            | None => None,
            Some("STORY_HIDDEN") => Some(32_768),
            Some(_) => Some(kind),
        }
    }));
    if visited.len() != before {
        crate::ext::ext_set(state, VISITS, json!(visited))?;
    }
    Ok(())
}

fn visited_count(state: &mut PlayerState) -> i64 {
    crate::ext::ext_get(state, VISITS)
        .and_then(|v| v.as_array().map(Vec::len))
        .unwrap_or(0) as i64
}

pub(in crate::rlv2) fn battle_gold(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    base: i64,
) -> i64 {
    let count = visited_count(state) as f64;
    let bonus = buffs(pkg, current, "battle_extra_gold_per_layer")
        .iter()
        .filter_map(|buff| buff.num("ratio"))
        .sum::<f64>()
        * count;
    let gold_bonus = reward_bonus(pkg, current, "rogue_6_gold")
        .into_iter()
        .sum::<i64>() as f64
        / 100.;
    ((base as f64) * (1. + bonus + gold_bonus).max(0.)).round() as i64
}

pub(in crate::rlv2) fn shop_visit(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    player: &mut Value,
    zone: &str,
    node: &str,
    kind: i64,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let effects = active_entries(pkg, current, "layer_node_in");
    if effects.is_empty() {
        return Ok(Vec::new());
    }
    let path = ["rlv2", "run", "relicShopNodes", zone, node];
    if crate::ext::ext_get_i64(state, &path).is_some() {
        return Ok(Vec::new());
    }
    let mut active = false;
    let mut pushes = Vec::new();
    for (slot, id, effect) in effects {
        if !effect
            .text("node")
            .is_some_and(|names| matches_node(pkg, kind, &names))
        {
            continue;
        }
        active = true;
        let layer = bump_layer(current, &slot, &effect, 1);
        pushes.extend(layer_reward(
            state,
            pkg,
            current,
            player,
            &id,
            layer,
            "NODE_INTO",
            now,
        )?);
    }
    if active {
        crate::ext::ext_set_i64(state, &path, 1)?;
    }
    Ok(pushes)
}

pub(in crate::rlv2) fn finish_cache(
    state: &mut PlayerState, pkg: &Package, current: &mut Value, player: &Value, now: i64,
    pushes: &mut Vec<Value>,
) -> RuleResult<bool> {
    let Some(detail) = pkg.rogue_detail(THEME) else { return Ok(false) };
    let zone = player["cursor"]["zone"].i64_or_zero().to_string();
    let position = &player["cursor"]["position"];
    let (x, y) = some_or!(position["x"].as_i64().zip(position["y"].as_i64()), return Ok(false));
    let id = some_or!(x.checked_mul(100).and_then(|x| x.checked_add(y)), return Ok(false)).to_string();
    let claimed = ["rlv2", "run", "relicCache", &zone, &id];
    if crate::ext::ext_get_i64(state, &claimed).is_some() {
        return Ok(false);
    }
    let map_node = &current["map"]["zones"][&zone]["nodes"][&id];
    let Some(visit) = map_node["fts"].as_i64().filter(|n| *n > 0) else { return Ok(false) };
    let Some(marker) = map_node["attach"].array_items().filter_map(Value::as_str)
        .find(|marker| treasure_marker(&detail, marker)).map(str::to_owned)
    else {
        return Ok(false);
    };
    let deferred = ["rlv2", "run", "deferredRelicCache", &zone, &id];
    let reward = treasure_reward(pkg, &marker);
    let Some((item, count)) = reward.as_ref().filter(|(id, _)| exact_scrap(pkg, &detail, id)) else {
        // Old maps may already contain an unresolved marker. Keep it and its
        // entitlement, but never block walking, action completion or floor exit.
        if crate::ext::ext_get(state, &deferred).is_none() {
            crate::ext::ext_set(state, &deferred, json!({
                "marker":marker,"firstVisited":visit,
                "reward":reward.map(|(id, count)| json!({"id":id,"count":count})),
            }))?;
        }
        return Ok(false);
    };
    for _ in 0..*count {
        pushes.extend(scrap::gain(state, pkg, current, item, now)?);
    }
    crate::ext::ext_set_i64(state, &claimed, 1)?;
    crate::ext::ext_remove(state, &deferred)?;
    Ok(true)
}

fn layer_reward(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    player: &mut Value,
    id: &str,
    layer: i64,
    trigger: &str,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let mut pushes = Vec::new();
    let detail = pkg.rogue_detail(THEME).or_internal("黑流树海主题缺失")?;
    for (index, effect) in relic_buffs(pkg, THEME, id)
        .unwrap_or_default()
        .into_iter()
        .enumerate()
    {
        if effect.key != "relic_layer_reward"
            || effect.text("trig").as_deref() != Some(trigger)
            || layer < positive(&effect, "target")
        {
            continue;
        }
        let reward = some_or!(effect.text("id"), continue);
        let path = ["rlv2", "run", "relicLayerRewards", id, &index.to_string()];
        let count = crate::ext::ext_get_i64(state, &path).unwrap_or(0);
        if count >= positive(&effect, "limit").max(1) {
            continue;
        }
        crate::ext::ext_set_i64(state, &path, count + 1)?;
        pushes.extend(grant_effect(
            state,
            pkg,
            &detail,
            current,
            player,
            &reward,
            positive(&effect, "count"),
            now,
            &format!("layer|{id}|{index}|{count}"),
        )?);
    }
    Ok(pushes)
}

pub(in crate::rlv2) fn start_hunt_layers(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
) -> RuleResult {
    let effects = active_entries(pkg, current, "layer_zone_end_battle");
    let mut changed = false;
    for (slot, _, effect) in effects
        .into_iter()
        .filter(|(_, id, _)| id == "rogue_6_relic_cargo_16")
    {
        bump_layer(current, &slot, &effect, 1);
        changed = true;
    }
    if changed {
        state.set_value(
            &["rlv2", "current", "inventory", "relic"],
            &current["inventory"]["relic"],
        )?;
    }
    Ok(())
}

pub(in crate::rlv2) fn battle_layers(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    player: &mut Value,
    stage: &str,
    draw: i64,
    victory: bool,
    perfect: bool,
    hunt: bool,
    kills: i64,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let mut pushes = Vec::new();
    if victory {
        for (slot, id, effect) in active_entries(pkg, current, "layer_pass_stage") {
            if effect
                .text("stage_ids")
                .is_some_and(|ids| ids.split(',').any(|candidate| candidate == stage))
            {
                let layer = bump_layer(current, &slot, &effect, 1);
                pushes.extend(layer_reward(
                    state,
                    pkg,
                    current,
                    player,
                    &id,
                    layer,
                    "AFTER_BATTLE",
                    now,
                )?);
            }
        }
        if perfect {
            for (slot, _, effect) in active_entries(pkg, current, "layer_after_perfect_battle") {
                bump_layer(current, &slot, &effect, 1);
            }
        }
    }
    // The caller accepts only completed attempts. Only authored rows with
    // is_success additionally require a win; resolved kills are not undone.
    for (slot, id, effect) in active_entries(pkg, current, "layer_after_battle_data") {
        if !victory && positive(&effect, "is_success") > 0 {
            continue;
        }
        let salt = format!("relic-stack|{slot}|{id}");
        let delta = match effect.text("suffix").as_deref() {
            Some("rogue6Relic60KillCnt") => kills,
            None => i64::from(
                SeededRng::new(seed(draw, THEME, &salt)).next_f64()
                    < effect.num("prob").unwrap_or(1.),
            ),
            _ => 0,
        };
        bump_layer(
            current,
            &slot,
            &effect,
            delta.saturating_mul(positive(&effect, "scale")),
        );
    }
    if hunt && victory {
        for (slot, _, effect) in active_entries(pkg, current, "layer_zone_end_battle")
            .into_iter()
            .filter(|(_, id, _)| id == "rogue_6_relic_fight_30")
        {
            bump_layer(current, &slot, &effect, 1);
        }
    }
    Ok(pushes)
}

pub(in crate::rlv2) fn level_rewards(
    pkg: &Package,
    current: &Value,
    player: &mut Value,
    before: i64,
) {
    let after = player["property"]["level"].as_i64().unwrap_or(before);
    for effect in buffs(pkg, current, "player_level_rewards") {
        let target = positive(&effect, "level");
        if before < target
            && target <= after
            && effect.text("id").as_deref() == Some("rogue_6_gold")
        {
            add_property_i64(player, "gold", positive(&effect, "count"));
        }
    }
}

pub(in crate::rlv2) fn artifact_kills(report: &Value) -> i64 {
    crate::rlv2::battle::logged_counter(report, "rogue6Relic60KillCnt")
}

pub(in crate::rlv2) fn battle_drops(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    snapshot: &Value,
    stage: &str,
    kind: i64,
    zone: i64,
    now: i64,
    receipt: &str,
    rewards: &mut Vec<Value>,
) -> RuleResult {
    let battle_id = crate::rlv2::battle::setup::reward_subject(snapshot);
    if !stage.starts_with("ro6_duel_") {
        let extra = buffs(pkg, current, "battle_extra_recruit_ticket")
            .iter()
            .map(|effect| positive(effect, "count") as usize)
            .sum::<usize>();
        if let Some(group) = rewards.iter_mut().find(|group| {
            group["items"][0]["id"]
                .as_str()
                .is_some_and(|id| recruit::profession_ticket(THEME, id))
        }) {
            if let Some(items) = group["items"].as_array_mut() {
                let available: Vec<_> = item_pool(detail, THEME, "ticket")
                    .into_iter()
                    .filter(|id| {
                        recruit::profession_ticket(THEME, id)
                            && !items.iter().any(|item| item["id"].as_str() == Some(id))
                    })
                    .collect();
                for id in pick_n(
                    seed(now, THEME, &format!("relic-ticket|{battle_id}")),
                    &available,
                    extra,
                ) {
                    items.push(json!({"id":id,"count":1,"sub":items.len()}));
                }
            }
        }
    }
    let pool = match stage {
        "ro6_t_5" => Some("node_incident_lake_fairy"),
        "ro6_e_t_5" => Some("node_incident_lake_fairy_emergency"),
        "ro6_t_8" | "ro6_t_8_b" | "ro6_t_8_c" | "ro6_t_9" | "ro6_t_9_b" | "ro6_t_9_c" => Some("node_wandering_resident_relic"),
        "ro6_t_10" | "ro6_t_11" => Some("node_battle_savage"),
        _ if stage.starts_with("ro6_duel_") => Some("node_duel_right"),
        _ if zone == 1002 && kind == 4 => Some("pool_boss"),
        _ if kind == 2 => Some("node_battle_elite"),
        _ if kind == 1 => Some("node_battle_normal"),
        _ => None,
    };
    if let Some(code) = pool {
        super::super::reward_pools::defer(state, "battle", receipt, "base-collectible", code, None)?;
    }
    Ok(())
}
