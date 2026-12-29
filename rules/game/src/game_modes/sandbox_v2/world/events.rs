use crate::game_modes::sandbox::ConfigValue;
use super::{
    ensure_active, flag, list, number, record_ap, rift_dialogue, roll, story, unlock_node, Context,
};
pub(super) use crate::sandbox_v2::array_mut;
use crate::sandbox_v2::battle;
use crate::sandbox_v2::economy;
use anyhow::{anyhow, ensure, Context as _, Result};
use dtnext_rules_core::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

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
    let next_inst = game["event"]["node"].object_entries()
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

pub(in super::super) fn choose(ctx: &mut Context<'_>, req: &Value) -> Result<Value> {
    let sel = selection(ctx, req)?;
    let choice = &ctx.data["eventChoiceData"][sel.choice];
    let kind = ctx.package.enum_text("enum__Torappu_SandboxV2EventChoiceType", &choice["type"]);
    ensure!(
        matches!(kind, Some("NEXT" | "LEAVE")),
        "sandbox choice requires an expedition"
    );
    let advances = kind == Some("NEXT");
    let action_cost = choice.config_count("costAction")?;
    let effects = choice_items(ctx, sel.choice, kind == Some("LEAVE"))
        .context("原始资源包未明确给出本选项的物资交换规则")?;
    let mut costs = BTreeMap::new();
    for row in effects.costs {
        let count = item_quantity(ctx, &row.id, row.min)?;
        let total = costs.entry(row.id).or_insert(0i64);
        *total = total.checked_add(count).context("sandbox event cost overflow")?;
    }
    if number(&ctx.save[sel.dungeon]["game"]["ap"]) < action_cost {
        return Ok(json!({"success":false,"items":[],"finish":false}));
    }
    for (id, count) in &costs {
        if economy::item_count(ctx, id)? < *count {
            return Ok(json!({"success":false,"items":[],"finish":false}));
        }
    }
    let items = award_ranges(ctx, &effects.rewards, sel.choice)?;
    for (id, count) in costs {
        economy::change_item(ctx, &id, -count)?;
    }
    spend_ap(ctx, sel.dungeon, action_cost)?;

    let next_scene = sel
        .choice
        .strip_prefix("choice_")
        .map(|id| format!("scene_{id}"))
        .filter(|id| ctx.data["eventSceneData"][id].is_object());
    let finish = next_scene.is_none();
    let completed_choice = advances
        && !sel.choice.contains("_leave")
        && next_scene.as_ref().is_none_or(|scene| {
            list(&ctx.data["eventSceneData"][scene]["choiceIds"])
                .iter()
                .filter_map(Value::as_str)
                .all(|choice| choice.contains("_leave"))
        });
    if let Some(scene) = next_scene {
        ctx.save[sel.dungeon]["event"]["node"][sel.node][sel.index]["scene"] = json!(scene);
    } else if !sel.choice.ends_with("_leave") {
        remove_event(ctx, &sel);
    }
    if completed_choice && ctx.ordinary_mode() {
        let event = &ctx.data["eventData"][sel.instance["id"].str_or_empty()];
        if ctx.package.enum_text("enum__Torappu_SandboxV2EventType", &event["type"]) == Some("EVENT") {
            if event["iconId"] == "mystery" {
                economy::record_achievement(ctx, "achieve_1_8", 1, 1);
            }
            economy::add_achievement(ctx, "achieve_3_14", 1, 20);
        }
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
        if ctx.node_type(&ctx.save["main"]["map"]["node"][sel.node]) == Some("ENCOUNTER") {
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

pub(in super::super) fn start_mission(ctx: &mut Context<'_>, req: &Value) -> Result<Value> {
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
    let field = |key: &str| expedition[key].as_i64().with_context(|| format!("派遣配置 {id}.{key} 无效"));
    expedition_items(ctx, expedition)
        .context("原始资源包未明确给出本次派遣的物资奖励")?;
    let chars = req["charList"]
        .as_array()
        .context("missing expedition operators")?;
    ensure!(
        !chars.is_empty() && chars.len() as i64 == field("charCnt")?,
        "invalid expedition operator count"
    );
    let need_elite = field("minEliteRank")?;
    let professions = field("profession")?;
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
                .character(char_id)
                .context("missing expedition operator content")?;
            let profession = char_data.enum_value("Profession").context("派遣干员职业无效")?;
            ensure!(
                professions & profession != 0,
                "expedition operator profession does not qualify"
            );
        }
    }
    let action_cost = field("costAction")?;
    let duration = field("duration")?;
    let stamina = ctx.data["basicConst"]["staminaItemId"]
        .as_str()
        .context("sandbox stamina item is missing")?;
    let stamina_cost = item_quantity(ctx, stamina, field("costDrink")?)?;
    ensure!(
        duration > 0 && stamina_cost >= 0,
        "invalid sandbox expedition costs or duration"
    );
    spend_ap(ctx, sel.dungeon, action_cost)?;
    economy::change_item(ctx, stamina, -stamina_cost)?;
    array_mut(&mut ctx.save["mission"]["squad"]).push(json!({"id":id,"day":duration,"char":chars}));
    ctx.save[sel.dungeon]["event"]["node"][sel.node][sel.index]["scene"] =
        json!("scene_missionleave_enter");
    if ctx.node_type(&ctx.save["main"]["map"]["node"][sel.node]) == Some("EXPEDITION") {
        unlock_node(ctx, "main", sel.node)?;
    }
    Ok(json!({"finish":false}))
}

pub(super) fn advance(ctx: &mut Context<'_>, from_day: i64, assessment: bool) -> Result<Value> {
    advance_effects(ctx);
    let mission = settle_expeditions(ctx, false)?;
    if ctx.ordinary_mode() {
        story::next_day(ctx)?;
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
    Ok(mission)
}

pub(in crate::game_modes::sandbox_v2) fn settle_expeditions(ctx: &mut Context<'_>, recall: bool) -> Result<Value> {
    let mut rewards: BTreeMap<String, i64> = BTreeMap::new();
    let mut returned = Vec::new();
    let mut remaining = Vec::new();
    let squads = std::mem::take(array_mut(&mut ctx.save["mission"]["squad"]));
    for mut squad in squads {
        let days = number(&squad["day"]);
        if !recall && days > 1 {
            squad["day"] = json!(days - 1);
            remaining.push(squad);
            continue;
        }
        if let Some(id) = squad["id"].as_str() {
            // Do not finish historical orders that can no longer be settled from the loaded package.
            let Some(items) = expedition_items(ctx, &ctx.data["expeditionData"][id]) else {
                ensure!(!recall, "缺少险途召回远征队 {id} 的带回物资配置");
                remaining.push(squad);
                continue;
            };
            let quantities = award_ranges(ctx, &items, id)?;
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
        }
        returned.push(squad["char"].clone());
    }
    ctx.save["mission"]["squad"] = json!(remaining);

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
    } else if let Some(market) = rift_dialogue::market(ctx).map(str::to_owned) {
        if rift_dialogue::fixed_cleared(ctx) {
            spawn_npc(ctx, &market, "npc_rift_mailbox", 2, "")?;
        }
    }
    if flag(&ctx.save["challenge"]["hasSettleDayDoc"]) {
        if let Some(market) = rift_dialogue::market(ctx).map(str::to_owned) {
            spawn_npc(ctx, &market, "npc_rift_xbamai", 2, "")?;
        }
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
    let badge = quest_badge(ctx, quest)?;
    let dialog = config["dialogIds"]
        .as_object()
        .context("sandbox NPC dialogue is missing")?;
    let dialog: serde_json::Map<_, _> = dialog.keys().map(|id| (id.clone(), json!({}))).collect();
    let map = &mut ctx.save["main"]["npc"]["node"];
    let next = map.object_entries()
        .flat_map(|(_, npcs)| list(npcs))
        .map(|npc| number(&npc["instId"]))
        .max()
        .unwrap_or_default()
        .saturating_add(1);
    let npcs = array_mut(&mut map[node]);
    if !npcs.iter().any(|npc| npc["id"].as_str() == Some(id)) {
        let day = if id == "npc_market_tfalco" { 1 } else { -1 };
        npcs.push(json!({"id":id,"instId":next,"type":i64::from(source == 2),"enable":true,"day":day,"dialog":dialog,"badge":badge,"src":{"type":source,"id":quest}}));
    }
    Ok(())
}

pub(super) fn quest_badge(ctx: &Context<'_>, quest: &str) -> Result<i64> {
    if quest.is_empty() {
        return Ok(0);
    }
    let line = text(&ctx.data["questData"][quest], "questLine")?;
    ctx.data["questLineData"][line].config_i64("questLineBadgeType")
}

fn refresh_events(ctx: &mut Context<'_>, from_day: i64) -> Result<()> {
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

pub(in super::super) fn battle_story(
    ctx: &mut Context<'_>,
    node_id: &str,
    npc_output: &Value,
) -> Result<Vec<Value>> {
    if flag(&ctx.save["status"]["isRift"]) || flag(&ctx.save["status"]["isChallenge"]) {
        return Ok(Vec::new());
    }
    let mut push = Vec::new();
    let interactions = list(npc_output);
    for interaction in interactions {
        let Some(id) = interaction["npcId"]
            .as_str()
            .filter(|_| flag(&interaction["isFinished"]))
        else {
            continue;
        };
        let node = &ctx.save["main"]["npc"]["node"][node_id];
        let Some(index) = list(node)
            .iter()
            .position(|row| row["id"].as_str() == Some(id) && flag(&row["enable"]))
        else {
            continue;
        };
        let requires_avg = ctx.data["npcData"][id]["dialogIds"].object_entries()
            .filter_map(|(_, binding)| binding.as_str())
            .filter_map(|binding| ctx.data["dialogData"][binding]["avgId"].as_str())
            .any(|path| path.rsplit('/').next() == Some("order_rift_fixed"));
        if requires_avg {
            // Native tables only reference this AVG; the script itself is absent.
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
        let source = list(node)[index]["src"]["id"].str_or_empty()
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
        let quest = some_or!(npc["src"]["id"].as_str().filter(|id| !id.is_empty()), continue);
        if quest != "mainline1_4" {
            complete_quest(ctx, quest);
        }
        if quest == "mainline1_1" && ctx.topic == "sandbox_1" {
            complete_quest(ctx, "beginning_event_1");
            complete_quest(ctx, "trig_guide_game_start");
            economy::change_item(ctx, "sandbox_1_craft_1", 1)?;
            for (node, npcs) in super::MAIN_LAYOUT["openingNpc"].object_entries() {
                ctx.save["main"]["npc"]["node"][node] = npcs.clone();
            }
            array_mut(&mut ctx.save["quest"]["pending"])
                .extend_from_slice(list(&super::MAIN_LAYOUT["openingQuest"]));
            spawn(
                &mut ctx.save["main"], ctx.data, node_id, "questevent_baselvl",
                json!({"type":1,"id":"beginning_event_2"}), 2,
            )?;
            push.push(json!({"path":"sandboxV2QuestLineStart","payload":{"topicId":ctx.topic,"questLineId":"mainline1a"}}));
        } else if matches!(quest, "mainline1_2_a" | "mainline1_2_b") {
            complete_quest(ctx, "sideline_trademanmet1");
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
    let line = some_or!(ctx.data["questData"][id]["questLine"].as_str(), return);
    let all_done = ctx.data["questData"].object_entries()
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
            let (archive, achievement) = match line {
                "mainline1b" => ("story_1", "achieve_1_1"),
                "mainline2b" => ("story_2", "achieve_1_2"),
                "mainline3c" => ("story_3", "achieve_1_3"),
                "sideline_miner" => ("story_4", "achieve_1_4"),
                "sideline_xbele" => ("story_5", "achieve_1_5"),
                "sideline_clking" => ("story_6", "achieve_1_6"),
                "sideline_cook" => ("story_7", "achieve_1_7"),
                _ => return,
            };
            story::unlock_archive(ctx, archive);
            economy::record_achievement(ctx, achievement, 1, 1);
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

#[derive(Debug, PartialEq, Eq)]
struct ItemRange {
    id: String,
    min: i64,
    max: i64,
}

#[derive(Default)]
struct ItemEffects {
    costs: Vec<ItemRange>,
    rewards: Vec<ItemRange>,
}

// Only exact, authored amounts and unambiguous item names are accepted. In
// particular a label like "高级食物" establishes neither a pool nor its odds.
fn plain_description(mut text: &str) -> Option<String> {
    let mut result = String::new();
    while let Some((prefix, markup)) = text.split_once('<') {
        result.push_str(prefix);
        let (tag, tail) = markup.split_once('>')?;
        if tag != "/color" {
            let rgb = tag.strip_prefix("color=#")?;
            if !matches!(rgb.len(), 6 | 8) || !rgb.bytes().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
        }
        text = tail;
    }
    result.push_str(text);
    Some(result)
}

fn take_count(text: &str) -> Option<(i64, &str)> {
    let len = text.bytes().take_while(u8::is_ascii_digit).count();
    let value: i64 = text.get(..len)?.parse().ok()?;
    (value <= i64::from(i32::MAX)).then_some((value, &text[len..]))
}

fn item_ranges(items: &Value, topic: &str, text: &str, cost: bool) -> Option<Vec<ItemRange>> {
    text.split(['与', '、', '和']).map(|part| {
        let (min, tail) = take_count(part.trim())?;
        let (max, mut name) = match tail.strip_prefix('-') {
            Some(remaining) => take_count(remaining)?,
            None => (min, tail),
        };
        name = name.trim();
        if max < min || max == 0 || (cost && min != max) {
            return None;
        }
        let find = |name: &str| -> Option<&str> {
            let mut matches = items.object_entries().filter(|(id, row)| {
                row["itemName"].as_str() == Some(name)
                    && id.strip_prefix(topic).is_some_and(|tail| tail.starts_with('_'))
            });
            let (key, _) = matches.next()?;
            matches.next().is_none().then_some(key.as_str())
        };
        let bare_name = name.strip_prefix(['份', '瓶', '个', '件']).unwrap_or(name);
        let id = match (find(name), find(bare_name)) {
            (Some(a), Some(b)) if a != b => return None,
            (Some(id), _) | (_, Some(id)) => id,
            (None, None) => return None,
        };
        Some(ItemRange { id: id.to_owned(), min, max })
    }).collect()
}

fn choice_items(ctx: &Context<'_>, choice: &str, leave: bool) -> Option<ItemEffects> {
    let mut effects = ItemEffects::default();
    // 离开选项含叙事文本，已领取物资后的确认键也可能标记为 NEXT。
    if leave || choice.contains("_leave_") {
        return Some(effects);
    }
    let desc = plain_description(ctx.data["eventChoiceData"][choice]["desc"].str_or_empty())?;
    let desc = desc.trim().trim_end_matches('。');
    // 天气与祈愿等选项把物资消耗、地图效果写在同一段，后者由 choose 结算。
    let desc = match choice {
        "choice_weather_1_1" | "choice_pray_1_1" | "choice_pray_2_1" | "choice_scan_1_1" => {
            desc.split_once('，')?.0
        }
        "choice_baselvl_1" | "choice_gate1_2" | "choice_main1_1" | "choice_main2_1" | "choice_main3_1"
        | "choice_miner_1" | "choice_xbele_1" | "choice_xbele_2" | "choice_xbele_3" | "choice_clking_1"
        | "choice_missionleave_1"
        | "choice_forest_1_1" | "choice_forest_1_5" | "choice_forest_2_1" | "choice_forest_3_1"
        | "choice_bug_1_1" | "choice_bug_2_1" | "choice_bug_2_2"
        | "choice_pig_1_1" | "choice_pig_1_2"
        | "choice_wounded_1_1" | "choice_wounded_2_1" | "choice_tribe_1_1" | "choice_tribe_1_2" => {
            return Some(effects);
        }
        _ => desc,
    };
    for part in desc.split(['，', ',']) {
        let sentence = part.trim()
            .strip_prefix("我们会").or_else(|| part.trim().strip_prefix("我们将"))
            .unwrap_or(part.trim());
        if let Some(cost) = sentence.strip_prefix("支付")
            .or_else(|| sentence.strip_prefix("消耗"))
            .or_else(|| sentence.strip_prefix("送出"))
            .or_else(|| sentence.strip_prefix("出售"))
        {
            effects.costs.extend(item_ranges(ctx.items, ctx.topic, cost, true)?);
        } else if let Some(reward) = sentence.strip_prefix("获得").or_else(|| sentence.strip_prefix("获取")) {
            effects.rewards.extend(item_ranges(ctx.items, ctx.topic, reward, false)?);
        } else {
            return None;
        }
    }
    Some(effects)
}

fn expedition_items(ctx: &Context<'_>, row: &Value) -> Option<Vec<ItemRange>> {
    let desc = plain_description(row["desc"].as_str()?)?;
    let (_, reward) = desc.rsplit_once("，获得")?;
    item_ranges(ctx.items, ctx.topic, reward.trim().trim_end_matches('。'), false)
}

fn award_ranges(ctx: &mut Context<'_>, rows: &[ItemRange], seed: &str) -> Result<Vec<Value>> {
    let mut items = Vec::new();
    for ItemRange { id, min, max } in rows {
        let count = min + roll(ctx, &format!("{seed}/{id}"), (max - min + 1) as u64) as i64;
        if count > 0 {
            let amount = item_quantity(ctx, id, count)?;
            economy::change_item(ctx, id, amount)?;
            items.push(json!({"id":id,"count":amount,"type":"SANDBOX_PERM"}));
        }
    }
    Ok(items)
}

fn item_quantity(ctx: &Context<'_>, id: &str, count: i64) -> Result<i64> {
    if ctx.items[id]["itemType"].as_str() == Some("STAMINAPOT") {
        let unit = ctx.data["basicConst"].config_positive("drinkCostOnce")?;
        return count.checked_mul(unit).context("生息演算体力兑换数量溢出");
    }
    Ok(count)
}

fn text<'a, I: serde_json::value::Index>(value: &'a Value, key: I) -> Result<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| anyhow!("missing sandbox event identifier"))
}
