use super::{battle, economy, Action, Context};
use anyhow::{anyhow, ensure, Context as _, Result};
use serde_json::{json, Map, Value};
use std::sync::LazyLock;

mod events;
mod report;
mod story;

const INACTIVE: i64 = 0;
const ACTIVE: i64 = 1;
const SETTLE_DATE: i64 = 2;
const READING_ARCHIVE: i64 = 3;
const DEFAULT_AP: i64 = 2;
const ARCHIVE_COOLDOWN: i64 = 30;

// CN createGame response 1125 (2024-05-02), first NPC finish 1129, and the
// unstarted 2024-12-15 sync supply wire-format defaults missing from mapData.
// The static map contains client node metadata, while battles load level assets.
static MAIN_LAYOUT: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("world/main_layout.json")).expect("sandbox V2 main layout")
});

pub(super) fn apply(ctx: &mut Context<'_>, action: Action, req: &Value) -> Result<Value> {
    match action {
        Action::CreateGame => create(ctx, false),
        Action::GuideLoad => guide_load(ctx),
        Action::ToLoad => to_load(ctx),
        Action::Load => load(ctx, req),
        Action::DiscardAp => discard_ap(ctx),
        Action::NextDay => next_day(ctx),
        Action::SettleDay => settle_day(ctx),
        Action::SettleGame => settle_game(ctx),
        Action::SwitchMode => switch_mode(ctx, req),
        Action::EventChoice => events::choose(ctx, req),
        Action::StartMission => events::start_mission(ctx, req),
        _ => Err(anyhow!("unsupported sandbox V2 world action")),
    }
}

pub(super) fn initial(ctx: &mut Context<'_>) -> Result<()> {
    let squad_count = number(&ctx.data["basicConst"]["totalSquadCnt"]).clamp(0, 32) as usize;
    let achievements: Map<String, Value> = ctx.data["achievementData"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(id, _)| {
            MAIN_LAYOUT["achievementTargets"][id]
                .as_i64()
                .map(|target| (id.clone(), json!([0, target])))
        })
        .collect();
    ctx.save = json!({
        "status": {"ver":3,"state":INACTIVE,"ts":0,"isRift":false,"isGuide":false,"exploreMode":true,"isChallenge":false,"mode":1},
        "base": {"baseLv":0,"portableUnlock":false,"outpostUnlock":false,"trapLimit":{},"upgradeProgress":[],"repairDiscount":0,"bossKill":[]},
        "main": empty_dungeon("", 0, 0, 0, 0),
        "rift": null,
        "riftInfo": {"isUnlocked":false,"difficultyLvMax":{},"teamLv":0,"fixFinish":[],"reservation":null,"gameInfo":null,"settleInfo":null,"reserveTimes":{}},
        "quest": {"pending":[],"complete":[]}, "mission": {"squad":[]},
        "troop": {"food":{},"squad":vec![json!({"slots":[],"tools":[]});squad_count],"usedChar":[]},
        "cook": {"drink":0,"extraDrink":0,"book":{},"food":{}},
        "build": {"book":{},"building":{},"tactical":{},"animal":{}},
        "bag": {"material":{},"craft":[]}, "tech": {"token":0,"cent":0,"unlock":[]},
        "bank": {"book":[],"coin":{}}, "buff": {"rune":{"global":[],"node":{},"char":{}}},
        "archive": {"save":[],"nextLoadTs":0,"loadTimes":0,"loadTs":0,"daily":null},
        "supply": {"unlock":false,"enable":false,"slotCnt":0,"char":[]},
        "shop": {"unlock":false,"day":0,"slots":[]}, "month": {"rushPass":[]},
        "collect": {"pending":{"achievement":achievements},"complete":{"achievement":[],"quest":[],"music":[]}},
        "challenge": {"status":0,"unlock":{},"hasSettleDayDoc":false,"cur":null,"best":null,"last":null,"reward":{},"hasEnteredOnce":false},
        "racing": {"unlock":false,"token":0,"bag":{"racer":{},"cap":-1},"bagTmp":{"racer":{},"cap":-1}}
    });
    Ok(())
}

