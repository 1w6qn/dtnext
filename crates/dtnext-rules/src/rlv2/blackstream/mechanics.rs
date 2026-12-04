//! RL06 地图生命周期：节点外追猎与区域推进。
use super::super::blackstream_difficulty::{self as difficulty, DifficultyEffects};
use super::super::blackstream_effects::{
    self as effects, FateScene, FifthFloorFate, PractopiaRoll, Weather,
};
use super::super::blackstream_story::{self as story, BEACON, BLUEPRINT, PACT, PILGRIMAGE};
use super::super::*;
use crate::rlv2::map::rogue6::{generate_rogue6_floor, Rogue6FloorOptions, Rogue6Route};

const THEME: &str = "rogue_6";
const HUNT: &[&str] = &["rlv2", "run", "gridHunt"];
const HUNT_CLEARED: &[&str] = &["rlv2", "run", "gridHuntCleared"];
const HUNT_MEDAL: &str = "rogue_6_relic_fight_30";

pub(in crate::rlv2) fn has_relic(current: &Value, id: &str) -> bool {
    current
        .pointer("/inventory/relic")
        .and_then(Value::as_object)
        .is_some_and(|items| {
            items
                .values()
                .any(|item| item.get("id").and_then(Value::as_str) == Some(id))
        })
}

pub(in crate::rlv2) fn hunt_waiting(state: &mut PlayerState) -> bool {
    crate::ext::ext_get(state, HUNT).is_some()
}

fn hunt_stage(detail: &Record<'_>, current: &Value, zone: i64, now: i64) -> Option<(String, bool)> {
    let stages = detail.list("Stages")?;
    let ids = (0..stages.len())
        .filter_map(|index| stages.table(index)?.str("Key"))
        .collect::<Vec<_>>();
    if let Some(stage) = current
        .pointer(&format!("/map/zones/{zone}/nodes"))
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|nodes| nodes.values())
        .filter(|node| {
            node.get("type").and_then(Value::as_i64) == Some(4)
                && node.get("zone_end").and_then(Value::as_bool) == Some(true)
        })
        .find_map(|node| node.get("stage").and_then(Value::as_str))
    {
        let variant = if let Some(base) = stage.strip_suffix("_dlc1") {
            format!("{base}_b_dlc1")
        } else {
            format!("{stage}_b")
        };
        return Some((
            if ids.contains(&variant.as_str()) {
                variant
            } else {
                stage.to_owned()
            },
            true,
        ));
    }

    let family: &[&str] = match zone {
        1000 => &["ro6_c_1", "ro6_c_1_b", "ro6_c_1_c"],
        1001 => &["ro6_c_2", "ro6_c_3", "ro6_c_4", "ro6_c_8"],
        _ => &["ro6_c_5", "ro6_c_6", "ro6_c_7", "ro6_c_9"],
    };
    let candidates = family
        .iter()
        .copied()
        .filter(|id| ids.contains(id))
        .collect::<Vec<_>>();
    let mut rng = SeededRng::new(seed(now, THEME, &format!("hunt|{zone}")));
    candidates
        .get(rng_below(&mut rng, candidates.len()))
        .map(|id| (id.to_string(), false))
}

