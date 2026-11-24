//! 收藏品的地图、战斗和过层触发点；层数走客户端 Relic.layer。
use super::*;

const VISITS: &[&str] = &["rlv2", "run", "relicVisitKinds"];
const CACHE: &str = "rogue_6_bubble_07";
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

pub(in crate::rlv2) fn prepare_nodes(
    pkg: &Package,
    current: &Value,
    zone_id: &str,
    nodes: &mut Map<String, Value>,
    seed: u64,
) {
    for effect in buffs(pkg, current, "map_gen_delta") {
        let reveal_all = effect
            .text("force_clear_zones")
            .is_some_and(|zones| zones.split(',').any(|id| id == zone_id));
        let types = effect.text("force_clear_node_types").unwrap_or_default();
        for node in nodes.values_mut() {
            if reveal_all || matches_node(pkg, node["type"].as_i64().unwrap_or(0), &types) {
                node["visibility"] = json!(0);
            }
        }
    }
    for effect in buffs(pkg, current, "zone_into_node_attach_buff") {
        if effect.text("id").as_deref() != Some(CACHE) {
            continue;
        }
        let Some(types) = effect.text("node") else {
            continue;
        };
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
            super::super::blackstream::attach(&mut nodes[&node], CACHE);
        }
    }
}

fn matches_node(pkg: &Package, kind: i64, names: &str) -> bool {
    pkg.enum_name("enum__Torappu_RoguelikeEventType", kind)
        .is_some_and(|name| names.split(',').any(|candidate| candidate == name))
}

pub(in crate::rlv2) fn enter_floor(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    player: &mut Value,
    zone_id: &str,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    let detail = pkg
        .record(RLV2_TABLE, RLV2_DETAILS, THEME)
        .ok_or_else(|| RuleError::internal("黑流树海主题缺失"))?;
    let mut pushes = Vec::new();
    for (slot, id, effect) in active_entries(pkg, current, "zone_into_reward") {
        let reward = effect.text("id").unwrap_or_default();
        if effect.text("zone").as_deref() != Some(zone_id)
            || !matches!(reward.as_str(), "rogue_6_ap" | "pool_treasure")
        {
            continue;
        }
        pushes.extend(grant_effect(
            state,
            pkg,
            &detail,
            current,
            player,
            &reward,
            positive(&effect, "count"),
            now,
            &format!("entry|{zone_id}|{id}|{slot}"),
        )?);
    }
    if super::super::blackstream::has_relic(current, HYDRA) {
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
) -> Result<(), RuleError> {
    let mut visited = crate::ext::ext_get(state, VISITS)
        .and_then(|v| serde_json::from_value::<BTreeSet<i64>>(v).ok())
        .unwrap_or_default();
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
    pkg: &Package,
    current: &mut Value,
    player: &mut Value,
    zone: &str,
    node: &str,
    kind: i64,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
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
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    player: &mut Value,
    now: i64,
) -> Result<bool, RuleError> {
    let zone = player["cursor"]["zone"].as_i64().unwrap_or(0).to_string();
    let position = &player["cursor"]["position"];
    let Some((x, y)) = position["x"].as_i64().zip(position["y"].as_i64()) else {
        return Ok(false);
    };
    let id = (x * 100 + y).to_string();
    let path = ["rlv2", "run", "relicCache", &zone, &id];
    if crate::ext::ext_get_i64(state, &path).is_some() {
        return Ok(false);
    }
    let map_node = &current["map"]["zones"][&zone]["nodes"][&id];
    if map_node["fts"].is_null()
        || !map_node["attach"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|tag| tag.as_str() == Some(CACHE))
    {
        return Ok(false);
    }
    let Some(reward) =
        scrap::draw_scrap_pool(pkg, "pool_scrap_7", now, &format!("cache|{zone}|{id}"))
    else {
        return Ok(false);
    };
    let _ = scrap::gain(state, pkg, current, &reward, now)?;
    crate::ext::ext_set_i64(state, &path, 1)?;
    let tags = current["map"]["zones"][&zone]["nodes"][&id]["attach"]
        .as_array_mut()
        .expect("validated attachment list");
    tags.retain(|tag| tag.as_str() != Some(CACHE));
    scrap::save(state, current)?;
    Ok(true)
}

fn layer_reward(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    player: &mut Value,
    id: &str,
    layer: i64,
    trigger: &str,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    let mut pushes = Vec::new();
    let detail = pkg
        .record(RLV2_TABLE, RLV2_DETAILS, THEME)
        .ok_or_else(|| RuleError::internal("黑流树海主题缺失"))?;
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
        let Some(reward) = effect.text("id") else {
            continue;
        };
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
) -> Result<(), RuleError> {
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
            current["inventory"]["relic"].clone(),
        )?;
    }
    Ok(())
}

