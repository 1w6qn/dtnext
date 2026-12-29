use super::{battle, economy, events, flag, list, number, Context};
use anyhow::Result;
use dtnext_rules_core::prelude::*;

const MARKET: &str = "n918E";
const HOME: &str = "nB32E";
const FIRST_GATE: &str = "n8375";
const OASIS_GATE: &str = "n2AF0";
const VOLCANO_GATE: &str = "nE038";
const OASIS_TEMPLE: &str = "n80F5";
const CRAB_ISLAND: &str = "n3BA7";
const FIRE_RING: &str = "n8667";
const WITNESS_SITE: &str = "n663B";
const OASIS_DEBUFF: &str = "z_1_3_buff";
const LOGGING_SITE: &str = "nA659";
const RIVERBED: &str = "nA1AD";
const TIME_GUARD: &str = "n9FD9";
const CRYSTAL_BEASTS: &str = "n12CF";

// CN content keys and the nodes in the official main-map delta. Checkpoints
// follow PRTS 沙洲遗闻/剧情链 and the artifact state in the 1002 sync packet.
pub(super) fn initialize(ctx: &mut Context<'_>) -> Result<()> {
    if !enabled(ctx) {
        return Ok(());
    }
    if gate_visible(ctx, OASIS_GATE) && !finished(ctx, "mainline2_1") && !node_cleared(ctx, OASIS_GATE)
    {
        arm_event(ctx, OASIS_GATE, "questevent_gate2", "quest_gate2_event")?;
    }
    if gate_visible(ctx, VOLCANO_GATE)
        && !finished(ctx, "mainline3_2")
        && !node_cleared(ctx, VOLCANO_GATE)
    {
        arm_event(ctx, VOLCANO_GATE, "questevent_gate3", "quest_gate3_event")?;
    }
    Ok(())
}

pub(super) fn permits_node_clear(ctx: &Context<'_>, dungeon: &str, node: &str) -> bool {
    if dungeon != "main" || !enabled(ctx) || node_cleared(ctx, node) {
        return true;
    }
    let ready = match node {
        FIRST_GATE => finished(ctx, "quest_gate1_event"),
        OASIS_GATE => finished(ctx, "mainline2_1"),
        VOLCANO_GATE => finished(ctx, "mainline3_2"),
        CRYSTAL_BEASTS => return crystal_beasts_defeated(ctx),
        _ => return true,
    };
    ready && gate_destroyed(ctx, node)
}

pub(super) fn next_day(ctx: &mut Context<'_>) -> Result<()> {
    if !enabled(ctx) {
        return Ok(());
    }
    if finished(ctx, "sideline_miner_2") {
        events::spawn_npc(ctx, MARKET, "npc_market_tfalco", 2, "")?;
    }
    for node in [OASIS_TEMPLE, FIRE_RING, TIME_GUARD, CRYSTAL_BEASTS] {
        if node_cleared(ctx, node) {
            continue;
        }
        if let Some(stage) = ctx.save["main"]["stage"]["node"].get_mut(node) {
            for enemy in stage["cave"].as_array_mut().into_iter().flatten() {
                enemy["hpRatio"] = json!(10000);
                enemy["isDead"] = json!(0);
            }
            stage["actionKill"] = json!([]);
        }
    }
    Ok(())
}

pub(super) fn advance(ctx: &mut Context<'_>) -> Result<()> {
    if !enabled(ctx) {
        return Ok(());
    }
    initialize(ctx)?;
    arm_first_gate(ctx)?;
    arm_broken_millstone(ctx)
}

pub(in super::super) fn blocks_battle(ctx: &Context<'_>, dungeon: &str, node: &str) -> bool {
    if dungeon != "main" || !enabled(ctx) {
        return false;
    }
    if node == FIRST_GATE && !finished(ctx, "quest_gate1_event") && !node_cleared(ctx, FIRST_GATE) {
        return !ctx.save["main"]["enemy"]["enemyRush"].object_entries()
            .any(|(_, raid)| {
                raid["src"]["id"] == "quest_gate1_event" && raid["path"][0] == FIRST_GATE
            });
    }
    let blocked = match node {
        OASIS_GATE => !finished(ctx, "mainline2_1") && !node_cleared(ctx, OASIS_GATE),
        VOLCANO_GATE => !finished(ctx, "mainline3_2") && !node_cleared(ctx, VOLCANO_GATE),
        _ => false,
    };
    blocked
        || list(&ctx.save["main"]["event"]["node"][node])
            .iter()
            .any(|event| {
                matches!(
                    event["id"].as_str(),
                    Some("questevent_main1" | "questevent_main2" | "questevent_main3"
                        | "questevent_miner" | "questevent_xbele" | "questevent_clking")
                )
            })
}