pub(super) fn empty_dungeon(
    map_id: &str,
    day: i64,
    ap: i64,
    max_day: i64,
    season_days: i64,
) -> Value {
    json!({
        "game":{"mapId":map_id,"day":day,"maxDay":max_day,"ap":ap,"maxAp":ap},
        "map":{"season":{"type":0,"remain":season_days,"total":season_days},"zone":{},"node":{}},
        "stage":{"node":{}}, "enemy":{"enemyRush":{},"rareAnimal":{}},
        "npc":{"node":{},"favor":{}}, "event":{"node":{},"effect":[]},
        "report":{"daily":null,"settle":null}
    })
}

pub(super) fn dungeon(
    ctx: &Context<'_>,
    map_id: &str,
    day: i64,
    ap: i64,
    max_day: i64,
) -> Result<Value> {
    let map_data = &ctx.data["mapData"][map_id];
    let nodes = map_data["nodes"]
        .as_object()
        .context("missing sandbox map nodes")?;
    let season_days = number(&ctx.data["gameConst"]["firstSeasonDuration"]);
    let mut result = empty_dungeon(map_id, day, ap, max_day, season_days);
    if ctx.topic == "sandbox_1" && map_id == "sandbox_1_main_0" {
        result["map"]["node"] = MAIN_LAYOUT["map"]["node"].clone();
        result["map"]["zone"] = MAIN_LAYOUT["map"]["zone"].clone();
        result["stage"] = MAIN_LAYOUT["stage"].clone();
        result["npc"]["node"] = MAIN_LAYOUT["npc"].clone();
        return Ok(result);
    }

    let center = map_data["centerNodeId"]
        .as_str()
        .context("sandbox map has no center")?;
    let zones = map_data["zones"]
        .as_object()
        .context("missing sandbox map zones")?;
    for id in zones.keys() {
        result["map"]["zone"][id] = json!({"state":true,"weather":0});
    }
    let zone = zones.keys().next().context("empty sandbox map zones")?;
    let mut sorted: Vec<_> = nodes.iter().collect();
    sorted.sort_by(|a, b| {
        (a.0 != center)
            .cmp(&(b.0 != center))
            .then_with(|| {
                a.1["minDistance"]
                    .as_f64()
                    .unwrap_or_default()
                    .total_cmp(&b.1["minDistance"].as_f64().unwrap_or_default())
            })
            .then_with(|| a.0.cmp(b.0))
    });
    let stage_data = ctx.data["stageData"]
        .as_object()
        .context("missing sandbox stages")?;
    let stage_pool: Vec<_> = stage_data
        .iter()
        .filter(|(_, row)| number(&row["actionCost"]) > 0)
        .map(|(id, _)| id)
        .collect();
    ensure!(!stage_pool.is_empty(), "empty sandbox stage pool");
    let center_stage_id = format!(
        "{}_{}",
        ctx.topic,
        if flag(&map_data["mapConfig"]["isRift"]) {
            "32"
        } else {
            "27"
        }
    );
    let center_stage = stage_data
        .get_key_value(&center_stage_id)
        .map(|(id, _)| id)
        .unwrap_or(stage_pool[0]);
    for (index, (id, row)) in sorted.iter().enumerate() {
        let distance = row["minDistance"].as_f64().unwrap_or_default();
        let angle = index as f64 * 2.399_963_229_728_653;
        let adj: Vec<_> = [index.checked_sub(1), index.checked_add(1)]
            .into_iter()
            .flatten()
            .filter_map(|i| sorted.get(i).map(|(id, _)| id.as_str()))
            .collect();
        let stage_id = if index == 0 {
            center_stage
        } else {
            stage_pool[(index - 1) % stage_pool.len()]
        };
        result["map"]["node"][id.as_str()] = json!({
            "zone":zone,"type":if index==0 {15} else {3},"state":match index {0=>2,1=>1,_=>0},
            "relate":{"pos":[distance*angle.cos(),distance*angle.sin()],"adj":adj,"depth":index},
            "stageId":stage_id,"weatherLv":0
        });
        if index <= 1 {
            stage_at(&mut result, id)?;
        }
    }
    Ok(result)
}

