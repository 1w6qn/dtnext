use super::{
    ensure_active, flag, number, record_ap, roll, story, unlock_node, Context,
    MAIN_LAYOUT,
};
use crate::sandbox_v2::battle;
use crate::sandbox_v2::economy;
use anyhow::{anyhow, ensure, Context as _, Result};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

// The current CN content exposes these item ranges in the choice and expedition
// descriptions. Keep the normalized item IDs and counts independent of locale.
static EFFECT_ITEMS: LazyLock<Value> = LazyLock::new(|| {
    dtnext_json::from_str(include_str!("event_items.json")).expect("sandbox V2 choice items")
});

pub(super) fn spawn(
    game: &mut Value,
    data: &Value,
    node_id: &str,
    event_id: &str,
    source: Value,
    badge: i64,
) -> Result<()> {
    let scene = data["eventData"][event_id]["enterSceneId"]
        .as_str()
        .context("unknown sandbox event")?;
    let next_inst = game["event"]["node"]
        .as_object()
        .into_iter()
        .flatten()
        .flat_map(|(_, items)| list(items))
        .map(|row| number(&row["instId"]))
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    let rows = array_mut(&mut game["event"]["node"][node_id]);
    if !rows.iter().any(|row| row["id"].as_str() == Some(event_id)) {
        rows.push(json!({"instId":next_inst,"id":event_id,"scene":scene,"state":0,"badge":badge,"src":source}));
    }
    Ok(())
}

struct Selection<'a> {
    dungeon: &'static str,
    node: &'a str,
    choice: &'a str,
    index: usize,
    instance: Value,
}

fn selection<'a>(ctx: &Context<'_>, req: &'a Value) -> Result<Selection<'a>> {
    ensure_active(ctx)?;
    let dungeon = ctx.active_dungeon();
    let node = text(req, "nodeId")?;
    let event = text(req, "eventId")?;
    let choice = text(req, "choiceId")?;
    ensure!(
        number(&ctx.save[dungeon]["map"]["node"][node]["state"]) > 0,
        "sandbox event node is locked"
    );
    let (index, instance) = list(&ctx.save[dungeon]["event"]["node"][node])
        .iter()
        .enumerate()
        .find(|(_, row)| row["id"].as_str() == Some(event))
        .context("sandbox event is unavailable")?;
    let scene_id = instance["scene"]
        .as_str()
        .context("sandbox event has no current scene")?;
    let valid = list(&ctx.data["eventSceneData"][scene_id]["choiceIds"])
        .iter()
        .any(|id| id.as_str() == Some(choice));
    ensure!(valid, "sandbox event choice is unavailable in this scene");
    Ok(Selection {
        dungeon,
        node,
        choice,
        index,
        instance: instance.clone(),
    })
}