pub(super) fn controls_choice(choice: &str) -> bool {
    matches!(
        choice,
        "choice_gate1_1"
            | "choice_gate1_2"
            | "choice_main1_1"
            | "choice_main2_1"
            | "choice_main3_1"
    )
}

pub(super) fn choice(ctx: &mut Context<'_>, choice: &str) -> Result<()> {
    if !enabled(ctx) {
        return Ok(());
    }
    if matches!(choice, "choice_gate1_1" | "choice_gate1_2") && active(ctx, "mainline1_5") {
        events::begin_quest(ctx, "quest_gate1_event", 1);
    }
    match choice {
        "choice_gate1_1" if active(ctx, "quest_gate1_event") => events::complete_quest(ctx, "quest_gate1_event"),
        "choice_gate1_2" if active(ctx, "quest_gate1_event") => {
            battle::spawn_story_raid(
                ctx,
                "balloon_group",
                "quest_gate1_event",
                FIRST_GATE,
                FIRST_GATE,
                0,
            )?;
        }
        "choice_main1_1" if active(ctx, "mainline1_5") => {
            remove_event(ctx, "questevent_main1");
            events::complete_quest(ctx, "mainline1_5");
            npc_step(ctx, "mainline1_6", MARKET, "npc_tzumama_main1_5")?;
        }
        "choice_main2_1" if active(ctx, "mainline2_3") => {
            remove_event(ctx, "questevent_main2");
            events::complete_quest(ctx, "mainline2_3");
            npc_step(ctx, "mainline2_4", "nBAFC", "npc_tegmaus_main2_3")?;
        }
        "choice_main3_1" if active(ctx, "mainline3_3") => {
            remove_event(ctx, "questevent_main3");
            events::complete_quest(ctx, "mainline3_3");
            npc_step(ctx, "mainline3_4", FIRE_RING, "npc_ttuye_main3_3")?;
        }
        "choice_miner_1" => npc_step(ctx, "sideline_miner_2", RIVERBED, "npc_tfalco1_miner_1")?,
        "choice_xbele_3" => npc_step(ctx, "sideline_xbele_2", "n4A25", "npc_tpasngr_xbele_1")?,
        "choice_clking_1" => npc_step(ctx, "sideline_clking_3", CRYSTAL_BEASTS, "npc_trsrhuntr_clking_2")?,
        _ => {}
    }
    Ok(())
}

pub(super) fn can_finish_dialog(
    ctx: &Context<'_>,
    quest: &str,
    node: &str,
    interaction: &Value,
) -> bool {
    if !enabled(ctx) || !(quest.starts_with("mainline") || quest.starts_with("sideline_")) {
        return true;
    }
    if quest == "mainline1_4" {
        return node == LOGGING_SITE && number(&interaction["dialogue"]) == 2;
    }
    if !active(ctx, quest) {
        return false;
    }
    match quest {
        "mainline1_3" | "sideline_miner_2" => node_cleared(ctx, node),
        "sideline_xbele_3" => cave_enemy_dead(ctx, TIME_GUARD, "enemy_7026_xbele"),
        "sideline_clking_3" => crystal_beasts_defeated(ctx),
        "mainline2_2" => boss_cleared(ctx, quest, OASIS_TEMPLE, "enemy_7022_gatgod"),
        "mainline3_4" => boss_cleared(ctx, quest, FIRE_RING, "enemy_7024_clking"),
        "mainline1_6" | "mainline2_6" | "mainline3_7" => list(&interaction["choice"])
            .iter()
            .filter_map(Value::as_str)
            .rfind(|choice| has_answer_suffix(choice))
            .is_some_and(|choice| choice.ends_with(".1")),
        _ => true,
    }
}