fn create(ctx: &mut Context<'_>, guide: bool) -> Result<Value> {
    ensure!(state(ctx) == INACTIVE, "sandbox game is already active");
    let map_id = if guide {
        format!("{}_tutorial", ctx.topic)
    } else {
        ctx.data["gameConst"]["mainMapId"]
            .as_str()
            .context("sandbox main map is missing")?
            .to_owned()
    };
    let mut game = dungeon(ctx, &map_id, 1, DEFAULT_AP, 0)?;
    let first_event = [
        "event_bird_1",
        "event_gold_1",
        "event_water_1",
        "event_wheat_1",
    ];
    if ctx.topic == "sandbox_1" && !guide {
        let i = roll(ctx, "first-event", first_event.len() as u64) as usize;
        events::spawn(
            &mut game,
            ctx.data,
            "nD7CE",
            first_event[i],
            json!({"type":0,"id":""}),
            0,
        )?;
        ctx.save["base"] = MAIN_LAYOUT["base"].clone();
        ctx.save["quest"] = MAIN_LAYOUT["quest"].clone();
        ctx.save["buff"]["rune"] = MAIN_LAYOUT["buff"].clone();
        ctx.save["challenge"]["unlock"] = MAIN_LAYOUT["challengeUnlock"].clone();
        for key in ["drink", "extraDrink"] {
            ctx.save["cook"][key] = MAIN_LAYOUT["cook"][key].clone();
        }
    } else {
        ctx.save["base"]["baseLv"] = json!(1);
    }
    ctx.save["main"] = game;
    ctx.save["status"]["state"] = json!(ACTIVE);
    ctx.save["status"]["ts"] = json!(ctx.now);
    ctx.save["status"]["isGuide"] = json!(guide);
    ctx.save["riftInfo"]["teamLv"] = json!(1);
    ctx.save["riftInfo"]["randomRemain"] = json!(1);
    ctx.save["archive"]["loadTs"] = json!(ctx.now);
    set_mode_runes(ctx);
    economy::sync_unlocks(ctx);
    if !guide {
        story::initialize(ctx)?;
        record_days(ctx, 1);
        let initial_count = ctx.save["main"]["map"]["node"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, node)| number(&node["state"]) > 0)
            .count() as i64;
        record_opened_nodes(ctx, initial_count);
        save_archive(ctx, false)?;
    }
    let mut push = vec![
        json!({"path":"sandboxV2Track","payload":{"topicId":ctx.topic,"trackType":9,"extraInfos":[]}}),
    ];
    push.extend(
        ctx.save["main"]["map"]["zone"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, row)| flag(&row["state"]))
            .map(|(zone, _)| zone_push(ctx.topic, zone)),
    );
    Ok(json!({"pushMessage":push}))
}

fn guide_load(ctx: &mut Context<'_>) -> Result<Value> {
    if state(ctx) == INACTIVE {
        return create(ctx, true);
    }
    ensure!(
        flag(&ctx.save["status"]["isGuide"]),
        "sandbox tutorial is not active"
    );
    settle_game(ctx)?;
    create(ctx, false)
}