pub(super) fn choose(ctx: &mut Context<'_>, req: &Value) -> Result<Value> {
    let sel = selection(ctx, req)?;
    let choice = &ctx.data["eventChoiceData"][sel.choice];
    let kind = number(&choice["type"]);
    ensure!(
        kind == 1 || kind == 2,
        "sandbox choice requires an expedition"
    );
    let action_cost = number(&choice["costAction"]);
    let item_effect = &EFFECT_ITEMS["choices"][sel.choice];
    let mut costs = BTreeMap::new();
    for row in list(&item_effect["cost"]) {
        let id = text(row, 0)?;
        let count = item_quantity(ctx, id, number(&row[1]));
        *costs.entry(id).or_insert(0i64) += count;
    }
    if number(&ctx.save[sel.dungeon]["game"]["ap"]) < action_cost {
        return Ok(json!({"success":false,"items":[],"finish":false}));
    }
    for (id, count) in &costs {
        if economy::item_count(ctx, id)? < *count {
            return Ok(json!({"success":false,"items":[],"finish":false}));
        }
    }
    let mut items = award_ranges(ctx, &item_effect["reward"], sel.choice)?;
    if let Some((kind, better)) = choice_random_item(sel.choice) {
        if let Some(id) = random_item(ctx, kind, better, sel.choice) {
            economy::change_item(ctx, &id, 1)?;
            items.push(json!({"id":id,"count":1,"type":"SANDBOX_PERM"}));
        }
    }
    for (id, count) in costs {
        economy::change_item(ctx, id, -count)?;
    }
    spend_ap(ctx, sel.dungeon, action_cost)?;

    let next_scene = sel
        .choice
        .strip_prefix("choice_")
        .map(|id| format!("scene_{id}"))
        .filter(|id| ctx.data["eventSceneData"][id].is_object());
    let finish = next_scene.is_none();
    let completed_choice = kind == 1
        && !sel.choice.contains("_leave")
        && next_scene.as_ref().is_none_or(|scene| {
            list(&ctx.data["eventSceneData"][scene]["choiceIds"])
                .iter()
                .filter_map(Value::as_str)
                .all(|choice| choice.contains("_leave"))
        });
    if let Some(scene) = next_scene {
        ctx.save[sel.dungeon]["event"]["node"][sel.node][sel.index]["scene"] = json!(scene);
    } else if sel.choice.ends_with("_leave") {
        // 暂时离开 keeps the current scene available to revisit later.
    } else {
        remove_event(ctx, &sel);
    }
    if completed_choice && sel.dungeon == "main" {
        if let Some(id) = sel.instance["src"]["id"]
            .as_str()
            .filter(|id| !id.is_empty())
        {
            if !story::controls_choice(sel.choice) {
                complete_quest(ctx, id);
            }
        }
        if number(&ctx.save["main"]["map"]["node"][sel.node]["type"]) == 9 {
            unlock_node(ctx, "main", sel.node)?;
        }
    }
    match sel.choice {
        "choice_forest_1_5" | "choice_bug_2_2" | "choice_pig_1_2" => {
            battle::trigger_raid(ctx, sel.dungeon, sel.node, sel.choice)?;
        }
        "choice_weather_1_1" => {
            let zone = ctx.save[sel.dungeon]["map"]["node"][sel.node]["zone"].clone();
            let nodes = ctx.save[sel.dungeon]["map"]["node"]
                .as_object_mut()
                .context("sandbox map nodes are missing")?;
            for node in nodes.values_mut().filter(|node| node["zone"] == zone) {
                let level = number(&node["weatherLv"]);
                node["weatherLv"] = json!((level - 1).max(0));
            }
        }
        _ => {}
    }
    let effect = match sel.choice {
        "choice_pray_1_1" => Some("event_effect_xbbird"),
        "choice_pray_2_1" => Some("event_effect_xbtor"),
        "choice_scan_1_1" => Some("event_effect_hiddenstone"),
        "choice_wounded_1_1" => Some("event_effect_xbmgbird"),
        "choice_wounded_2_1" => Some("event_effect_vegetation"),
        "choice_tribe_1_1" => Some("event_effect_rushdown"),
        "choice_tribe_1_2" => Some("event_effect_rushup"),
        _ => None,
    };
    if let Some(effect) = effect {
        add_effect(ctx, sel.dungeon, effect)?;
    }
    if sel.dungeon == "main" {
        story::choice(ctx, sel.choice)?;
    }
    Ok(json!({"success":true,"items":items,"finish":finish}))
}

fn add_effect(ctx: &mut Context<'_>, dungeon: &str, id: &str) -> Result<()> {
    let row = &ctx.data["eventEffectData"][id];
    let duration = number(&row["duration"]);
    let buff = row["buffId"]
        .as_str()
        .context("missing sandbox event effect")?;
    let effects = array_mut(&mut ctx.save[dungeon]["event"]["effect"]);
    if let Some(effect) = effects
        .iter_mut()
        .find(|effect| effect["id"].as_str() == Some(id))
    {
        effect["day"] = json!(duration);
    } else {
        let next = effects
            .iter()
            .map(|row| number(&row["instId"]))
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        effects.push(json!({"instId":next,"id":id,"day":duration}));
    }
    let runes = array_mut(&mut ctx.save["buff"]["rune"]["global"]);
    if !runes.iter().any(|rune| rune.as_str() == Some(buff)) {
        runes.push(json!(buff));
    }
    Ok(())
}