pub(in crate::rlv2) fn after_action(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    current: &mut Value,
    player: &mut Value,
    pushes: &mut Vec<Value>,
) -> Result<bool, RuleError> {
    if current.pointer("/game/theme").and_then(Value::as_str) != Some(THEME)
        || player.get("state").and_then(Value::as_str) != Some("WAIT_MOVE")
        || player
            .get("pending")
            .and_then(Value::as_array)
            .is_none_or(|events| !events.is_empty())
    {
        return Ok(false);
    }
    super::super::portal::complete_domain_node(state, current, player)?;
    let cache = super::super::blackstream_relics::triggers::finish_cache(state, pkg, current, player, now, pushes)?;
    let revealed = super::super::portal::reveal_walkable_from_cursor(state, current, &player["cursor"]);
    let map_changed = cache || !revealed.is_empty();
    if !revealed.is_empty() {
        let zone = player["cursor"]["zone"].as_i64().unwrap_or_default();
        super::super::blackstream_bands::on_zone_revealed(state, pkg, current, player, zone, &current["map"])?;
        pushes.push(json!({"path":"rlv2NodeChange","payload":{"nodeList":revealed}}));
    }
    if current
            .pointer("/module/gridZone/stepRemain")
            .and_then(Value::as_i64)
            != Some(0)
    {
        return Ok(map_changed);
    }
    let mut zone = player
        .pointer("/cursor/zone")
        .and_then(Value::as_i64)
        .unwrap_or_default();
    let returned = super::super::portal::grid_leave_if_exhausted(state, current, player, zone)?;
    if returned {
        if current
            .pointer("/module/gridZone/stepRemain")
            .and_then(Value::as_i64)
            != Some(0)
        {
            return Ok(true);
        }
        zone = player
            .pointer("/cursor/zone")
            .and_then(Value::as_i64)
            .unwrap_or_default();
    }
    if !(1000..=1005).contains(&zone)
        || hunt_waiting(state)
        || crate::ext::ext_get_i64(state, HUNT_CLEARED) == Some(zone)
    {
        return Ok(returned || map_changed);
    }
    let detail = pkg
        .record(RLV2_TABLE, RLV2_DETAILS, THEME)
        .ok_or_else(|| RuleError::internal("黑流树海主题缺失"))?;
    let (stage, boss) = hunt_stage(&detail, current, zone, now)
        .ok_or_else(|| RuleError::internal("当前区域缺少追猎关卡"))?;
    let position = &player["cursor"]["position"];
    let x = position
        .get("x")
        .and_then(Value::as_i64)
        .ok_or_else(|| RuleError::internal("追猎缺少当前位置"))?;
    let y = position
        .get("y")
        .and_then(Value::as_i64)
        .ok_or_else(|| RuleError::internal("追猎缺少当前位置"))?;
    let node_id = (x * 100 + y).to_string();
    let node = current
        .pointer_mut(&format!("/map/zones/{zone}/nodes/{node_id}"))
        .ok_or_else(|| RuleError::internal("追猎当前位置不在地图中"))?;
    let seq = next_event_index(state)?;
    let event = format!("e_{seq}");
    // 客户端从当前焦点节点装载关卡。临时投影追猎关卡，规则不按该节点触发效果。
    crate::ext::ext_set(
        state,
        HUNT,
        json!({
            "zone":zone,"node":node_id,"stage":stage,"boss":boss,"event":event,"original":node.clone()
        }),
    )?;
    node["stage"] = json!(stage);
    node["type"] = json!(if boss { 4 } else { 1 });
    node["visibility"] = json!(0);
    super::super::blackstream_relics::triggers::start_hunt_layers(state, pkg, current)?;
    player["pending"] = json!([{"index":event,"type":"BATTLE","content":{"battle":{"state":0}}}]);
    player["state"] = json!("PENDING");
    current["module"]["gridZone"]["needConfirmStepZero"] = json!(true);
    set_event_seq(state, seq + 1)?;
    Ok(true)
}