fn switch_mode(ctx: &mut Context<'_>, req: &Value) -> Result<Value> {
    let mode = req["mode"].as_i64().context("missing sandbox mode")?;
    ensure!(
        mode >= 0
            && ctx.data["basicConst"]["diffList"]
                .get(mode as usize)
                .is_some(),
        "unknown sandbox mode"
    );
    ensure!(
        !flag(&ctx.save["status"]["isChallenge"]) && !flag(&ctx.save["status"]["isRift"]),
        "cannot change sandbox mode during a challenge or rift"
    );
    ensure!(
        matches!(state(ctx), INACTIVE | ACTIVE),
        "sandbox mode cannot be changed in this phase"
    );
    ctx.save["status"]["mode"] = json!(mode);
    ctx.save["status"]["exploreMode"] = json!(mode == 2);
    set_mode_runes(ctx);
    Ok(json!({}))
}

fn set_mode_runes(ctx: &mut Context<'_>) {
    let Some(mode_runes) = MAIN_LAYOUT["buff"]["global"].as_array() else {
        return;
    };
    let global = &mut ctx.save["buff"]["rune"]["global"];
    let mut runes = global.as_array().cloned().unwrap_or_default();
    runes.retain(|rune| !mode_runes.contains(rune));
    if number(&ctx.save["status"]["mode"]) != 0 && !flag(&ctx.save["status"]["isGuide"]) {
        runes.extend_from_slice(mode_runes);
    }
    let efficiency =
        if number(&ctx.save["status"]["mode"]) == 0 && !flag(&ctx.save["status"]["isGuide"]) {
            50
        } else {
            100
        };
    ctx.save["cook"]["extraDrink"] = json!(efficiency);
    ctx.save["buff"]["rune"]["global"] = json!(runes);
}

fn discard_ap(ctx: &mut Context<'_>) -> Result<Value> {
    ensure_active(ctx)?;
    let dungeon = active_dungeon(ctx);
    battle::ensure_can_advance(ctx, dungeon)?;
    ctx.save[dungeon]["game"]["ap"] = json!(0);
    Ok(json!({}))
}

fn next_day(ctx: &mut Context<'_>) -> Result<Value> {
    ensure_active(ctx)?;
    let dungeon = active_dungeon(ctx);
    battle::ensure_can_advance(ctx, dungeon)?;
    let from_day = number(&ctx.save[dungeon]["game"]["day"]);
    ensure!(
        number(&ctx.save[dungeon]["game"]["ap"]) == 0,
        "sandbox decisions remain today"
    );
    let max_day = number(&ctx.save[dungeon]["game"]["maxDay"]);
    ensure!(
        max_day == 0 || from_day < max_day,
        "sandbox is on its final day"
    );
    let next = from_day.checked_add(1).context("sandbox day overflow")?;
    let assessment_interval = number(&ctx.data["gameConst"]["daysBetweenAssessment"]);
    let ordinary = dungeon == "main"
        && !flag(&ctx.save["status"]["isGuide"])
        && !flag(&ctx.save["status"]["isChallenge"]);
    let assessment = ordinary && assessment_interval > 0 && from_day % assessment_interval == 0;
    ctx.save[dungeon]["game"]["day"] = json!(next);
    ctx.save[dungeon]["game"]["ap"] = ctx.save[dungeon]["game"]["maxAp"].clone();
    ctx.save["troop"]["usedChar"] = json!([]);
    let mut expired = Vec::new();
    if let Some(food) = ctx.save["troop"]["food"].as_object_mut() {
        for (id, value) in food {
            let days = number(&value["day"]);
            if days > 0 {
                value["day"] = json!(days - 1);
            }
            if days == 1 {
                expired.push(id.clone());
            }
        }
    }
    if let Some(runes) = ctx.save["buff"]["rune"]["char"].as_object_mut() {
        for id in expired {
            runes.remove(&id);
        }
    }
    let season_changed = advance_season(ctx, dungeon);
    battle::advance_day(ctx, dungeon)?;
    let (mission, production) = if dungeon == "main" {
        let mission = events::advance(ctx, from_day, assessment)?;
        let production = economy::daily_production(ctx)?;
        (mission, production)
    } else {
        (Value::Null, Vec::new())
    };
    ctx.save[dungeon]["report"]["daily"] = json!({"isLoad":false,"fromDay":from_day,"seasonChange":season_changed,"mission":mission,"baseProduct":production});
    if assessment {
        report::assess(ctx, from_day)?;
        ctx.save["status"]["state"] = json!(SETTLE_DATE);
    }
    if ordinary {
        story::advance(ctx)?;
        record_days(ctx, next);
        save_archive(ctx, assessment)?;
        ctx.mission("SandboxCrossDay", 1, None)?;
    }
    Ok(json!({}))
}