fn advance_effects(ctx: &mut Context<'_>) {
    let mut finished = BTreeSet::new();
    let effects = array_mut(&mut ctx.save["main"]["event"]["effect"]);
    effects.retain_mut(|effect| {
        let day = number(&effect["day"]);
        if day > 1 {
            effect["day"] = json!(day - 1);
            true
        } else {
            if let Some(buff) = effect["id"]
                .as_str()
                .and_then(|id| ctx.data["eventEffectData"][id]["buffId"].as_str())
            {
                finished.insert(buff);
            }
            false
        }
    });
    array_mut(&mut ctx.save["buff"]["rune"]["global"])
        .retain(|rune| rune.as_str().is_none_or(|id| !finished.contains(id)));
}

pub(super) fn start_mission(ctx: &mut Context<'_>, req: &Value) -> Result<Value> {
    let sel = selection(ctx, req)?;
    ensure!(
        sel.dungeon == "main",
        "expeditions require the main sandbox map"
    );
    let choice = &ctx.data["eventChoiceData"][sel.choice];
    let id = choice["expeditionId"]
        .as_str()
        .context("sandbox event choice has no expedition")?;
    let expedition = &ctx.data["expeditionData"][id];
    let chars = req["charList"]
        .as_array()
        .context("missing expedition operators")?;
    ensure!(
        !chars.is_empty() && chars.len() as i64 == number(&expedition["charCnt"]),
        "invalid expedition operator count"
    );
    let need_elite = number(&expedition["minEliteRank"]);
    let professions = number(&expedition["profession"]);
    let busy: BTreeSet<i64> = list(&ctx.save["mission"]["squad"])
        .iter()
        .flat_map(|row| list(&row["char"]))
        .chain(list(&ctx.save["supply"]["char"]))
        .chain(list(&ctx.save["troop"]["usedChar"]))
        .filter_map(Value::as_i64)
        .collect();
    let mut seen = BTreeSet::new();
    for entry in chars {
        let inst_id = entry
            .as_i64()
            .filter(|id| *id > 0)
            .context("invalid expedition operator")?;
        ensure!(
            seen.insert(inst_id) && !busy.contains(&inst_id),
            "expedition operator is unavailable"
        );
        let operator = ctx
            .player
            .get(&["troop", "chars", &inst_id.to_string()])
            .context("expedition operator is not owned")?;
        ensure!(
            number(&operator["evolvePhase"]) >= need_elite,
            "expedition operator promotion is insufficient"
        );
        if professions > 0 {
            let char_id = operator["charId"]
                .as_str()
                .context("invalid expedition operator record")?;
            let char_data = ctx
                .package
                .record("character_table", "Characters", char_id)
                .context("missing expedition operator content")?;
            let profession = char_data.i64("Profession").unwrap_or_default();
            ensure!(
                professions & profession != 0,
                "expedition operator profession does not qualify"
            );
        }
    }
    let action_cost = number(&expedition["costAction"]);
    let duration = number(&expedition["duration"]);
    let stamina = ctx.data["basicConst"]["staminaItemId"]
        .as_str()
        .context("sandbox stamina item is missing")?;
    let stamina_cost = item_quantity(ctx, stamina, number(&expedition["costDrink"]));
    ensure!(
        duration > 0 && stamina_cost >= 0,
        "invalid sandbox expedition costs or duration"
    );
    spend_ap(ctx, sel.dungeon, action_cost)?;
    economy::change_item(ctx, stamina, -stamina_cost)?;
    array_mut(&mut ctx.save["mission"]["squad"]).push(json!({"id":id,"day":duration,"char":chars}));
    ctx.save[sel.dungeon]["event"]["node"][sel.node][sel.index]["scene"] =
        json!("scene_missionleave_enter");
    if number(&ctx.save["main"]["map"]["node"][sel.node]["type"]) == 10 {
        unlock_node(ctx, "main", sel.node)?;
    }
    Ok(json!({"finish":false}))
}