pub(in crate::rlv2) fn start_hunt(
    state: &mut PlayerState,
    now: i64,
    requested: &str,
    id_override: Option<&str>,
) -> Result<String, RuleError> {
    let hunt = crate::ext::ext_get(state, HUNT)
        .ok_or_else(|| RuleError::bad_request("没有待启动的追猎"))?;
    let stage = hunt
        .get("stage")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if requested != stage || stage.is_empty() {
        return Err(RuleError::bad_request("请求关卡与当前追猎不匹配"));
    }
    let mut player = state
        .get(&["rlv2", "current", "player"])
        .ok_or_else(|| RuleError::internal("缺少玩家状态"))?;
    let event = player
        .pointer_mut("/pending/0")
        .ok_or_else(|| RuleError::bad_request("追猎尚未就绪"))?;
    if event.get("index") != hunt.get("event")
        || event
            .pointer("/content/battle/state")
            .and_then(Value::as_i64)
            != Some(0)
    {
        return Err(RuleError::bad_request("追猎尚未就绪或已经启动"));
    }
    let zone = hunt["zone"].as_i64().unwrap_or_default();
    let node_id = hunt["node"]
        .as_str()
        .and_then(|id| id.parse::<i64>().ok())
        .ok_or_else(|| RuleError::internal("追猎节点状态无效"))?;
    let id = id_override.map(str::to_owned).unwrap_or_else(|| {
        let salt = format!("hunt|{zone}|{node_id}|{}", hunt["event"]);
        battle_id_for(
            now,
            &format!("{THEME}|{salt}"),
            zone,
            node_id / 100,
            node_id % 100,
        )
    });
    event["content"]["battle"] = json!({
        "state":1,"chestCnt":0,"goldTrapCnt":0,"diceRoll":[],"boxInfo":{},"tmpChar":[],"sanity":0,"unKeepBuff":[]
    });
    crate::ext::ext_set(
        state,
        &["rlv2", "battle"],
        json!({
            "battleId":id,"stage":stage,"zone":zone,"node":hunt["node"],"ts":now,
            "position":{"x":node_id / 100,"y":node_id % 100},"hunt":true,"huntBoss":hunt["boss"]
        }),
    )?;
    state.set_value(&["rlv2", "current", "player"], player)?;
    state.set_value(
        &[
            "rlv2",
            "current",
            "module",
            "gridZone",
            "needConfirmStepZero",
        ],
        json!(false),
    )?;
    Ok(id)
}

pub(in crate::rlv2) fn finish_hunt(
    state: &mut PlayerState,
    pkg: &Package,
    player: &mut Value,
    victory: bool,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    let mut pushes = Vec::new();
    let hunt =
        crate::ext::ext_get(state, HUNT).ok_or_else(|| RuleError::internal("追猎上下文缺失"))?;
    let zone = hunt["zone"]
        .as_i64()
        .ok_or_else(|| RuleError::internal("追猎区域缺失"))?;
    let zone_key = zone.to_string();
    let node = hunt["node"]
        .as_str()
        .ok_or_else(|| RuleError::internal("追猎节点缺失"))?;
    let original = &hunt["original"];
    if original.get("stage").is_none() {
        state.remove_value_with_delta(&[
            "rlv2", "current", "map", "zones", &zone_key, "nodes", node, "stage",
        ])?;
    }
    state.set_value(
        &["rlv2", "current", "map", "zones", &zone_key, "nodes", node],
        original.clone(),
    )?;
    crate::ext::ext_remove(state, HUNT)?;
    if victory {
        crate::ext::ext_set_i64(state, HUNT_CLEARED, zone)?;
        run_counter_add(state, &["huntWins"], 1);
        let mut current = state
            .get(&["rlv2", "current"])
            .ok_or_else(|| RuleError::internal("追猎对局缺失"))?;
        if !has_relic(&current, HUNT_MEDAL) {
            let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME)
                .ok_or_else(|| RuleError::internal("黑流树海主题缺失"))?;
            pushes.extend(super::super::blackstream_relics::gain(state, pkg, &detail, &mut current, player, HUNT_MEDAL, now)?);
            state.set_value(
                &["rlv2", "current", "inventory", "relic"],
                current["inventory"]["relic"].take(),
            )?;
        }
    }
    Ok(pushes)
}

pub(in crate::rlv2) fn take_hunt_clear(state: &mut PlayerState, zone: i64) -> Result<bool, RuleError> {
    if crate::ext::ext_get_i64(state, HUNT_CLEARED) != Some(zone) {
        return Ok(false);
    }
    crate::ext::ext_remove(state, HUNT_CLEARED)?;
    Ok(true)
}