fn settle_day(ctx: &mut Context<'_>) -> Result<Value> {
    ensure!(
        state(ctx) == SETTLE_DATE,
        "sandbox day is not waiting for assessment"
    );
    ctx.save["status"]["state"] = json!(ACTIVE);
    economy::settle_supply(ctx)?;
    if active_dungeon(ctx) == "main"
        && !flag(&ctx.save["status"]["isGuide"])
        && !flag(&ctx.save["status"]["isChallenge"])
        && !flag(&ctx.save["main"]["report"]["daily"]["isLoad"])
    {
        ctx.save["challenge"]["hasSettleDayDoc"] = json!(true);
        events::refresh_rift_offers(ctx)?;
        battle::refresh_challenge(ctx);
    }
    Ok(json!({}))
}

fn settle_game(ctx: &mut Context<'_>) -> Result<Value> {
    ensure!(state(ctx) != INACTIVE, "sandbox game has not started");
    ensure!(
        !flag(&ctx.save["status"]["isChallenge"]) && !flag(&ctx.save["status"]["isRift"]),
        "cannot delete an active sandbox challenge or rift"
    );
    let previous = std::mem::take(&mut ctx.save);
    initial(ctx)?;
    for key in ["collect", "month"] {
        ctx.save[key] = previous[key].clone();
    }
    for key in ["mode", "exploreMode"] {
        ctx.save["status"][key] = previous["status"][key].clone();
    }
    for key in ["best", "last", "reward", "hasEnteredOnce"] {
        if !previous["challenge"][key].is_null() {
            ctx.save["challenge"][key] = previous["challenge"][key].clone();
        }
    }
    ctx.save["troop"]["squad"] = previous["troop"]["squad"].clone();
    let refunded = previous["tech"]["unlock"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|id| report::tech_cost(&ctx.data["developmentData"][id]))
        .sum::<i64>();
    ctx.save["tech"]["token"] = json!(number(&previous["tech"]["token"]).saturating_add(refunded));
    ctx.private["world"] = Value::Null;
    Ok(json!({}))
}

fn advance_season(ctx: &mut Context<'_>, dungeon: &str) -> bool {
    if dungeon == "rift" {
        return false;
    }
    let season = &mut ctx.save[dungeon]["map"]["season"];
    let remain = number(&season["remain"]);
    if remain > 1 {
        season["remain"] = json!(remain - 1);
        return false;
    }
    if flag(&ctx.save["status"]["isChallenge"]) {
        return false;
    }
    let series = &ctx.data["gameConst"]["seasonTransitionLoop"];
    let Some(types) = series.as_array().filter(|items| !items.is_empty()) else {
        return false;
    };
    let season = &mut ctx.save[dungeon]["map"]["season"];
    let old = number(&season["type"]);
    let i = (types
        .iter()
        .position(|value| number(value) == old)
        .map_or(0, |i| i + 1))
        % types.len();
    let total = number(&ctx.data["gameConst"]["seasonDurationLoop"][i]).max(1);
    *season = json!({"type":types[i],"remain":total,"total":total});
    true
}