pub(super) fn advance(ctx: &mut Context<'_>, from_day: i64, assessment: bool) -> Result<Value> {
    advance_effects(ctx);
    let mut rewards: BTreeMap<String, i64> = BTreeMap::new();
    let mut returned = Vec::new();
    let mut remaining = Vec::new();
    let squads = std::mem::take(array_mut(&mut ctx.save["mission"]["squad"]));
    for mut squad in squads {
        let days = number(&squad["day"]);
        if days > 1 {
            squad["day"] = json!(days - 1);
            remaining.push(squad);
            continue;
        }
        if let Some(id) = squad["id"].as_str() {
            let quantities = award_ranges(ctx, &EFFECT_ITEMS["expeditions"][id]["reward"], id)?;
            for row in quantities {
                if let Some(item) = row["id"].as_str() {
                    let count = number(&row["count"]);
                    *rewards.entry(item.to_owned()).or_default() += count;
                    if id.contains("_m2_") {
                        let achievement = match item {
                            "sandbox_1_wood" => Some("achieve_3_18"),
                            "sandbox_1_stone" => Some("achieve_3_19"),
                            "sandbox_1_iron" => Some("achieve_3_20"),
                            _ => None,
                        };
                        if let Some(id) = achievement {
                            economy::add_achievement(ctx, id, count, 100);
                        }
                    }
                }
            }
            let random = if id.starts_with("mission_food_m1_") {
                Some(("FOOD", 2))
            } else if id.starts_with("mission_trap_m1_") {
                Some(("TACTICAL", 2))
            } else if id.starts_with("mission_trap_m2_") {
                Some(("BUILDING", 1))
            } else {
                None
            };
            if let Some((kind, copies)) = random {
                if let Some(item) = random_item(ctx, kind, id.ends_with("_2"), id) {
                    economy::change_item(ctx, &item, copies)?;
                    *rewards.entry(item).or_default() += copies;
                }
            }
        }
        returned.push(squad["char"].clone());
    }
    ctx.save["mission"]["squad"] = json!(remaining);

    if ctx.ordinary_mode() {
        for row in array_mut(&mut ctx.save["quest"]["pending"]) {
            if matches!(
                row["id"].as_str(),
                Some("cave_hp_recovery4" | "cave_hp_recovery5")
            ) {
                row["progress"][0][0] = json!(from_day);
            }
        }
        if assessment && ctx.topic == "sandbox_1" {
            refresh_events(ctx, from_day)?;
        }
        refresh_rift_offers(ctx)?;
    }
    if returned.is_empty() {
        return Ok(Value::Null);
    }
    let items: Vec<_> = rewards
        .into_iter()
        .map(|(id, count)| json!({"id":id,"count":count}))
        .collect();
    Ok(json!({"squad":returned,"reward":items}))
}

pub(super) fn refresh_rift_offers(ctx: &mut Context<'_>) -> Result<()> {
    if ctx.topic != "sandbox_1" || !ctx.ordinary_mode() {
        return Ok(());
    }
    // PRTS 沙洲遗闻/陌域的五处接取地点，节点映射取主地图的相同区域和关卡。
    const FIXED_LOCATIONS: &[&[&str]] = &[
        &["n0FB8", "n4121", "nAB04"],
        &["n71D1", "nF294"],
        &["n2D0A"],
        &["nCC82"],
        &["n7A2B"],
    ];
    let completed = ctx.save["riftInfo"]["fixFinish"].clone();
    let next = FIXED_LOCATIONS.iter().enumerate().find(|(i, _)| {
        let id = format!("fixed_dungeon_{}", i + 1);
        !list(&completed).iter().any(|row| row.as_str() == Some(&id))
    });
    if let Some(nodes) = ctx.save["main"]["npc"]["node"].as_object_mut() {
        for npcs in nodes.values_mut().filter_map(Value::as_array_mut) {
            npcs.retain(|npc| {
                let Some(index) = npc["id"]
                    .as_str()
                    .and_then(|id| id.strip_prefix("npc_rift_mscskt_"))
                else {
                    return true;
                };
                let rift = format!("fixed_dungeon_{index}");
                !list(&completed)
                    .iter()
                    .any(|done| done.as_str() == Some(&rift))
            });
        }
        nodes.retain(|_, entries| !list(entries).is_empty());
    }
    if let Some((index, locations)) = next {
        let available = locations
            .iter()
            .any(|node| number(&ctx.save["main"]["map"]["node"][*node]["state"]) > 0);
        if available {
            ctx.save["riftInfo"]["isUnlocked"] = json!(true);
            let npc = format!("npc_rift_mscskt_{}", index + 1);
            let quest = format!("rift_fixed_{}", index + 1);
            for node in *locations {
                if number(&ctx.save["main"]["map"]["node"][*node]["state"]) > 0 {
                    spawn_npc(ctx, node, &npc, 1, &quest)?;
                }
            }
        }
    } else {
        spawn_npc(ctx, "n918E", "npc_rift_mscskt", 2, "")?;
        spawn_npc(ctx, "n918E", "npc_rift_mailbox", 2, "")?;
    }
    if flag(&ctx.save["challenge"]["hasSettleDayDoc"]) {
        spawn_npc(ctx, "n918E", "npc_rift_xbamai", 2, "")?;
    }
    Ok(())
}