pub(in crate::rlv2) fn hunt_reward(detail: &Record<'_>, now: i64, stage: &str) -> Vec<Value> {
    let tickets = [
        "pioneer", "warrior", "tank", "sniper", "caster", "support", "medic", "special",
    ]
    .into_iter()
    .map(|class| format!("{THEME}_recruit_ticket_{class}"))
    .filter(|id| scrap::row(detail, "Items", id).is_some())
    .collect::<Vec<_>>();
    let mut rng = SeededRng::new(seed(now, THEME, &format!("hunt-ticket|{stage}")));
    tickets
        .get(rng_below(&mut rng, tickets.len()))
        .map(|id| vec![json!({"index":0,"done":0,"items":[{"sub":0,"id":id,"count":1}]})])
        .unwrap_or_default()
}

fn relics(current: &Value) -> impl Iterator<Item = &str> {
    current
        .pointer("/inventory/relic")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|items| items.values())
        .filter_map(|item| item.get("id")?.as_str())
}

fn route(current: &Value) -> Rogue6Route {
    if has_relic(current, PACT) {
        Rogue6Route::Replicate
    } else if has_relic(current, BEACON) {
        Rogue6Route::Reconcile
    } else {
        Rogue6Route::Reboot
    }
}

fn weather_roll(
    state: &mut PlayerState,
    current: &Value,
    from_hunt: bool,
) -> Result<PractopiaRoll<'static>, RuleError> {
    for (id, effect) in [
        (
            "rogue_6_next_weather_1",
            PractopiaRoll::ForcedType("rogue_6_weather_8"),
        ),
        (
            "rogue_6_next_weather_2",
            PractopiaRoll::ForcedType("rogue_6_weather_10"),
        ),
        ("rogue_6_bad_weather_force", PractopiaRoll::Guaranteed),
    ] {
        let path = ["rlv2", "run", "weatherUsed", id];
        let supplied = current.pointer("/inventory/consumable")
            .and_then(|items| items[id].as_i64()).unwrap_or(0);
        let used = crate::ext::ext_get_i64(state, &path).unwrap_or(0);
        if used < supplied.max(i64::from(has_relic(current, id))) {
            crate::ext::ext_set_i64(state, &path, used + 1)?;
            return Ok(effect);
        }
    }
    if from_hunt && has_relic(current, "rogue_6_band_25") {
        return Ok(PractopiaRoll::Guaranteed);
    }
    Ok(PractopiaRoll::Natural)
}

pub(in crate::rlv2) fn discover_domain(
    state: &mut PlayerState,
    section: &str,
    id: &str,
) -> Result<(), RuleError> {
    if id.is_empty() {
        return Ok(());
    }
    let mut path = vec!["rlv2", "outer", THEME, "collect"];
    if section == "buff" {
        path.push("buff");
    } else {
        path.extend(["weather", section]);
    }
    path.push(id);
    if state.get(&path).and_then(|row| row["state"].as_i64()) != Some(2) {
        state.set_value(&path, json!({"state":2,"progress":null}))?;
    }
    run_counter_add(state, &["domains", section, id], 1);
    Ok(())
}