fn to_load(ctx: &mut Context<'_>) -> Result<Value> {
    ensure_active(ctx)?;
    ensure!(
        !flag(&ctx.save["status"]["isRift"])
            && !flag(&ctx.save["status"]["isGuide"])
            && !flag(&ctx.save["status"]["isChallenge"]),
        "sandbox archives are unavailable in this mode"
    );
    ensure!(
        ctx.now >= number(&ctx.save["archive"]["nextLoadTs"]),
        "sandbox archive is on cooldown"
    );
    ensure!(
        ctx.save["archive"]["daily"].is_object()
            || ctx.save["archive"]["save"]
                .as_array()
                .is_some_and(|saves| !saves.is_empty()),
        "no sandbox archive is available"
    );
    ctx.save["status"]["state"] = json!(READING_ARCHIVE);
    ctx.save["archive"]["nextLoadTs"] = json!(ctx.now.saturating_add(ARCHIVE_COOLDOWN));
    Ok(json!({}))
}

fn load(ctx: &mut Context<'_>, req: &Value) -> Result<Value> {
    ensure!(
        state(ctx) == READING_ARCHIVE,
        "sandbox archive selection is not active"
    );
    let day = req["day"].as_i64().context("missing sandbox archive day")?;
    if day < 0 {
        ctx.save["status"]["state"] = json!(ACTIVE);
        return Ok(json!({}));
    }
    let snapshot = ctx.private["world"]["archives"]
        .get(day.to_string())
        .cloned()
        .context("sandbox archive predates stored snapshots or is unavailable")?;
    let from_day = number(&ctx.save["main"]["game"]["day"]);
    for key in ARCHIVE_SECTIONS {
        if let Some(value) = snapshot["save"].get(*key) {
            ctx.save[*key] = value.clone();
        }
    }
    ctx.private["world"]["score"] = snapshot["score"].clone();
    ctx.private["world"]["raid"] = snapshot["raid"].clone();
    ctx.private["world"]["story"] = snapshot["story"].clone();
    ctx.save["status"]["state"] = json!(SETTLE_DATE);
    ctx.save["archive"]["loadTs"] = json!(ctx.now);
    ctx.save["archive"]["loadTimes"] =
        json!(number(&ctx.save["archive"]["loadTimes"]).saturating_add(1));
    if let Some(saves) = ctx.save["archive"]["save"].as_array_mut() {
        saves.retain(|save| number(&save["day"]) <= day);
    }
    if number(&ctx.save["archive"]["daily"]["day"]) > day {
        ctx.save["archive"]["daily"] = Value::Null;
    }
    trim_archives(ctx);
    ctx.save["main"]["report"]["daily"] = json!({"isLoad":true,"fromDay":from_day,"seasonChange":false,"mission":null,"baseProduct":[]});
    Ok(json!({}))
}

const ARCHIVE_SECTIONS: &[&str] = &[
    "base", "main", "quest", "mission", "troop", "cook", "build", "bag", "tech", "bank", "buff",
    "supply", "shop", "riftInfo", "racing",
];

fn save_archive(ctx: &mut Context<'_>, assessment: bool) -> Result<()> {
    let day = number(&ctx.save["main"]["game"]["day"]);
    let synopsis = json!({"slot":0,"day":day,"maxAp":ctx.save["main"]["game"]["maxAp"],"season":ctx.save["main"]["map"]["season"],"ts":ctx.now});
    if assessment {
        let limit = number(&ctx.data["gameConst"]["maxSaveCnt"]).clamp(1, 8) as usize;
        let saves = ctx.save["archive"]["save"]
            .as_array_mut()
            .context("invalid sandbox assessment archives")?;
        saves.push(synopsis);
        if saves.len() > limit {
            saves.drain(..saves.len() - limit);
        }
        for (slot, save) in saves.iter_mut().rev().enumerate() {
            save["slot"] = json!(slot);
        }
        ctx.save["archive"]["daily"] = Value::Null;
    } else {
        ctx.save["archive"]["daily"] = synopsis;
    }
    let values: Map<String, Value> = ARCHIVE_SECTIONS
        .iter()
        .filter_map(|key| {
            ctx.save
                .get(*key)
                .map(|value| ((*key).into(), value.clone()))
        })
        .collect();
    ctx.private["world"]["archives"][day.to_string()] = json!({
        "save":values, "score":ctx.private["world"]["score"],
        "raid":ctx.private["world"]["raid"], "story":ctx.private["world"]["story"]
    });
    trim_archives(ctx);
    Ok(())
}