pub(super) fn spawn_npc(
    ctx: &mut Context<'_>,
    node: &str,
    id: &str,
    source: i64,
    quest: &str,
) -> Result<()> {
    let config = &ctx.data["npcData"][id];
    let badge = ctx.data["questData"][quest]["questLine"]
        .as_str()
        .map(|line| number(&ctx.data["questLineData"][line]["questLineBadgeType"]))
        .unwrap_or(0);
    let dialog = config["dialogIds"]
        .as_object()
        .context("sandbox NPC dialogue is missing")?;
    let dialog: serde_json::Map<_, _> = dialog.keys().map(|id| (id.clone(), json!({}))).collect();
    let map = &mut ctx.save["main"]["npc"]["node"];
    let next = map
        .as_object()
        .into_iter()
        .flatten()
        .flat_map(|(_, npcs)| list(npcs))
        .map(|npc| number(&npc["instId"]))
        .max()
        .unwrap_or_default()
        .saturating_add(1);
    let npcs = array_mut(&mut map[node]);
    if !npcs.iter().any(|npc| npc["id"].as_str() == Some(id)) {
        npcs.push(json!({"id":id,"instId":next,"type":i64::from(source == 2),"enable":true,"day":-1,"dialog":dialog,"badge":badge,"src":{"type":source,"id":quest}}));
    }
    Ok(())
}

fn refresh_events(ctx: &mut Context<'_>, from_day: i64) -> Result<()> {
    if let Some(nodes) = ctx.save["main"]["event"]["node"].as_object_mut() {
        for events in nodes.values_mut().filter_map(Value::as_array_mut) {
            events.retain(|event| number(&event["src"]["type"]) != 0);
        }
        nodes.retain(|_, events| !list(events).is_empty());
    }
    for row in list(&MAIN_LAYOUT["eventSpawns"]) {
        let node = text(row, "node")?;
        let event = text(row, "id")?;
        if number(&ctx.save["main"]["map"]["node"][node]["state"]) > 0 {
            spawn(
                &mut ctx.save["main"],
                ctx.data,
                node,
                event,
                row["src"].clone(),
                0,
            )?;
        }
    }
    if from_day >= 3 {
        for (node, event, quest) in [
            ("n0446", "mission_wood_m2", "mine_expedition_1a"),
            ("n9B77", "mission_stone_m2", "mine_expedition_2a"),
            ("n42D8", "mission_wood_stone_m2", "mine_expedition_3a"),
            ("nCF3F", "mission_iron_m2", "mine_expedition_4a"),
        ] {
            if number(&ctx.save["main"]["map"]["node"][node]["state"]) >= 2 {
                spawn(
                    &mut ctx.save["main"],
                    ctx.data,
                    node,
                    event,
                    json!({"type":1,"id":quest}),
                    0,
                )?;
            }
        }
    }
    Ok(())
}

