use crate::rlv2::common::RunSection;
use crate::rlv2::development::effects::{self as native_growth, Effect as Growth};
use dtnext_rules_core::prelude::*;
use super::super::rogue_6_difficulty::{self as difficulty, DifficultyEffects};
use super::super::rogue_6_effects::{
    self as effects, FateScene, FifthFloorFate, PractopiaRoll, Weather,
};
use super::super::rogue_6_story::{self as story, BLUEPRINT, PACT, PILGRIMAGE};
use super::super::*;
use serde::Deserialize;
use crate::rlv2::map::rogue_6::{generate_rogue_6_floor, Rogue6FloorOptions, Rogue6Route};

const THEME: &str = "rogue_6";
const HUNT: &[&str] = &["rlv2", "run", "gridHunt"];
const HUNT_CLEARED: &[&str] = &["rlv2", "run", "gridHuntCleared"];
const HUNT_MEDAL: &str = "rogue_6_relic_fight_30";

pub(in crate::rlv2) fn hunt_waiting(state: &mut PlayerState) -> bool {
    crate::ext::ext_get(state, HUNT).is_some()
}

fn hunt_stage(detail: &Record<'_>, current: &Value, zone: i64, random: u64) -> Option<(String, bool)> {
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
            node.field_i64("type") == Some(4)
                && node.field_bool("zone_end") == Some(true)
        })
        .find_map(|node| node.field_str("stage"))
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
    let mut rng = SeededRng::new(random);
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
) -> RuleResult<bool> {
    if current["game"]["theme"].as_str() != Some(THEME)
        || player.field_str("state") != Some("WAIT_MOVE")
        || player.field_array("pending")
            .is_none_or(|events| !events.is_empty())
    {
        return Ok(false);
    }
    super::super::portal::complete_domain_node(state, current, player)?;
    let cache = super::super::rogue_6_relics::triggers::finish_cache(state, pkg, current, player, now, pushes)?;
    let revealed = super::super::portal::reveal_walkable_from_cursor(state, current, &player["cursor"]);
    let map_changed = cache || !revealed.is_empty();
    if !revealed.is_empty() {
        let zone = player["cursor"]["zone"].i64_or_zero();
        super::super::rogue_6_bands::on_zone_revealed(state, pkg, current, player, zone, &current["map"])?;
        pushes.push(push::node_change(revealed));
    }
    if current["module"]["gridZone"]["stepRemain"].as_i64()
            != Some(0)
    {
        return Ok(map_changed);
    }
    let mut zone = player["cursor"]["zone"].i64_or_zero();
    let returned = super::super::portal::grid_leave_if_exhausted(state, current, player, zone)?;
    if returned {
        if current["module"]["gridZone"]["stepRemain"].as_i64()
            != Some(0)
        {
            return Ok(true);
        }
        zone = player["cursor"]["zone"].i64_or_zero();
    }
    if !(1000..=1005).contains(&zone)
        || hunt_waiting(state)
        || crate::ext::ext_get_i64(state, HUNT_CLEARED) == Some(zone)
    {
        return Ok(returned || map_changed);
    }
    let detail = pkg.rogue_detail(THEME).or_internal("黑流树海主题缺失")?;
    let visit = exploration::cursor_visit_key(player).or_internal("追猎缺少当前位置")?;
    let random = random::RunRandom::load(state)?.derive(random::RngDomain::Battle,&[THEME,"hunt",&visit]);
    let (stage, boss) = hunt_stage(&detail, current, zone, random).or_internal("当前区域缺少追猎关卡")?;
    let position = &player["cursor"]["position"];
    let x = position.field_i64("x").or_internal("追猎缺少当前位置")?;
    let y = position.field_i64("y").or_internal("追猎缺少当前位置")?;
    let node_id = (x * 100 + y).to_string();
    let node = current
        .pointer_mut(&format!("/map/zones/{zone}/nodes/{node_id}")).or_internal("追猎当前位置不在地图中")?;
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
    super::super::rogue_6_relics::triggers::start_hunt_layers(state, pkg, current)?;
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
) -> RuleResult<String> {
    let hunt = crate::ext::ext_get(state, HUNT).or_bad_request("没有待启动的追猎")?;
    let stage = hunt.field_str("stage")
        .unwrap_or_default();
    RuleError::reject_if(requested != stage || stage.is_empty(), "请求关卡与当前追猎不匹配")?;
    let mut player = state.run_part(RunSection::Player).or_internal("缺少玩家状态")?;
    let event = player.pointer_mut("/pending/0").or_bad_request("追猎尚未就绪")?;
    if event.get("index") != hunt.get("event")
        || event["content"]["battle"]["state"].as_i64()
            != Some(0)
    {
        return Err(RuleError::bad_request("追猎尚未就绪或已经启动"));
    }
    let zone = hunt["zone"].i64_or_zero();
    let node_id = hunt["node"]
        .as_str().and_then(|id| id.parse::<i64>().ok()).or_internal("追猎节点状态无效")?;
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
    state.save_part(RunSection::Player, player)?;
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
    pkg: &crate::Context<'_>,
    player: &mut Value,
    victory: bool,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let mut pushes = Vec::new();
    let hunt =
        crate::ext::ext_get(state, HUNT).or_internal("追猎上下文缺失")?;
    let zone = hunt["zone"].as_i64().or_internal("追猎区域缺失")?;
    let zone_key = zone.to_string();
    let node = hunt["node"].as_str().or_internal("追猎节点缺失")?;
    let original = &hunt["original"];
    if original.get("stage").is_none() {
        state.remove_value_with_delta(&[
            "rlv2", "current", "map", "zones", &zone_key, "nodes", node, "stage",
        ])?;
    }
    state.set_value(
        &["rlv2", "current", "map", "zones", &zone_key, "nodes", node],
        original,
    )?;
    crate::ext::ext_remove(state, HUNT)?;
    if victory {
        crate::ext::ext_set_i64(state, HUNT_CLEARED, zone)?;
        run_counter_add(state, &["huntWins"], 1);
        let mut current = state.get(&["rlv2", "current"]).or_internal("追猎对局缺失")?;
        if let Some(stage) = hunt["stage"].as_str() {
            super::super::monthly::note_hunt_victory(state, pkg, &current["game"], stage);
        }
        if !has_relic(&current, HUNT_MEDAL) {
            let detail = pkg.rogue_detail(THEME).or_internal("黑流树海主题缺失")?;
            pushes.extend(super::super::rogue_6_relics::gain(state, pkg, &detail, &mut current, player, HUNT_MEDAL, now)?);
            state.set_value(
                &["rlv2", "current", "inventory", "relic"],
                current["inventory"]["relic"].take(),
            )?;
        }
    }
    Ok(pushes)
}