pub(in crate::rlv2) fn battle_layers(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    player: &mut Value,
    stage: &str,
    battle_id: &str,
    victory: bool,
    perfect: bool,
    hunt: bool,
    kills: i64,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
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
        for (slot, id, effect) in active_entries(pkg, current, "layer_after_battle_data") {
            let salt = format!("relic-stack|{id}|{battle_id}");
            let delta = match effect.text("suffix").as_deref() {
                Some("rogue6Relic60KillCnt") => kills,
                None => i64::from(
                    SeededRng::new(seed(now, THEME, &salt)).next_f64()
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
    let info = &report["battleData"]["stats"]["extraBattleInfo"];
    let values = info
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| Some((entry["Key"].as_str()?, &entry["Value"])));
    let keyed = info
        .as_object()
        .into_iter()
        .flatten()
        .map(|(key, value)| (key.as_str(), value));
    values
        .chain(keyed)
        .filter(|(key, _)| {
            *key == "rogue6Relic60KillCnt" || key.rsplit(',').next() == Some("rogue6Relic60KillCnt")
        })
        .filter_map(|(_, value)| value.as_i64())
        .max()
        .unwrap_or(0)
        .clamp(0, 999)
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
    rewards: &mut Vec<Value>,
) {
    let battle_id = snapshot["battleId"].as_str().unwrap_or_default();
    let relic_count: usize = buffs(pkg, current, "battle_extra_relic")
        .iter()
        .map(|effect| positive(effect, "count") as usize)
        .sum();
    if !stage.starts_with("ro6_duel_") {
        let extra = buffs(pkg, current, "battle_extra_recruit_ticket")
            .iter()
            .map(|effect| positive(effect, "count") as usize)
            .sum::<usize>();
        if let Some(group) = rewards.iter_mut().find(|group| {
            group["items"][0]["id"]
                .as_str()
                .is_some_and(ordinary_ticket)
        }) {
            if let Some(items) = group["items"].as_array_mut() {
                let available: Vec<_> = item_pool(detail, THEME, "ticket")
                    .into_iter()
                    .filter(|id| {
                        ordinary_ticket(id)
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
        "ro6_t_5" => Some(("node_incident_lake_fairy", 1, 1.)),
        "ro6_e_t_5" => Some(("node_incident_lake_fairy_emergency", 1, 1.)),
        "ro6_t_8" | "ro6_t_8_b" | "ro6_t_8_c" | "ro6_t_9" | "ro6_t_9_b" | "ro6_t_9_c" => {
            Some(("node_wandering_resident_relic", 1, 1.))
        }
        "ro6_t_10" | "ro6_t_11" => Some(("node_battle_savage", 1, 1.)),
        _ if stage.starts_with("ro6_duel_") => Some(("node_duel_right", 1, 1.)),
        _ if zone == 1002 && kind == 4 => Some(("pool_boss", 2, 1.)),
        _ if kind == 2 => Some(("node_battle_elite", 1, 1.)),
        _ if kind == 1 => Some(("node_battle_normal", 1, 0.30)),
        _ => None,
    };
    let Some((code, base_count, probability)) = pool else {
        return;
    };
    let salt = format!("battle-relic|{battle_id}");
    if SeededRng::new(seed(now, THEME, &format!("{salt}|chance"))).next_f64() >= probability {
        return;
    }
    let picks = draw(
        state,
        detail,
        current,
        code,
        now,
        &salt,
        base_count + relic_count,
    );
    if !picks.is_empty() {
        let items: Vec<_> = picks
            .into_iter()
            .enumerate()
            .map(|(sub, id)| json!({"id":id,"count":1,"sub":sub}))
            .collect();
        rewards.push(json!({"index":rewards.len(),"done":0,"items":items}));
    }
}

fn ordinary_ticket(id: &str) -> bool {
    id.strip_prefix("rogue_6_recruit_ticket_")
        .is_some_and(|id| {
            matches!(
                id,
                "pioneer"
                    | "warrior"
                    | "tank"
                    | "sniper"
                    | "medic"
                    | "support"
                    | "caster"
                    | "special"
            )
        })
}