pub(in crate::rlv2) fn enter_floor(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    floor: i64,
    now: i64,
    map_seed: u64,
    extra_ap: i64,
    recalled: bool,
    from_hunt: bool,
    pushes: &mut Vec<Value>,
) -> Result<Value, RuleError> {
    let difficulty = DifficultyEffects::for_run(pkg, current);
    let route = route(current);
    let config = crate::ext::ext_get(state, &["rlv2", "run", "mapConfigV1"])
        .as_ref()
        .map(|v| crate::rlv2::map::RunMapConfig::from_snapshot(THEME, v))
        .transpose()?;
    let unlocked = state.get(&["rlv2", "outer", THEME, "buff", "unlocked"]);
    let mut layout = generate_rogue6_floor(
        pkg,
        floor,
        map_seed,
        config.as_ref(),
        Rogue6FloorOptions {
            mode_grade: difficulty.map_grade(),
            route,
            pilgrimage: has_relic(current, PILGRIMAGE),
            sunset_island: has_relic(current, PILGRIMAGE) && !has_relic(current, PACT),
            sandbox: has_relic(current, effects::SANDBOX_ALPHA) || has_relic(current, effects::SANDBOX_BETA),
            blueprint: has_relic(current, BLUEPRINT),
            portal_unlocked: buff_unlocked(unlocked.as_ref(), "rogue_6_outbuff_7"),
            scout_unlocked: buff_unlocked(unlocked.as_ref(), "rogue_6_outbuff_9"),
        },
    )?;
    let detail = pkg
        .record(RLV2_TABLE, RLV2_DETAILS, THEME)
        .ok_or_else(|| RuleError::internal("黑流树海主题缺失"))?;
    if let Some(config) = active_pool_config(state, THEME)? {
        layout.apply_stage_pool_config(&detail, map_seed, &config);
    }
    let zone = floor + 999;
    let key = zone.to_string();
    if recalled {
        invalidate_floor(state, current, &layout.map, &key)?;
    }
    let grid_key = layout.map["zones"][&key]["id"].as_str()
        .ok_or_else(|| RuleError::internal("黑流树海区域缺少 ID"))?.to_owned();
    let nodes = layout
        .map
        .pointer_mut(&format!("/zones/{zone}/nodes"))
        .and_then(Value::as_object_mut)
        .ok_or_else(|| RuleError::internal("黑流树海区域地图缺失"))?;
    story::register_island(state, &key, &layout.island_nodes)?;
    if let Some(id) = layout.island_story.as_deref() {
        crate::ext::ext_set(state, &["rlv2", "portal", "pinnedScenes", &key, id], json!(FateScene::RedButton.id()))?;
    }
    story::prepare_clues(state, current, nodes, floor, map_seed, pushes);
    if let Some((x, y)) = layout.fate_box {
        if let Some(fate) = effects::assign_fifth_floor_fate(nodes, &(100 * x + y).to_string(), layout.island_story.as_deref()) {
            if let Some((node, buoy)) = fate.marker(
                has_relic(current, effects::SANDBOX_ALPHA)
                    && has_relic(current, effects::SANDBOX_BETA),
                false,
            ) {
                attach(&mut nodes[node], buoy);
                pushes.push(buoy_appeared(buoy));
            }
            crate::ext::ext_set(state, effects::FATE_PRIVATE_PATH, json!(fate))?;
        }
    }
    let roll = weather_roll(state, current, from_hunt)?;
    let weather = effects::generate_practopia(
        pkg,
        nodes,
        floor,
        difficulty.weather_grade,
        seed(now, THEME, &format!("weather|{map_seed}")),
        roll,
    ).unwrap_or_default();
    let previous = current.pointer("/module/weather").cloned()
        .and_then(|value| serde_json::from_value::<Weather>(value).ok()).unwrap_or_default();
    for id in previous.covered_nodes().filter(|id| weather.main_at(id).is_none()) {
        state.remove_value_with_delta(&["rlv2", "current", "module", "weather", "effectArea", id])?;
    }
    for (section, id) in weather.archive_entries() {
        discover_domain(state, section, id)?;
    }
    let (sx, sy) = layout.start;
    let start_id = (sx * 100 + sy).to_string();
    let mut native_reveal = std::collections::BTreeSet::from([start_id.clone()]);
    for (id, node) in nodes.iter() {
        if matches!(node["type"].as_i64(), Some(4 | 4_194_304 | 8_388_608 | 32_768 | 67_108_864 | 268_435_456)) {
            native_reveal.insert(id.clone());
        }
        if node["type"].as_i64() == Some(67_108_864) {
            let pos = &node["pos"];
            let (Some(x), Some(y)) = (pos["x"].as_i64(), pos["y"].as_i64()) else { continue };
            native_reveal.extend(nodes.iter().filter_map(|(id, node)| {
                let pos = &node["pos"];
                (x.abs_diff(pos["x"].as_i64()?) + y.abs_diff(pos["y"].as_i64()?) <= 1)
                    .then_some(id.clone())
            }));
        }
    }
    if floor < 6 {
        for (id, node) in nodes.iter_mut() {
            if weather.blocks_natural_reveal(id) && !native_reveal.contains(id) {
                node["visibility"] = json!(if matches!(node["type"].as_i64(), Some(1 | 2 | 262_144 | 134_217_728)) { 2 } else { 1 });
            }
        }
    }
    let zone_id = if recalled && floor == 4 { "zone_4_1".to_owned() }
        else if floor == 6 && route == Rogue6Route::Replicate { "zone_7".to_owned() }
        else { format!("zone_{floor}") };
    super::super::blackstream_relics::triggers::prepare_nodes(pkg, current, &zone_id, nodes, map_seed, pushes);
    if recalled {
        for branch in ["relicCache", "relicShopNodes"] {
            crate::ext::ext_remove(state, &["rlv2", "run", branch, &key])?;
        }
    }
    let module = current
        .get_mut("module")
        .ok_or_else(|| RuleError::internal("黑流树海模块缺失"))?;
    module["weather"] = json!(weather);
    let start = layout.start;
    let projected: Map<String, Value> = nodes
        .iter()
        .map(|(id, node)| {
            let kind = node.get("type").and_then(Value::as_i64);
            let content = match kind {
                Some(8 | 4096 | 2_097_152 | 33_554_432) if floor > 1 => json!({"shop":{"goods":[]}}),
                Some(134_217_728) if node.get("stage").is_some() => {
                    json!({"savage":{"stageId":node["stage"]}})
                }
                _ => json!({}),
            };
            let visited = *id == start_id || kind == Some(268_435_456);
            (id.clone(), json!({"content":content,"state":if visited {2} else {0},"show":true}))
        })
        .collect();
    module["gridZone"]["zones"][&grid_key] = json!({"nodes":projected});
    module["gridZone"]["stepRemain"] = json!(layout.initial_ap.saturating_add(extra_ap).max(1));
    module["gridZone"]["needConfirmStepZero"] = json!(false);
    merge_generated_zones(&mut current["map"], &layout.map);
    super::super::portal::initialize_zone_dynamics(state, pkg, &detail, current, zone, start, now, recalled)?;
    let cursor = json!({"zone":zone,"position":{"x":start.0,"y":start.1}});
    super::super::portal::reveal_walkable_from_cursor(state, current, &cursor);
    if floor == 6 && route == Rogue6Route::Reconcile {
        if let Some(nodes) = current["map"]["zones"][&key]["nodes"].as_object() {
            let story = nodes
                .iter()
                .find(|(_, node)| node.get("type").and_then(Value::as_i64) == Some(32_768));
            if let Some((id, _)) = story {
                let scene = FateScene::TuningRitual;
                crate::ext::ext_set(
                    state,
                    &["rlv2", "portal", "pinnedScenes", &key, id],
                    json!(scene.id()),
                )?;
            }
        }
    }
    difficulty::count_region_entry(state, floor, recalled)?;
    Ok(cursor)
}