/// V080 order_rift_fixed: header signal plus the executed AVG predicates.
/// Match the full path, not just a suffix or a client-supplied target id.
fn fixed_revisit_choice(choice: &Value, replacing: bool) -> Option<&'static str> {
    let (signal, predicates) = list(choice).split_first()?;
    let signal = signal.as_str().filter(|value| !value.is_empty())?;
    fn predicate<'a>(value: &'a Value, signal: &str) -> Option<&'a str> {
        value.as_str()?.strip_prefix(signal)?.strip_prefix('-')
    }
    let [first, rest @ ..] = predicates else {
        return None;
    };
    match (replacing, predicate(first, signal)?, rest) {
        (false, "1.1", [last]) => match predicate(last, signal)? {
            "2.1" => Some("fixed_dungeon_2"),
            "2.2" => Some("fixed_dungeon_3"),
            _ => None,
        },
        (false, "1.1", [next, last]) if predicate(next, signal) == Some("2.3") => match predicate(last, signal)? {
            "3.1" => Some("fixed_dungeon_4"),
            "3.2" => Some("fixed_dungeon_5"),
            _ => None,
        },
        (true, "1.2", [last]) => match predicate(last, signal)? {
            "4.1" => Some("fixed_dungeon_2"),
            "4.2" => Some("fixed_dungeon_3"),
            _ => None,
        },
        (true, "1.2", [next, last]) if predicate(next, signal) == Some("4.3") => match predicate(last, signal)? {
            "5.1" => Some("fixed_dungeon_4"),
            "5.2" => Some("fixed_dungeon_5"),
            _ => None,
        },
        _ => None,
    }
}