pub(super) fn dialog(ctx: &mut Context<'_>, quest: &str, push: &mut Vec<Value>) -> Result<()> {
    if !enabled(ctx) {
        return Ok(());
    }
    match quest {
        "mainline1_4" => {
            economy::change_item(ctx, "sandbox_1_craft_15", 1)?;
            start_line(ctx, push, "sideline_miner");
            arm_event(ctx, RIVERBED, "questevent_miner", "sideline_miner_1")?;
        }
        "mainline1_6" => raid_step(ctx, "mainline1_7", "kodo_group", "n3740", HOME, 4)?,
        "mainline2_1" => {
            economy::change_item(ctx, "sandbox_1_craft_3", 1)?;
            lift_gate(ctx, "questevent_gate2", "quest_gate2_event");
            npc_step(ctx, "mainline2_2", OASIS_TEMPLE, "npc_ttuye_main2_2")?;
        }
        "mainline2_2" => {
            economy::change_item(ctx, "sandbox_1_craft_5", 1)?;
            start_line(ctx, push, "mainline2b");
            set_oasis_debuff(ctx, true);
            arm_event(ctx, "n6AB0", "questevent_main2", "mainline2_3")?;
            start_line(ctx, push, "sideline_xbele");
            arm_event(ctx, "n6B1D", "questevent_xbele", "sideline_xbele_1")?;
        }
        "mainline2_4" => {
            events::begin_quest(ctx, "mainline2_5", 1);
            if treasure_destroyed(ctx, CRAB_ISLAND) {
                finish_crab_island(ctx)?;
            }
        }
        "mainline2_6" => raid_step(ctx, "mainline2_7", "pilot_group", "nD7CE", HOME, 4)?,
        "mainline3_1" => npc_step(ctx, "mainline3_2", MARKET, "npc_trademan_main3_2")?,
        "mainline3_2" => {
            economy::change_item(ctx, "sandbox_1_craft_4", 1)?;
            lift_gate(ctx, "questevent_gate3", "quest_gate3_event");
            arm_event(ctx, FIRE_RING, "questevent_main3", "mainline3_3")?;
        }
        "mainline3_4" => {
            start_line(ctx, push, "mainline3b");
            npc_step(ctx, "mainline3_5", WITNESS_SITE, "npc_tegmaus_main3_4")?;
            start_line(ctx, push, "sideline_clking");
            npc_step(ctx, "sideline_clking_1", "n4CDF", "npc_trsrhuntr_clking_1")?;
        }
        "mainline3_5" => raid_step(ctx, "mainline3_6", "event_3", "n3E46", WITNESS_SITE, 3)?,
        "mainline3_7" => raid_step(ctx, "mainline3_8", "ghking_group", "n20CB", HOME, 4)?,
        "sideline_miner_2" => {
            economy::change_item(ctx, "sandbox_1_craft_13", 1)?;
        }
        "sideline_xbele_2" => npc_step(ctx, "sideline_xbele_3", TIME_GUARD, "npc_tpasngr_xbele_2")?,
        "sideline_xbele_3" => {
            economy::change_item(ctx, "sandbox_1_craft_6", 1)?;
        }
        "sideline_clking_1" => arm_event(ctx, CRYSTAL_BEASTS, "questevent_clking", "sideline_clking_2")?,
        "sideline_clking_3" => {
            economy::change_item(ctx, "sandbox_1_craft_9", 1)?;
        }
        _ => {}
    }
    Ok(())
}

pub(in super::super) fn battle_clear(
    ctx: &mut Context<'_>,
    node: &str,
    stage_cleared: bool,
    bosses: &[String],
    cleared_raids: &[String],
) -> Result<Vec<Value>> {
    let mut push = Vec::new();
    if !enabled(ctx) {
        return Ok(push);
    }
    if node == LOGGING_SITE && stage_cleared && active(ctx, "mainline1_4") {
        events::complete_quest(ctx, "mainline1_4");
        open_salt_path(ctx, &mut push)?;
    }
    for (location, id, boss) in [
        (OASIS_TEMPLE, "mainline2_2", "enemy_7022_gatgod"),
        (FIRE_RING, "mainline3_4", "enemy_7024_clking"),
    ] {
        if node == location && active(ctx, id) && bosses.iter().any(|entry| entry == boss) {
            ctx.private["world"]["story"]["bosses"][id] = json!(true);
        }
    }
    if node == CRAB_ISLAND && active(ctx, "mainline2_5") && treasure_destroyed(ctx, node) {
        finish_crab_island(ctx)?;
    }
    for source in cleared_raids {
        if !active(ctx, source) {
            continue;
        }
        match source.as_str() {
            "quest_gate1_event" => {
                finish_first_gate_event(ctx)?;
                if gate_destroyed(ctx, FIRST_GATE) {
                    super::complete_node(ctx, "main", FIRST_GATE, true)?;
                }
            }
            "mainline1_7" => {
                events::complete_quest(ctx, source);
                start_line(ctx, &mut push, "mainline2a");
                npc_step(ctx, "mainline2_1", MARKET, "npc_ttuye_main2_1")?;
            }
            "mainline2_7" => {
                events::complete_quest(ctx, source);
                start_line(ctx, &mut push, "mainline3a");
                npc_step(ctx, "mainline3_1", "nBAFC", "npc_tegmaus_main3_1")?;
            }
            "mainline3_6" => {
                events::complete_quest(ctx, source);
                start_line(ctx, &mut push, "mainline3c");
                npc_step(ctx, "mainline3_7", MARKET, "npc_tzumama_main3_5")?;
            }
            "mainline3_8" => {
                events::complete_quest(ctx, source);
            }
            _ => {}
        }
    }
    advance(ctx)?;
    Ok(push)
}