pub(in crate::rlv2) fn take_recall(state: &mut PlayerState, current: &mut Value) -> Result<bool, RuleError> {
    let slot = current
        .pointer("/inventory/relic")
        .and_then(Value::as_object)
        .and_then(|relics| {
            relics.iter().find(|(_, relic)| {
                relic.get("id").and_then(Value::as_str) == Some("rogue_6_relic_artifact_5")
            })
        })
        .map(|(slot, _)| slot.clone());
    let Some(slot) = slot else {
        return Ok(false);
    };
    current["inventory"]["relic"]
        .as_object_mut()
        .expect("validated relic inventory")
        .remove(&slot);
    state.remove_value_with_delta(&["rlv2", "current", "inventory", "relic", &slot])?;
    Ok(true)
}

fn invalidate_floor(
    state: &mut PlayerState,
    current: &Value,
    generated: &Value,
    key: &str,
) -> Result<(), RuleError> {
    let grid_key = current["map"]["zones"][key]["id"].as_str()
        .ok_or_else(|| RuleError::internal("追忆区域缺少 ID"))?;
    if generated["zones"][key]["id"].as_str() != Some(grid_key) {
        state.remove_value_with_delta(&["rlv2", "current", "module", "gridZone", "zones", grid_key])?;
    }
    let old = current
        .pointer(&format!("/map/zones/{key}/nodes"))
        .and_then(Value::as_object);
    let next = generated
        .pointer(&format!("/zones/{key}/nodes"))
        .and_then(Value::as_object)
        .ok_or_else(|| RuleError::internal("追忆重建地图缺失"))?;
    if let Some(old) = old {
        for (id, node) in old {
            let base = ["rlv2", "current", "map", "zones", key, "nodes", id];
            let grid = [
                "rlv2", "current", "module", "gridZone", "zones", grid_key, "nodes", id,
            ];
            if let Some(new) = next.get(id) {
                for name in node.as_object().into_iter().flat_map(|node| node.keys()) {
                    if !new.get(name).is_some() {
                        state.remove_value_with_delta(&[&base[..], &[name]].concat())?;
                    }
                }
                if new.get("type").and_then(Value::as_i64) != Some(134_217_728) {
                    state.remove_value_with_delta(&[&grid[..], &["content", "savage"]].concat())?;
                }
                if !matches!(
                    new.get("type").and_then(Value::as_i64),
                    Some(8 | 4096 | 2_097_152 | 33_554_432)
                ) {
                    state.remove_value_with_delta(&[&grid[..], &["content", "shop"]].concat())?;
                }
            } else {
                state.remove_value_with_delta(&base)?;
                state.remove_value_with_delta(&grid)?;
            }
        }
    }
    for path in [
        ["rlv2", "run", "gridBandits", key],
        ["rlv2", "run", "scrapShops", key],
        ["rlv2", "run", "storeroomShops", key],
        ["rlv2", "run", "scrapSoldAtShop", key],
        ["rlv2", "portal", "pinnedScenes", key],
    ] {
        crate::ext::ext_remove(state, &path)?;
    }
    crate::ext::ext_remove(state, effects::FATE_PRIVATE_PATH)?;
    Ok(())
}