pub(super) fn battle_story(
    ctx: &mut Context<'_>,
    node_id: &str,
    npc_output: &Value,
) -> Result<Vec<Value>> {
    if flag(&ctx.save["status"]["isRift"]) || flag(&ctx.save["status"]["isChallenge"]) {
        return Ok(Vec::new());
    }
    let mut push = Vec::new();
    for interaction in list(npc_output) {
        let Some(id) = interaction["npcId"]
            .as_str()
            .filter(|_| flag(&interaction["isFinished"]))
        else {
            continue;
        };
        let node = &mut ctx.save["main"]["npc"]["node"][node_id];
        let Some(index) = list(node)
            .iter()
            .position(|row| row["id"].as_str() == Some(id) && flag(&row["enable"]))
        else {
            continue;
        };
        if id == "npc_rift_mscskt" {
            const FIXED_DOOR: &str = "n918E";
            if ctx.topic == "sandbox_1"
                && ctx.ordinary_mode()
                && node_id == FIXED_DOOR
                && interaction["dialogue"].as_i64() == Some(2)
                && ctx.data["npcData"][id]["dialogIds"]["2"] == "order_rift_fixed"
                && flag(&ctx.save["riftInfo"]["isUnlocked"])
                && [
                    "fixed_dungeon_1", "fixed_dungeon_2", "fixed_dungeon_3",
                    "fixed_dungeon_4", "fixed_dungeon_5",
                ].into_iter().all(|rift| {
                    list(&ctx.save["riftInfo"]["fixFinish"]).iter().any(|done| done.as_str() == Some(rift))
                })
            {
                let replacing = ctx.save["riftInfo"]["reservation"].is_object();
                if let Some(rift) = fixed_revisit_choice(&interaction["choice"], replacing) {
                    battle::reserve_rift(ctx, rift)?;
                }
            }
            continue;
        }
        let is_rift_npc = id.starts_with("npc_rift_mscskt_")
            || matches!(
                id,
                "npc_rift_mailbox" | "npc_rift_xbamai"
            );
        if is_rift_npc {
            let target = match id {
                "npc_rift_mailbox" => ctx.data["riftConst"]["randomDungeonId"]
                    .as_str()
                    .map(str::to_owned),
                "npc_rift_xbamai" => ctx.data["riftConst"]["huntDungeonId"]
                    .as_str()
                    .map(str::to_owned),
                _ => id
                    .strip_prefix("npc_rift_mscskt_")
                    .map(|index| format!("fixed_dungeon_{index}")),
            };
            if let Some(rift) = target {
                let accepted = list(&interaction["choice"])
                    .iter()
                    .filter_map(Value::as_str)
                    .any(|choice| choice.ends_with("-1.1"));
                if accepted {
                    battle::reserve_rift(ctx, &rift)?;
                }
            }
            continue;
        }
        if ctx.data["npcData"][id]["dialogIds"]["3"].is_string()
            && number(&interaction["dialogue"]) != 3
        {
            continue;
        }
        let source = list(node)[index]["src"]["id"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        if !story::can_finish_dialog(ctx, &source, node_id, interaction) {
            continue;
        }
        let node = &mut ctx.save["main"]["npc"]["node"][node_id];
        let npc = array_mut(node).remove(index);
        if list(node).is_empty() {
            if let Some(nodes) = ctx.save["main"]["npc"]["node"].as_object_mut() {
                nodes.remove(node_id);
            }
        }
        let Some(quest) = npc["src"]["id"].as_str().filter(|id| !id.is_empty()) else {
            continue;
        };
        complete_quest(ctx, quest);
        if quest == "mainline1_1" && ctx.topic == "sandbox_1" {
            for (node, npcs) in MAIN_LAYOUT["openingNpc"].as_object().into_iter().flatten() {
                ctx.save["main"]["npc"]["node"][node] = npcs.clone();
            }
            array_mut(&mut ctx.save["quest"]["pending"])
                .extend_from_slice(list(&MAIN_LAYOUT["openingQuest"]));
            spawn(
                &mut ctx.save["main"],
                ctx.data,
                node_id,
                "questevent_baselvl",
                json!({"type":1,"id":"beginning_event_2"}),
                2,
            )?;
            push.push(json!({"path":"sandboxV2QuestLineStart","payload":{"topicId":ctx.topic,"questLineId":"mainline1a"}}));
        } else if matches!(quest, "mainline1_2_a" | "mainline1_2_b") {
            for (instance, location, pending) in [
                ("npc_trademan_main1_2a", "nD54F", "mainline1_2_a"),
                ("npc_trademan_main1_2b", "nCA3B", "mainline1_2_b"),
            ] {
                complete_quest(ctx, pending);
                if let Some(npcs) = ctx.save["main"]["npc"]["node"][location].as_array_mut() {
                    npcs.retain(|entry| entry["id"].as_str() != Some(instance));
                }
            }
            begin_quest(ctx, "mainline1_3", 1);
            spawn_npc(ctx, "nED84", "npc_ttuye_main1_3", 1, "mainline1_3")?;
        } else if quest == "mainline1_3" {
            economy::change_item(ctx, "sandbox_1_craft_2", 1)?;
            begin_quest(ctx, "mainline1_4", 1);
            spawn_npc(ctx, "nA659", "npc_tfalco1_main1_4", 1, "mainline1_4")?;
        } else {
            story::dialog(ctx, quest, &mut push)?;
        }
    }
    Ok(push)
}

pub(super) fn begin_quest(ctx: &mut Context<'_>, id: &str, goal: i64) {
    let pending = array_mut(&mut ctx.save["quest"]["pending"]);
    if !pending.iter().any(|row| row["id"].as_str() == Some(id)) {
        pending.push(json!({"id":id,"state":0,"progress":[[0,goal]],"progIdx":-1}));
    }
}

pub(super) fn complete_quest(ctx: &mut Context<'_>, id: &str) {
    let quest_rows = array_mut(&mut ctx.save["quest"]["pending"]);
    if let Some(row) = quest_rows
        .iter_mut()
        .find(|row| row["id"].as_str() == Some(id))
    {
        let goal = number(&row["progress"][0][1]).max(1);
        row["state"] = json!(1);
        row["progIdx"] = json!(0);
        row["progress"][0] = json!([goal, goal]);
    }
    let Some(line) = ctx.data["questData"][id]["questLine"].as_str() else {
        return;
    };
    let all_done = ctx.data["questData"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, quest)| quest["questLine"].as_str() == Some(line))
        .all(|(id, _)| {
            quest_rows
                .iter()
                .any(|row| row["id"].as_str() == Some(id) && number(&row["state"]) > 0)
        });
    if all_done {
        let completed = array_mut(&mut ctx.save["quest"]["complete"]);
        if !completed.iter().any(|value| value.as_str() == Some(line)) {
            completed.push(json!(line));
            match line {
                "mainline1b" => economy::record_achievement(ctx, "achieve_1_1", 1, 1),
                "mainline2b" => economy::record_achievement(ctx, "achieve_1_2", 1, 1),
                "mainline3c" => economy::record_achievement(ctx, "achieve_1_3", 1, 1),
                _ => {}
            }
        }
    }
}