pub(in crate::rlv2) fn take_hunt_clear(state: &mut PlayerState, zone: i64) -> RuleResult<bool> {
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
    .filter(|id| detail.dict_record("Items", id).is_some())
    .collect::<Vec<_>>();
    let mut rng = SeededRng::new(seed(now, THEME, &format!("hunt-ticket|{stage}")));
    tickets
        .get(rng_below(&mut rng, tickets.len()))
        .map(|id| vec![json!({"index":0,"done":0,"items":[{"sub":0,"id":id,"count":1}]})])
        .unwrap_or_default()
}

fn relics(current: &Value) -> impl Iterator<Item = &str> {
    current["inventory"]["relic"].as_object()
        .into_iter()
        .flat_map(|items| items.values())
        .filter_map(|item| item.get("id")?.as_str())
}

fn route(pkg: &Package, current: &Value) -> Rogue6Route {
    if has_relic(current, PACT) {
        Rogue6Route::Replicate
    } else if story::has_expedition_ending_relic(pkg, current) {
        Rogue6Route::Reconcile
    } else {
        Rogue6Route::Reboot
    }
}

#[derive(Default)]
struct WeatherRequest {
    forced_type: Option<String>,
    guaranteed: bool,
    token: Option<(&'static str, i64)>,
}

impl WeatherRequest {
    fn roll(&self) -> PractopiaRoll<'_> {
        if let Some(kind) = self.forced_type.as_deref() {
            PractopiaRoll::ForcedType(kind)
        } else if self.guaranteed {
            PractopiaRoll::Guaranteed
        } else {
            PractopiaRoll::Natural
        }
    }

    fn commit(&self, state: &mut PlayerState) -> RuleResult {
        if let Some((id, used)) = self.token {
            crate::ext::ext_set_i64(state, &["rlv2", "run", "weatherUsed", id], used.saturating_add(1))?;
        }
        Ok(())
    }
}

fn authored_weather(pkg: &Package, id: &str) -> Option<WeatherRequest> {
    let effects = relic_buffs(pkg, THEME, id)?;
    effects.iter().find_map(|buff| match buff.key.as_str() {
        "zone_into_force_weather" if buff.num("limit") == Some(1.0) => {
            let forced_type = buff.text("id").filter(|kind| !kind.is_empty())?;
            Some(WeatherRequest { forced_type: Some(forced_type), ..WeatherRequest::default() })
        }
        "weather_prob_up_once" if buff.num("prob") == Some(1.0) => {
            Some(WeatherRequest { guaranteed: true, ..WeatherRequest::default() })
        }
        _ => None,
    })
}