fn open_salt_path(ctx: &mut Context<'_>, push: &mut Vec<Value>) -> Result<()> {
    start_line(ctx, push, "mainline1b");
    events::begin_quest(ctx, "mainline1_5", 30);
    arm_first_gate(ctx)?;
    arm_broken_millstone(ctx)
}

fn arm_first_gate(ctx: &mut Context<'_>) -> Result<()> {
    let assault = ctx.save["main"]["enemy"]["enemyRush"].object_entries()
        .any(|(_, raid)| raid["src"]["id"] == "quest_gate1_event");
    if active(ctx, "mainline1_5")
        && !finished(ctx, "quest_gate1_event")
        && !node_cleared(ctx, FIRST_GATE)
        && !assault
    {
        arm_event(ctx, FIRST_GATE, "questevent_gate1", "quest_gate1_event")?;
    }
    Ok(())
}

fn arm_broken_millstone(ctx: &mut Context<'_>) -> Result<()> {
    if !active(ctx, "mainline1_5") {
        return Ok(());
    }
    let day = number(&ctx.save["main"]["game"]["day"]).min(30);
    if let Some(row) = ctx.save["quest"]["pending"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .find(|row| row["id"] == "mainline1_5")
    {
        row["progress"] = json!([[day, 30]]);
        row["progIdx"] = json!(0);
    }
    if day == 30 && flag(&ctx.save["main"]["map"]["zone"]["z_1_2"]["state"]) {
        // Encounter sites in the Salt Wastes share this story encounter.
        for node in ["n6C8E", "nC69C", "nDEF4", "nE095", "nF0F5"] {
            if ctx.save["main"]["map"]["node"][node].is_object() {
                arm_event(ctx, node, "questevent_main1", "mainline1_5")?;
            }
        }
    }
    Ok(())
}

fn finish_first_gate_event(ctx: &mut Context<'_>) -> Result<()> {
    if active(ctx, "quest_gate1_event") {
        lift_gate(ctx, "questevent_gate1", "quest_gate1_event");
    }
    Ok(())
}

fn lift_gate(ctx: &mut Context<'_>, event: &str, quest: &str) {
    events::begin_quest(ctx, quest, 1);
    events::complete_quest(ctx, quest);
    remove_event(ctx, event);
}

fn finish_crab_island(ctx: &mut Context<'_>) -> Result<()> {
    for item in ["sandbox_1_craft_16", "sandbox_1_craft_12"] {
        if economy::item_count(ctx, item)? == 0 {
            economy::change_item(ctx, item, 1)?;
        }
    }
    set_oasis_debuff(ctx, false);
    events::complete_quest(ctx, "mainline2_5");
    npc_step(ctx, "mainline2_6", MARKET, "npc_tzumama_main2_4")
}

fn set_oasis_debuff(ctx: &mut Context<'_>, enable: bool) {
    let nodes: Vec<String> = ctx.save["main"]["map"]["node"].object_entries()
        .filter(|(_, node)| node["zone"] == "z_1_3")
        .map(|(id, _)| id.clone())
        .collect();
    for id in nodes {
        let runes = events::array_mut(&mut ctx.save["buff"]["rune"]["node"][id]);
        runes.retain(|rune| rune != OASIS_DEBUFF);
        if enable {
            runes.push(json!(OASIS_DEBUFF));
        }
    }
}

fn boss_cleared(ctx: &Context<'_>, quest: &str, node: &str, boss: &str) -> bool {
    flag(&ctx.private["world"]["story"]["bosses"][quest]) || cave_enemy_dead(ctx, node, boss)
}

fn cave_enemy_dead(ctx: &Context<'_>, node: &str, boss: &str) -> bool {
    list(&ctx.save["main"]["stage"]["node"][node]["cave"])
        .iter()
        .any(|enemy| enemy["key"] == boss && flag(&enemy["isDead"]))
}

fn crystal_beasts_defeated(ctx: &Context<'_>) -> bool {
    ["enemy_7027_xbbtl", "enemy_7028_xbscp"].into_iter()
        .all(|boss| cave_enemy_dead(ctx, CRYSTAL_BEASTS, boss))
}

fn treasure_destroyed(ctx: &Context<'_>, node: &str) -> bool {
    node == CRAB_ISLAND
        && ["trap", "collect"]
            .iter()
            .flat_map(|key| list(&ctx.save["main"]["stage"]["node"][node][*key]))
            .any(|entity| {
                entity["key"] == "trap_481_gtreasureb"
                    && entity["pos"] == json!([8, 9])
                    && flag(&entity["isDead"])
            })
}

fn raid_step(
    ctx: &mut Context<'_>,
    quest: &str,
    group: &str,
    start: &str,
    target: &str,
    days: i64,
) -> Result<()> {
    if !finished(ctx, quest) {
        events::begin_quest(ctx, quest, 1);
        battle::spawn_story_raid(ctx, group, quest, start, target, days)?;
    }
    Ok(())
}

fn npc_step(ctx: &mut Context<'_>, quest: &str, node: &str, npc: &str) -> Result<()> {
    if !finished(ctx, quest) {
        events::begin_quest(ctx, quest, 1);
        events::spawn_npc(ctx, node, npc, 1, quest)?;
    }
    Ok(())
}

fn arm_event(ctx: &mut Context<'_>, node: &str, event: &str, quest: &str) -> Result<()> {
    if !finished(ctx, quest) {
        events::begin_quest(ctx, quest, if quest == "mainline1_5" { 30 } else { 1 });
        let badge = events::quest_badge(ctx, quest)?;
        events::spawn(
            &mut ctx.save["main"],
            ctx.data,
            node,
            event,
            json!({"type":1,"id":quest}),
            badge,
        )?;
    }
    Ok(())
}

fn remove_event(ctx: &mut Context<'_>, id: &str) {
    if let Some(nodes) = ctx.save["main"]["event"]["node"].as_object_mut() {
        nodes.retain(|_, rows| {
            rows.as_array_mut().is_some_and(|rows| {
                rows.retain(|event| event["id"] != id);
                !rows.is_empty()
            })
        });
    }
}

fn start_line(ctx: &Context<'_>, push: &mut Vec<Value>, line: &str) {
    if ctx.data["questLineData"][line].is_object()
        && !list(&ctx.save["quest"]["complete"])
            .iter()
            .any(|item| item == line)
    {
        push.push(json!({"path":"sandboxV2QuestLineStart","payload":{"topicId":ctx.topic,"questLineId":line}}));
    }
}

pub(super) fn unlock_archive(ctx: &mut Context<'_>, story: &str) {
    if ctx.data["archiveQuestData"][story].is_object() {
        let archive = events::array_mut(&mut ctx.save["collect"]["complete"]["quest"]);
        if !archive.iter().any(|entry| entry == story) {
            archive.push(json!(story));
        }
    }
}

fn active(ctx: &Context<'_>, id: &str) -> bool {
    !finished(ctx, id)
        && list(&ctx.save["quest"]["pending"])
            .iter()
            .any(|row| row["id"] == id && number(&row["state"]) == 0)
}

fn finished(ctx: &Context<'_>, id: &str) -> bool {
    let line = ctx.data["questData"][id]["questLine"].as_str();
    line.is_some_and(|line| {
        list(&ctx.save["quest"]["complete"])
            .iter()
            .any(|item| item == line)
    }) || list(&ctx.save["quest"]["pending"])
        .iter()
        .any(|row| row["id"] == id && number(&row["state"]) > 0)
}

fn node_cleared(ctx: &Context<'_>, node: &str) -> bool {
    number(&ctx.save["main"]["map"]["node"][node]["state"]) == 2
}

fn gate_visible(ctx: &Context<'_>, node: &str) -> bool {
    number(&ctx.save["main"]["map"]["node"][node]["state"]) > 0
}

fn gate_destroyed(ctx: &Context<'_>, node: &str) -> bool {
    let door = &ctx.data["gameConst"]["doorTrapId"];
    list(&ctx.save["main"]["stage"]["node"][node]["gate"])
        .iter()
        .any(|entity| &entity["key"] == door && flag(&entity["isDead"]))
}

fn enabled(ctx: &Context<'_>) -> bool {
    ctx.topic == "sandbox_1" && ctx.ordinary_main(ctx.active_dungeon())
}

fn has_answer_suffix(choice: &str) -> bool {
    choice.rsplit_once('.').is_some_and(|(_, index)| {
        !index.is_empty() && index.bytes().all(|byte| byte.is_ascii_digit())
    })
}