pub(in crate::rlv2) fn attach(node: &mut Value, id: &str) {
    if !node["attach"].is_array() {
        node["attach"] = json!([]);
    }
    let tags = node["attach"].as_array_mut().expect("initialized attach");
    if !tags.iter().any(|tag| tag.as_str() == Some(id)) {
        tags.push(json!(id));
    }
}

fn fate(state: &mut PlayerState) -> Option<FifthFloorFate> {
    serde_json::from_value(crate::ext::ext_get(state, effects::FATE_PRIVATE_PATH)?).ok()
}

pub(in crate::rlv2) fn fifth_floor_scene(
    state: &mut PlayerState,
    zone: i64,
    node: &str,
) -> Option<&'static str> {
    if zone != 1004 {
        return None;
    }
    Some(fate(state)?.scene(node)?.id())
}

pub(in crate::rlv2) fn buoy_appeared(id: &str) -> Value {
    json!({"path":"rlv2GotNodeBuoy","payload":{"id":id}})
}

pub(in crate::rlv2) fn mark_fate(
    state: &mut PlayerState,
    current: &mut Value,
    pushes: &mut Vec<Value>,
) -> Result<bool, RuleError> {
    let Some(fate) = fate(state) else {
        return Ok(false);
    };
    let Some((id, buoy)) = fate.marker(false, true) else {
        return Ok(false);
    };
    let node = current
        .pointer_mut(&format!("/map/zones/1004/nodes/{id}"))
        .ok_or_else(|| RuleError::internal("目标命运节点缺失"))?;
    if node["attach"].as_array().is_some_and(|tags| tags.iter().any(|tag| tag.as_str() == Some(buoy))) {
        return Ok(false);
    }
    attach(node, buoy);
    pushes.push(json!({"path":"rlv2NodeChange","payload":{"nodeList":[id]}}));
    pushes.push(buoy_appeared(buoy));
    Ok(true)
}