fn trim_archives(ctx: &mut Context<'_>) {
    let daily = number(&ctx.save["archive"]["daily"]["day"]);
    if let Some(snapshots) = ctx.private["world"]["archives"].as_object_mut() {
        snapshots.retain(|id, _| {
            id.parse::<i64>().is_ok_and(|day| {
                day == daily
                    || ctx.save["archive"]["save"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|archive| number(&archive["day"]) == day)
            })
        });
    }
}

pub(super) fn complete_node(
    ctx: &mut Context<'_>,
    dungeon: &str,
    node_id: &str,
    won: bool,
) -> Result<()> {
    let won = won && story::permits_node_clear(ctx, dungeon, node_id);
    let stage = stage_at(&mut ctx.save[dungeon], node_id)?;
    let current = number(&stage["state"]);
    stage["state"] = json!(current.max(if won { 2 } else { 1 }));
    if won {
        unlock_node(ctx, dungeon, node_id)?;
    }
    Ok(())
}

fn unlock_node(ctx: &mut Context<'_>, dungeon: &str, node_id: &str) -> Result<()> {
    let node = &ctx.save[dungeon]["map"]["node"][node_id];
    ensure!(node.is_object(), "unknown sandbox node");
    let neighbors = node["relate"]["adj"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if number(&node["state"]) != 2
        && dungeon == "main"
        && !flag(&ctx.save["status"]["isGuide"])
        && !flag(&ctx.save["status"]["isChallenge"])
    {
        let score = match number(&node["type"]) {
            1 | 2 | 11 | 13 | 14 | 15 => 0,
            4 | 10 | 12 => 500,
            7 => 1000,
            _ => 150,
        };
        report::add_score(ctx, "exploreScore", score);
        if score > 0 {
            ctx.mission("SandboxFinishNode", 1, Some(node_id))?;
        }
    }
    ctx.save[dungeon]["map"]["node"][node_id]["state"] = json!(2);
    let mut opened = 0;
    for neighbor in neighbors.iter().filter_map(Value::as_str) {
        let node = &ctx.save[dungeon]["map"]["node"][neighbor];
        if node.is_object() && number(&node["state"]) == 0 {
            let zone = node["zone"]
                .as_str()
                .context("sandbox node zone missing")?
                .to_owned();
            ctx.save[dungeon]["map"]["node"][neighbor]["state"] = json!(1);
            ctx.save[dungeon]["map"]["zone"][zone]["state"] = json!(1);
            stage_at(&mut ctx.save[dungeon], neighbor)?;
            opened += 1;
        }
    }
    if dungeon == "main" {
        record_opened_nodes(ctx, opened);
        events::refresh_rift_offers(ctx)?;
    }
    Ok(())
}

fn record_opened_nodes(ctx: &mut Context<'_>, count: i64) {
    if count <= 0
        || flag(&ctx.save["status"]["isGuide"])
        || flag(&ctx.save["status"]["isChallenge"])
    {
        return;
    }
    for (id, target) in [
        ("achieve_3_1", 20),
        ("achieve_3_2", 50),
        ("achieve_3_3", 100),
    ] {
        economy::add_achievement(ctx, id, count, target);
    }
}

fn record_days(ctx: &mut Context<'_>, day: i64) {
    for (id, target) in [
        ("achieve_2_16", 30),
        ("achieve_2_17", 60),
        ("achieve_2_18", 100),
        ("achieve_2_19", 150),
    ] {
        economy::record_achievement(ctx, id, day, target);
    }
}

pub(super) fn record_ap(ctx: &mut Context<'_>, dungeon: &str, cost: i64) {
    if dungeon == "main" {
        report::add_score(ctx, "apScore", cost.saturating_mul(50));
    }
}

pub(super) fn record_craft(ctx: &mut Context<'_>, id: &str, count: i64) {
    let kind = match ctx.items[id]["itemType"].as_str() {
        Some("TACTICAL") => "tactical",
        Some("FOOD") => "food",
        _ => return,
    };
    let points: i64 = match number(&ctx.items[id]["itemRarity"]) {
        2 => 2,
        3 => 5,
        4 => 10,
        5 if kind == "food" => 20,
        _ => 0,
    };
    report::add_score(ctx, kind, points.saturating_mul(count));
}

pub(super) fn record_raid(ctx: &mut Context<'_>, kind: i64) {
    if flag(&ctx.save["status"]["isGuide"]) || flag(&ctx.save["status"]["isChallenge"]) {
        return;
    }
    let score = match kind {
        0 => 100,
        1 => 300,
        2 => 500,
        _ => 200,
    };
    let row = &mut ctx.private["world"]["score"]["enemyRush"][kind.to_string()];
    *row = json!([
        number(&row[0]).saturating_add(1),
        number(&row[1]).saturating_add(score)
    ]);
}

pub(super) fn record_rift(ctx: &mut Context<'_>, points: i64) {
    report::add_score(ctx, "riftScore", points);
}

fn stage_at<'a>(dungeon: &'a mut Value, node_id: &str) -> Result<&'a mut Value> {
    if dungeon["stage"]["node"][node_id].is_null() {
        let stage_id = dungeon["map"]["node"][node_id]["stageId"]
            .as_str()
            .context("sandbox node has no stage")?;
        let defaults = &MAIN_LAYOUT["stageDefaults"][node_id];
        dungeon["stage"]["node"][node_id] = if defaults["id"].as_str() == Some(stage_id) {
            defaults.clone()
        } else {
            json!({"id":stage_id,"state":0,"view":"","action":[]})
        };
    }
    Ok(&mut dungeon["stage"]["node"][node_id])
}