fn remove_event(ctx: &mut Context<'_>, sel: &Selection<'_>) {
    let nodes = &mut ctx.save[sel.dungeon]["event"]["node"];
    let rows = array_mut(&mut nodes[sel.node]);
    rows.remove(sel.index);
    if rows.is_empty() {
        if let Some(node_map) = nodes.as_object_mut() {
            node_map.remove(sel.node);
        }
    }
}

fn spend_ap(ctx: &mut Context<'_>, dungeon: &str, cost: i64) -> Result<()> {
    let balance = number(&ctx.save[dungeon]["game"]["ap"]);
    ensure!(
        cost >= 0 && balance >= cost,
        "sandbox decisions are exhausted"
    );
    ctx.save[dungeon]["game"]["ap"] = json!(balance - cost);
    record_ap(ctx, dungeon, cost);
    Ok(())
}

fn award_ranges(ctx: &mut Context<'_>, rows: &Value, seed: &str) -> Result<Vec<Value>> {
    let mut items = Vec::new();
    for row in list(rows) {
        let id = text(row, 0)?;
        let min = number(&row[1]);
        let max = number(&row[2]);
        ensure!(min >= 0 && max >= min, "invalid sandbox event item range");
        let count = min + roll(ctx, &format!("{seed}/{id}"), (max - min + 1) as u64) as i64;
        if count == 0 {
            continue;
        }
        let amount = item_quantity(ctx, id, count);
        economy::change_item(ctx, id, amount)?;
        items.push(json!({"id":id,"count":amount,"type":"SANDBOX_PERM"}));
    }
    Ok(items)
}

fn item_quantity(ctx: &Context<'_>, id: &str, count: i64) -> i64 {
    if ctx.items[id]["itemType"].as_str() == Some("STAMINAPOT") {
        count.saturating_mul(number(&ctx.data["basicConst"]["drinkCostOnce"]))
    } else {
        count
    }
}

fn choice_random_item(choice: &str) -> Option<(&'static str, bool)> {
    match choice {
        "choice_weapon_1_1" | "choice_weapon_2_2" => Some(("TACTICAL", false)),
        "choice_weapon_2_1" => Some(("TACTICAL", true)),
        "choice_restaurant_1_1" => Some(("FOOD", true)),
        "choice_restaurant_1_2" => Some(("FOOD", false)),
        "choice_trade_1_1" => Some(("BUILDING", true)),
        "choice_trade_1_2" => Some(("BUILDING", false)),
        _ => None,
    }
}

fn random_item(ctx: &Context<'_>, kind: &str, better: bool, seed: &str) -> Option<String> {
    let pool: Vec<_> = ctx
        .items
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(id, row)| {
            id.strip_prefix(ctx.topic)
                .is_some_and(|suffix| suffix.starts_with('_'))
                && row["itemType"].as_str() == Some(kind)
                && if better {
                    (3..=4).contains(&number(&row["itemRarity"]))
                } else {
                    (1..=2).contains(&number(&row["itemRarity"]))
                }
        })
        .map(|(id, _)| id)
        .collect();
    pool.get(roll(ctx, seed, pool.len() as u64) as usize)
        .map(|id| (*id).clone())
}

fn text<'a, I: serde_json::value::Index>(value: &'a Value, key: I) -> Result<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| anyhow!("missing sandbox event identifier"))
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

pub(super) fn array_mut(value: &mut Value) -> &mut Vec<Value> {
    if !value.is_array() {
        *value = json!([]);
    }
    value.as_array_mut().expect("sandbox list")
}