pub(in crate::rlv2) fn active_weather(current: &Value, zone: i64) -> Weather {
    if (1000..=1005).contains(&zone) {
        current
            .pointer("/module/weather")
            .cloned()
            .and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default()
    } else {
        Weather::default()
    }
}

pub(in crate::rlv2) fn storeroom_at(current: &Value, zone: &str, node: &str) -> Option<(usize, i64)> {
    active_weather(current, zone.parse().ok()?).storeroom_at(node)
}

pub(in crate::rlv2) fn scrap_sale_value(current: &Value, value: i64) -> i64 {
    let percent = cursor_node_with_index(current)
        .and_then(|(zone, node, ..)| storeroom_at(current, &zone, &node))
        .map_or(100, |(_, percent)| percent);
    value.max(0).saturating_mul(percent) / 100
}

pub(in crate::rlv2) fn weather_move<'a>(
    pkg: &Package,
    current: &mut Value,
    player: &mut Value,
    weather: &mut Weather,
    route: impl IntoIterator<Item = &'a str>,
) -> Result<(), RuleError> {
    let ignores = relics(current)
        .flat_map(|id| relic_buffs(pkg, THEME, id).unwrap_or_default())
        .any(|buff| buff.key == "ban_buff"
            && buff.text("buff_key").as_deref() == Some("immediate_cost_on_weather_step"));
    let impact = weather.advance_route(route, ignores);
    impact.apply_to_property(&mut player["property"]);
    scrap::appreciate_natural(pkg, current, impact.natural_scrap_value_gain)?;
    current["module"]["weather"] = json!(weather);
    Ok(())
}

pub(in crate::rlv2) fn clear_weather(
    state: &mut PlayerState,
    pkg: &Package,
    player: &mut Value,
    zone: i64,
    node: &str,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Ok(Vec::new());
    };
    let mut weather = active_weather(&current, zone);
    let covered: Vec<_> = weather.covered_nodes().map(str::to_owned).collect();
    let Some(clear) = weather.clear_on_source_destroyed(node) else {
        return Ok(Vec::new());
    };
    for id in &covered {
        state.remove_value_with_delta(&["rlv2", "current", "module", "weather", "effectArea", id])?;
    }
    let detail = pkg
        .record(RLV2_TABLE, RLV2_DETAILS, THEME)
        .ok_or_else(|| RuleError::internal("黑流树海主题缺失"))?;
    let buffs = relics(&current)
        .flat_map(|id| relic_buffs(pkg, THEME, id).unwrap_or_default())
        .filter(|buff| buff.key == "immediate_reward_on_weather_clear")
        .collect::<Vec<_>>();
    let mut messages = vec![clear.push_message()];
    for buff in buffs {
        let count = (buff.num("count").unwrap_or(1.) as i64).clamp(0, 8);
        match buff.text("id").as_deref() {
            Some("rogue_6_ap") => {
                let ap = current
                    .pointer("/module/gridZone/stepRemain")
                    .and_then(Value::as_i64)
                    .unwrap_or_default();
                current["module"]["gridZone"]["stepRemain"] = json!(ap.saturating_add(count));
            }
            Some("pool_treasure") => {
                messages.extend(super::super::blackstream_relics::grant_effect(
                    state, pkg, &detail, &mut current, player, "pool_treasure",
                    count, now, &format!("clear-weather|{zone}|{node}"),
                )?);
            }
            _ => {}
        }
    }
    current["module"]["weather"] = json!(weather);
    state.set_value(&["rlv2", "current", "module"], current["module"].take())?;
    state.set_value(
        &["rlv2", "current", "inventory"],
        current["inventory"].take(),
    )?;
    run_counter_add(state, &["weatherCleared"], 1);
    run_counter_add(state, &["domains", "clear", &clear.main_id], 1);
    if matches!(current.pointer("/game/mode").and_then(Value::as_str), Some("NORMAL" | "MONTH_TEAM")) {
        crate::medal_progress::record_rlv2_weather_clear(state, pkg, now, THEME)?;
    }
    Ok(messages)
}