fn weather_roll(
    state: &mut PlayerState, pkg: &Package, current: &Value, from_hunt: bool,
) -> WeatherRequest {
    for id in ["rogue_6_next_weather_1", "rogue_6_next_weather_2", "rogue_6_bad_weather_force"] {
        let path = ["rlv2", "run", "weatherUsed", id];
        let supplied = current.pointer("/inventory/consumable")
            .and_then(|items| items[id].as_i64()).unwrap_or(0);
        let used = crate::ext::ext_get_i64(state, &path).unwrap_or(0);
        if used < supplied.max(i64::from(has_relic(current, id))) {
            if let Some(mut request) = authored_weather(pkg, id) {
                request.token = Some((id, used));
                return request;
            }
        }
    }
    if from_hunt {
        for mark in crate::rlv2::buffs::View::new(THEME).with_package(pkg).with_current(current)
            .bands_at("afterBattle", false).filter(|buff| buff.key == "battle_extra_reward"
                && buff.num("is_zone_end_battle") == Some(1.)
                && buff.num("count").is_some_and(|n| n > 0.))
        {
            if let Some(request) = mark.text("id").and_then(|id| authored_weather(pkg, &id)) {
                return request;
            }
        }
    }
    WeatherRequest::default()
}

pub(in crate::rlv2) fn discover_domain(state: &mut PlayerState, section: &str, id: &str) -> RuleResult {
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

/// 黑潭的初始步数属于目标区域，不属于承载该区域的地图模板。
pub(in crate::rlv2) fn secret_entry_ap(pkg: &Package, detail: &Record<'_>, zone: &str) -> Option<i64> {
    const AP: &str = "rogue_6_ap";
    detail.dict_record("Items", AP)?;
    let buffs = relic_buffs(pkg, THEME, "rogue_6_feature_ap_1")?;
    let mut matches = buffs.iter().filter(|buff| {
        buff.key == "secret_into_reward"
            && buff.label_value("zone") == Some(zone)
            && buff.label_value("id") == Some(AP)
    });
    let amount = matches.next()?.num("count")?;
    (matches.next().is_none() && amount.is_finite() && amount > 0.0
        && amount.fract() == 0.0 && amount <= f64::from(i32::MAX))
        .then_some(amount as i64)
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
) -> RuleResult<Value> {
    let difficulty = DifficultyEffects::for_run(pkg, current);
    let route = route(pkg, current);
    let config = super::super::map::custom_floor_config(state, pkg, THEME, floor, "常规地图")?;
    let unlocked = crate::rlv2::development::run_nodes(state, THEME);
    let mut layout = generate_rogue_6_floor(
        pkg,
        floor,
        map_seed,
        Some(&config),
        Rogue6FloorOptions {
            blur_exit: difficulty.blur_exit(),
            resident_camps: difficulty.resident_camps(),
            route,
            pilgrimage: has_relic(current, PILGRIMAGE),
            sunset_island: has_relic(current, PILGRIMAGE) && !has_relic(current, PACT),
            sandbox: has_relic(current, effects::SANDBOX_ALPHA) || has_relic(current, effects::SANDBOX_BETA),
            blueprint: has_relic(current, BLUEPRINT),
            portal_unlocked: native_growth::amount(pkg, THEME, unlocked.as_ref(), Growth::Portal, None) > 0,
            scout_unlocked: native_growth::amount(pkg, THEME, unlocked.as_ref(), Growth::Expedition, None) > 0,
        },
    )?;
    let detail = pkg.rogue_detail(THEME).or_internal("黑流树海主题缺失")?;
    if let Some(config) = active_pool_config(state, THEME)? {
        layout.apply_stage_pool_config(&detail, map_seed, &config);
    }
    let zone = floor + 999;
    let key = zone.to_string();
    let zone_id = if recalled && floor == 4 { "zone_4_1".to_owned() }
        else if floor == 6 && route == Rogue6Route::Replicate { "zone_7".to_owned() }
        else { format!("zone_{floor}") };
    if recalled {
        invalidate_floor(state, current, &layout.map, &key)?;
    }
    let grid_key = layout.map["zones"][&key]["id"].as_str().or_internal("黑流树海区域缺少 ID")?.to_owned();
    let nodes = layout
        .map
        .pointer_mut(&format!("/zones/{zone}/nodes"))
        .and_then(Value::as_object_mut).or_internal("黑流树海区域地图缺失")?;
    story::register_island(state, &key, &layout.island_nodes)?;
    if let Some(id) = layout.island_story.as_deref() {
        crate::ext::ext_set(state, &["rlv2", "portal", "pinnedScenes", &key, id], json!(FateScene::RedButton.id()))?;
    }
    story::prepare_clues(state, pkg, &detail, current, nodes, &zone_id, map_seed, pushes);
    if let Some((x, y)) = layout.fate_box {
        if let Some(fate) = effects::assign_fifth_floor_fate(nodes, &(100 * x + y).to_string(), layout.island_story.as_deref()) {
            if let Some((node, buoy)) = fate.marked_box(
                has_relic(current, effects::SANDBOX_ALPHA)
                    && has_relic(current, effects::SANDBOX_BETA),
                false,
            ).zip(story::fate_marker(&detail, &zone_id)) {
                attach(&mut nodes[node], buoy);
                pushes.push(push::buoy_appeared(buoy));
            }
            crate::ext::ext_set(state, effects::FATE_PRIVATE_PATH, json!(fate))?;
        }
    }
    let request = weather_roll(state, pkg, current, from_hunt);
    let weather = effects::generate_practopia(
        pkg,
        nodes,
        floor,
        difficulty.weather_grade(),
        random::RunRandom::load(state)?.derive(random::RngDomain::Mechanism,&[THEME,"floor-weather",&key,&map_seed.to_string()]),
        request.roll(),
    );
    if weather.is_some() {
        request.commit(state)?;
    }
    let weather = weather.unwrap_or_default();
    let previous = current.pointer("/module/weather")
        .and_then(|value| Weather::deserialize(value).ok()).unwrap_or_default();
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
    super::super::rogue_6_relics::triggers::prepare_nodes(pkg, current, &zone_id, nodes, map_seed, pushes);
    if recalled {
        for branch in ["relicCache", "relicShopNodes"] {
            crate::ext::ext_remove(state, &["rlv2", "run", branch, &key])?;
        }
    }
    let module = current.get_mut("module").or_internal("黑流树海模块缺失")?;
    module["weather"] = json!(weather);
    let start = layout.start;
    let projected: Map<String, Value> = nodes
        .iter()
        .map(|(id, node)| {
            let kind = node.field_i64("type");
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
                .find(|(_, node)| node.field_i64("type") == Some(32_768));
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

pub(in crate::rlv2) fn take_recall(state: &mut PlayerState, current: &mut Value) -> RuleResult<bool> {
    let slot = current["inventory"]["relic"].as_object()
        .and_then(|relics| {
            relics.iter().find(|(_, relic)| {
                relic.field_str("id") == Some("rogue_6_relic_artifact_5")
            })
        })
        .map(|(slot, _)| slot.clone());
    let slot = some_or!(slot, return Ok(false));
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
) -> RuleResult {
    let grid_key = current["map"]["zones"][key]["id"].as_str().or_internal("追忆区域缺少 ID")?;
    if generated["zones"][key]["id"].as_str() != Some(grid_key) {
        state.remove_value_with_delta(&["rlv2", "current", "module", "gridZone", "zones", grid_key])?;
    }
    let old = current
        .pointer(&format!("/map/zones/{key}/nodes"))
        .and_then(Value::as_object);
    let next = generated
        .pointer(&format!("/zones/{key}/nodes"))
        .and_then(Value::as_object).or_internal("追忆重建地图缺失")?;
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
                if new.field_i64("type") != Some(134_217_728) {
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

fn fate(state: &mut PlayerState) -> RuleResult<Option<FifthFloorFate>> {
    crate::ext::ext_read(state, effects::FATE_PRIVATE_PATH)
}

pub(in crate::rlv2) fn fifth_floor_scene(
    state: &mut PlayerState,
    zone: i64,
    node: &str,
) -> RuleResult<Option<&'static str>> {
    if zone != 1004 {
        return Ok(None);
    }
    Ok(fate(state)?.and_then(|fate| fate.scene(node)).map(|scene| scene.id()))
}

pub(in crate::rlv2) fn mark_fate(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &mut Value,
    pushes: &mut Vec<Value>,
) -> RuleResult<bool> {
    let fate = some_or!(fate(state)?, return Ok(false));
    let id = some_or!(fate.marked_box(false, true), return Ok(false));
    let buoy = current["map"]["zones"]["1004"]["id"].as_str()
        .and_then(|zone| story::fate_marker(detail, zone))
        .or_bad_request("原包缺少命运所指的真箱标记")?;
    let node = current.pointer_mut(&format!("/map/zones/1004/nodes/{id}")).or_internal("目标命运节点缺失")?;
    if node["attach"].as_array().is_some_and(|tags| tags.iter().any(|tag| tag.as_str() == Some(buoy))) {
        return Ok(false);
    }
    attach(node, buoy);
    pushes.push(push::node_change([id]));
    pushes.push(push::buoy_appeared(buoy));
    Ok(true)
}

pub(in crate::rlv2) fn active_weather(current: &Value, zone: i64) -> Weather {
    if (1000..=1005).contains(&zone) {
        current
            .pointer("/module/weather")
            .and_then(|value| Weather::deserialize(value).ok())
            .unwrap_or_default()
    } else {
        Weather::default()
    }
}

pub(in crate::rlv2) fn storeroom_at(pkg: &Package, current: &Value, zone: &str, node: &str) -> Option<(usize, i64)> {
    active_weather(current, zone.parse().ok()?).storeroom_at(pkg, node)
}

pub(in crate::rlv2) fn scrap_sale_value(pkg: &Package, current: &Value, value: i64) -> i64 {
    let percent = cursor_node(current)
        .and_then(|CursorNode { zone_key: zone, index: node, .. }| storeroom_at(pkg, current, &zone, &node))
        .map_or(100, |(_, percent)| percent);
    value.max(0).saturating_mul(percent) / 100
}

pub(in crate::rlv2) fn weather_move<'a>(
    pkg: &Package,
    current: &mut Value,
    player: &mut Value,
    weather: &mut Weather,
    route: impl IntoIterator<Item = &'a str>,
) -> RuleResult {
    let ignores = relics(current)
        .flat_map(|id| relic_buffs(pkg, THEME, id).unwrap_or_default())
        .any(|buff| buff.key == "ban_buff"
            && buff.text("buff_key").as_deref() == Some("immediate_cost_on_weather_step"));
    let impact = weather.advance_route(pkg, route, ignores);
    impact.apply_to_property(&mut player["property"]);
    scrap::appreciate_natural(pkg, current, impact.natural_scrap_value_gain)?;
    current["module"]["weather"] = json!(weather);
    Ok(())
}

pub(in crate::rlv2) fn clear_weather(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    zone: i64,
    node: &str,
    receipt: &str,
    now: i64,
) -> RuleResult<Vec<Value>> {
    let mut current = some_or!(state.get(&["rlv2", "current"]), return Ok(Vec::new()));
    let mut weather = active_weather(&current, zone);
    let covered: Vec<_> = weather.covered_nodes().map(str::to_owned).collect();
    let clear = some_or!(weather.clear_on_source_destroyed(node), return Ok(Vec::new()));
    for id in &covered {
        state.remove_value_with_delta(&["rlv2", "current", "module", "weather", "effectArea", id])?;
    }
    let buffs = super::relics::instances(&current)
        .filter(|(_, relic)| relic["used"].as_bool() != Some(true))
        .filter_map(|(slot, relic)| Some((slot, relic["id"].as_str()?)))
        .flat_map(|(slot, id)| relic_buffs(pkg, THEME, id).unwrap_or_default().into_iter().enumerate()
            .filter(|(_, buff)| buff.key == "immediate_reward_on_weather_clear")
            .map(move |(row, buff)| (format!("{slot}:{id}:{row}"), buff)))
        .collect::<Vec<_>>();
    let messages = vec![clear.push_message()];
    for (source, buff) in buffs {
        let count = (buff.num("count").unwrap_or(1.) as i64).clamp(0, 8);
        match buff.text("id").as_deref() {
            Some("rogue_6_ap") => {
                let ap = current["module"]["gridZone"]["stepRemain"].i64_or_zero();
                current["module"]["gridZone"]["stepRemain"] = json!(ap.saturating_add(count));
            }
            Some(pool @ "pool_treasure") => {
                super::reward_pools::defer(state, "weatherClear", receipt, &source, pool, Some(count))?;
            }
            _ => {}
        }
    }
    current["module"]["weather"] = json!(weather);
    state.save_part(RunSection::Module, current["module"].take())?;
    state.save_part(RunSection::Inventory, current["inventory"].take())?;
    run_counter_add(state, &["weatherCleared"], 1);
    run_counter_add(state, &["domains", "clear", &clear.main_id], 1);
    if matches!(current["game"]["mode"].as_str(), Some("NORMAL" | "MONTH_TEAM")) {
        (pkg.services.weather_clear)(state, pkg, now, THEME)?;
    }
    Ok(messages)
}