pub(super) fn battle_story(
    ctx: &mut Context<'_>,
    node_id: &str,
    npc_output: &Value,
) -> Result<Vec<Value>> {
    events::battle_story(ctx, node_id, npc_output)
}

pub(super) fn battle_clear_story(
    ctx: &mut Context<'_>,
    node: &str,
    output: &Value,
    survived: bool,
    bosses: &[String],
    cleared_raids: &[String],
) -> Result<Vec<Value>> {
    story::battle_clear(ctx, node, output, survived, bosses, cleared_raids)
}

pub(super) fn story_blocks_battle(ctx: &Context<'_>, dungeon: &str, node: &str) -> bool {
    story::blocks_battle(ctx, dungeon, node)
}

fn state(ctx: &Context<'_>) -> i64 {
    number(&ctx.save["status"]["state"])
}

fn ensure_active(ctx: &Context<'_>) -> Result<()> {
    ensure!(state(ctx) == ACTIVE, "sandbox game is not active");
    ensure!(
        ctx.private.get("battle").is_none_or(Value::is_null),
        "sandbox battle is in progress"
    );
    Ok(())
}

fn active_dungeon(ctx: &Context<'_>) -> &'static str {
    if flag(&ctx.save["status"]["isRift"]) {
        "rift"
    } else {
        "main"
    }
}

fn flag(value: &Value) -> bool {
    value.as_bool().unwrap_or_else(|| number(value) != 0)
}

fn number(value: &Value) -> i64 {
    value.as_i64().unwrap_or_default()
}

fn zone_push(topic: &str, zone: &str) -> Value {
    json!({"path":"sandboxV2ZoneUnlock","payload":{"topicId":topic,"zoneId":zone}})
}

fn roll(ctx: &Context<'_>, key: &str, upper: u64) -> u64 {
    let hash = ctx
        .uid
        .bytes()
        .chain(ctx.topic.bytes())
        .chain(ctx.now.to_le_bytes())
        .chain(key.bytes())
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    hash % upper.max(1)
}
