use crate::game_modes::sandbox::ConfigValue;
use super::{battle, economy, flag, list, number, Context};
use anyhow::{ensure, Context as _, Result};
use dtnext_rules_core::prelude::*;
use std::sync::LazyLock;

mod events;
pub(super) use events::{choose, start_mission};
mod report;
mod rift_dialogue {
    //! Availability checks derived from native map and rift rows.
    use super::Context;

    pub(super) fn fixed_cleared(ctx: &Context<'_>) -> bool {
        let Some(fixed) = ctx.data["fixedRiftData"].as_object() else {
            return false;
        };
        let Some(done) = ctx.save["riftInfo"]["fixFinish"].as_array() else {
            return false;
        };
        !fixed.is_empty()
            && fixed.iter().all(|(id, row)| {
                row.is_object() && done.iter().any(|value| value.as_str() == Some(id.as_str()))
            })
    }

    pub(super) fn market<'a>(ctx: &'a Context<'_>) -> Option<&'a str> {
        let map = ctx.data["gameConst"]["mainMapId"].as_str()?;
        if ctx.save["main"]["game"]["mapId"].as_str() != Some(map) {
            return None;
        }
        let known = ctx.data["mapData"][map]["nodes"].as_object()?;
        let mut markets = ctx.save["main"]["map"]["node"]
            .as_object()?
            .iter()
            .filter(|(id, row)| {
                known.contains_key(id.as_str())
                    && row["state"].as_i64().is_some_and(|state| state > 0)
                    && ctx.node_type(row) == Some("MARKET")
            });
        let (node, _) = markets.next()?;
        markets.next().is_none().then_some(node.as_str())
    }
}
mod story;

pub(super) use events::battle_story;
pub(super) use events::settle_expeditions;
pub(super) use story::{battle_clear as battle_clear_story, blocks_battle as story_blocks_battle};

const INACTIVE: i64 = 0;
const ACTIVE: i64 = 1;
const SETTLE_DATE: i64 = 2;
const READING_ARCHIVE: i64 = 3;
const ARCHIVE_COOLDOWN: i64 = 30;

// 国服 createGame、首段对话及开局前同步包中补足原表没有的连线、关卡和初值。
static MAIN_LAYOUT: LazyLock<Value> = LazyLock::new(|| {
    dtnext_json::from_str(include_str!("world/main_layout.json")).expect("沙洲遗闻主地图")
});

pub(super) fn initial(ctx: &mut Context<'_>) -> Result<()> {
    let squad_count = ctx.data["basicConst"].config_count("totalSquadCnt")?.clamp(0, 32) as usize;
    let achievements: Map<String, Value> = ctx.data["achievementData"].object_entries()
        .filter_map(|(id, _)| {
            let goal = MAIN_LAYOUT["achievementTargets"][id].as_i64()?;
            Some((id.clone(), json!([0, goal])))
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

fn tutorial(ctx: &Context<'_>, season_days: i64) -> Result<Value> {
    let map_id = "sandbox_1_tutorial";
    let map = &ctx.data["mapData"][map_id];
    let zone = "z_1_tutorial";
    let center = &map["zones"][zone]["center"];
    let mut game = empty_dungeon(map_id, 1, 2, 0, season_days);
    game["map"]["zone"][zone] = json!({"state":1,"weather":0});
    // 教程未采集到坐标与关卡分配。按原表路径距离排列驻扎地、三场训练与奇遇。
    let route = [
        ("n3839", 1, "sandbox_1_81"),
        ("nF6AB", 6, "sandbox_1_34"),
        ("n6426", 5, "sandbox_1_35"),
        ("n9985", 9, "sandbox_1_69"),
        ("nE1BC", 5, "sandbox_1_36"),
    ];
    ensure!(map["centerNodeId"] == route[0].0, "沙洲教程驻扎地与原表不符");
    let distance = |id: &str| map["nodes"][id]["minDistance"].as_f64()
        .with_context(|| format!("沙洲教程节点 {id} 缺少距离"));
    let origin = center["x"].as_f64().context("缺少沙洲教程区域中心")? - distance("nE1BC")? / 2.0;
    for (i, &(id, kind, stage)) in route.iter().enumerate() {
        let adj: Vec<_> = route[i.saturating_sub(1)..(i + 2).min(route.len())].iter()
            .filter_map(|&(other, ..)| (other != id).then_some(other))
            .collect();
        game["map"]["node"][id] = json!({
            "zone":zone, "state":2_usize.saturating_sub(i), "type":kind, "stageId":stage, "weatherLv":0,
            "relate":{"pos":[origin + distance(id)?,center["y"]],"adj":adj,"depth":i}
        });
        if i < 2 {
            stage_at(&mut game, id)?;
        }
    }
    // 缺教程奇遇实录，沿用同关卡国服开局出现过的稻谷事件，供后续制作能量饮料。
    events::spawn(&mut game, ctx.data, "n9985", "event_wheat_1", json!({"type":0,"id":""}), 0)?;
    Ok(game)
}

fn main_dungeon(ctx: &Context<'_>, season_days: i64) -> Result<Value> {
    let map_id = ctx.data["gameConst"]["mainMapId"].as_str().context("缺少沙洲主地图")?;
    ensure!(map_id == "sandbox_1_main_0", "缺少沙洲主地图 {map_id} 的布局");
    let mut game = empty_dungeon(map_id, 1, 2, 0, season_days);
    game["map"]["node"] = MAIN_LAYOUT["map"]["node"].clone();
    game["map"]["zone"] = MAIN_LAYOUT["map"]["zone"].clone();
    game["stage"] = MAIN_LAYOUT["stage"].clone();
    game["npc"]["node"] = MAIN_LAYOUT["npc"].clone();
    // 只抽取建局回包出现过且原表明确给出物资数量的事件。巅峰对决未注明肉片数。
    let events = [
        "event_bird_1", "event_business_2", "event_crab_1", "event_gold_1",
        "event_water_1", "event_water_2", "event_wheat_1",
    ];
    let event = events[roll(ctx, "first-event", events.len() as u64) as usize];
    events::spawn(&mut game, ctx.data, "nD7CE", event, json!({"type":0,"id":""}), 0)?;
    Ok(game)
}

pub(super) fn create(ctx: &mut Context<'_>, guide: bool) -> Result<Value> {
    ensure!(state(ctx) == INACTIVE, "sandbox game is already active");
    ensure!(ctx.topic == "sandbox_1", "缺少该主题的沙洲地图配置");
    let season_days = ctx.data["gameConst"].config_positive("firstSeasonDuration")?;
    let game = if guide {
        tutorial(ctx, season_days)?
    } else {
        main_dungeon(ctx, season_days)?
    };
    let map_id = game["game"]["mapId"].as_str().context("缺少沙洲地图编号")?;
    let map = &ctx.data["mapData"][map_id];
    for (id, node) in game["map"]["node"].object_entries() {
        let stage = node["stageId"].as_str().context("沙洲节点缺少关卡")?;
        ensure!(
            map["nodes"][id].is_object() && ctx.data["stageData"][stage].is_object(),
            "沙洲地图 {map_id} 的节点 {id} 或关卡 {stage} 与原表不符"
        );
    }
    ctx.save["main"] = game;
    ctx.save["status"]["state"] = json!(ACTIVE);
    ctx.save["status"]["ts"] = json!(ctx.now);
    ctx.save["status"]["isGuide"] = json!(guide);
    ctx.save["base"] = MAIN_LAYOUT["base"].clone();
    ctx.save["cook"]["drink"] = MAIN_LAYOUT["cook"]["drink"].clone();
    ctx.save["archive"]["loadTs"] = json!(ctx.now);
    if guide {
        let squads = &mut ctx.save["troop"]["squad"];
        ctx.private["preGuideSquads"] = squads.take();
        *squads = json!(vec![json!({"slots":[],"tools":[]}); list(&ctx.private["preGuideSquads"]).len()]);
        let first = ctx.data["tutorialData"]["basicConst"]["trainingQuestList"][0]
            .as_str().context("缺少沙洲教程任务")?;
        events::begin_quest(ctx, first, 1);
    } else {
        ctx.save["riftInfo"]["teamLv"] = json!(1);
        ctx.save["riftInfo"]["randomRemain"] = json!(1);
        ctx.save["quest"] = MAIN_LAYOUT["quest"].clone();
        ctx.save["buff"]["rune"] = MAIN_LAYOUT["buff"].clone();
        battle::refresh_challenge(ctx);
        story::initialize(ctx)?;
        record_days(ctx, 1);
        let opened = ctx.save["main"]["map"]["node"].object_entries()
            .filter(|(_, node)| number(&node["state"]) > 0).count();
        record_opened_nodes(ctx, opened as i64);
    }
    set_mode_runes(ctx);
    economy::sync_unlocks(ctx)?;
    if !guide {
        save_archive(ctx, false)?;
    }
    Ok(json!({}))
}

pub(super) fn guide_load(ctx: &mut Context<'_>) -> Result<Value> {
    if state(ctx) == INACTIVE {
        return create(ctx, true);
    }
    ensure!(flag(&ctx.save["status"]["isGuide"]), "当前并非沙洲教程");
    settle_game(ctx)?;
    create(ctx, false)
}

pub(super) fn set_mode_runes(ctx: &mut Context<'_>) {
    let status = &ctx.save["status"];
    let guide = flag(&status["isGuide"]);
    let hard = !guide && (flag(&status["isChallenge"]) || number(&status["mode"]) == 0);
    let base = &MAIN_LAYOUT["cook"]["extraDrink"];
    ctx.save["cook"]["extraDrink"] = if hard { json!(50) } else { base.clone() };
    let normal = list(&MAIN_LAYOUT["buff"]["global"]);
    let global = super::array_mut(&mut ctx.save["buff"]["rune"]["global"]);
    global.retain(|rune| !normal.contains(rune));
    if !guide && !hard {
        global.extend_from_slice(normal);
    }
}

pub(super) fn switch_mode(ctx: &mut Context<'_>, req: &Value) -> Result<Value> {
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
    if state(ctx) == ACTIVE {
        set_mode_runes(ctx);
    }
    Ok(json!({}))
}

pub(super) fn discard_ap(ctx: &mut Context<'_>) -> Result<Value> {
    ensure_active(ctx)?;
    let dungeon = ctx.active_dungeon();
    battle::ensure_can_advance(ctx, dungeon)?;
    ctx.save[dungeon]["game"]["ap"] = json!(0);
    Ok(json!({}))
}

pub(super) fn next_day(ctx: &mut Context<'_>) -> Result<Value> {
    ensure_active(ctx)?;
    let dungeon = ctx.active_dungeon();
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
    let assessment_interval = ctx.data["gameConst"].config_positive("daysBetweenAssessment")?;
    let ordinary = ctx.ordinary_main(dungeon);
    let assessment = ordinary && from_day % assessment_interval == 0;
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
    let season_changed = advance_season(ctx, dungeon)?;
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

pub(super) fn settle_day(ctx: &mut Context<'_>) -> Result<Value> {
    ensure!(
        state(ctx) == SETTLE_DATE,
        "sandbox day is not waiting for assessment"
    );
    ctx.save["status"]["state"] = json!(ACTIVE);
    economy::settle_supply(ctx)?;
    if ctx.ordinary_main(ctx.active_dungeon())
        && !flag(&ctx.save["main"]["report"]["daily"]["isLoad"])
    {
        ctx.save["challenge"]["hasSettleDayDoc"] = json!(true);
        events::refresh_rift_offers(ctx)?;
        battle::refresh_challenge(ctx);
    }
    Ok(json!({}))
}

pub(super) fn settle_game(ctx: &mut Context<'_>) -> Result<Value> {
    ensure!(state(ctx) != INACTIVE, "sandbox game has not started");
    ensure!(
        !flag(&ctx.save["status"]["isChallenge"]) && !flag(&ctx.save["status"]["isRift"]),
        "cannot delete an active sandbox challenge or rift"
    );
    let mut previous = std::mem::take(&mut ctx.save);
    initial(ctx)?;
    for key in ["collect", "month"] {
        ctx.save[key] = previous[key].take();
    }
    for key in ["mode", "exploreMode"] {
        ctx.save["status"][key] = previous["status"][key].take();
    }
    for key in ["best", "last", "reward", "hasEnteredOnce"] {
        if !previous["challenge"][key].is_null() {
            ctx.save["challenge"][key] = previous["challenge"][key].take();
        }
    }
    if flag(&previous["status"]["isGuide"]) {
        if let Some(squads) = ctx.private.as_object_mut().and_then(|p| p.remove("preGuideSquads")) {
            ctx.save["troop"]["squad"] = squads;
        }
    } else {
        ctx.save["troop"]["squad"] = previous["troop"]["squad"].take();
    }
    let refunded = ctx.technology_cost(previous["tech"]["unlock"].array_items().filter_map(Value::as_str))?;
    ctx.save["tech"]["token"] = json!(number(&previous["tech"]["token"]).saturating_add(refunded));
    // 新局的首日、节点和队伍编号可能与中断的上一局完全相同；保留递增序号而非未结凭证。
    ctx.private["battle"] = Value::Null;
    ctx.private["riftReservedDay"] = Value::Null;
    ctx.private["world"] = Value::Null;
    Ok(json!({}))
}

fn advance_season(ctx: &mut Context<'_>, dungeon: &str) -> Result<bool> {
    if dungeon == "rift" {
        return Ok(false);
    }
    let season = &mut ctx.save[dungeon]["map"]["season"];
    let remain = number(&season["remain"]);
    if remain > 1 {
        season["remain"] = json!(remain - 1);
        return Ok(false);
    }
    if flag(&ctx.save["status"]["isChallenge"]) {
        return Ok(false);
    }
    let config = &ctx.data["gameConst"];
    let types = config["seasonTransitionLoop"].as_array()
        .filter(|items| !items.is_empty())
        .context("缺少生息演算季节循环")?;
    let season = &mut ctx.save[dungeon]["map"]["season"];
    let old = number(&season["type"]);
    let i = types.iter().position(|value| value.as_i64() == Some(old))
        .map_or(0, |i| i + 1) % types.len();
    let kind = types[i].as_i64().context("生息演算季节类型无效")?;
    let total = config["seasonDurationLoop"][i].as_i64()
        .filter(|days| *days > 0)
        .context("生息演算季节持续天数无效")?;
    *season = json!({"type":kind,"remain":total,"total":total});
    Ok(true)
}

pub(super) fn to_load(ctx: &mut Context<'_>) -> Result<Value> {
    ensure_active(ctx)?;
    ensure!(
        ctx.ordinary_main(ctx.active_dungeon()),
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
    Ok(json!({}))
}

pub(super) fn load(ctx: &mut Context<'_>, req: &Value) -> Result<Value> {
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
    ctx.private["riftReservedDay"] = snapshot["riftReservedDay"].clone();
    ctx.private["world"]["score"] = snapshot["score"].clone();
    ctx.private["world"]["raid"] = snapshot["raid"].clone();
    ctx.private["world"]["story"] = snapshot["story"].clone();
    set_mode_runes(ctx);
    ctx.save["status"]["state"] = json!(SETTLE_DATE);
    ctx.save["archive"]["loadTs"] = json!(ctx.now);
    ctx.save["archive"]["nextLoadTs"] = json!(ctx.now.saturating_add(ARCHIVE_COOLDOWN));
    ctx.save["archive"]["loadTimes"] =
        json!(number(&ctx.save["archive"]["loadTimes"]).saturating_add(1));
    if let Some(saves) = ctx.save["archive"]["save"].as_array_mut() {
        saves.retain(|save| number(&save["day"]) <= day);
        reindex_archives(saves);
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

fn reindex_archives(saves: &mut [Value]) {
    for (slot, save) in saves.iter_mut().rev().enumerate() {
        save["slot"] = json!(slot);
    }
}

fn save_archive(ctx: &mut Context<'_>, assessment: bool) -> Result<()> {
    let day = number(&ctx.save["main"]["game"]["day"]);
    let synopsis = json!({"slot":0,"day":day,"maxAp":ctx.save["main"]["game"]["maxAp"],"season":ctx.save["main"]["map"]["season"],"ts":ctx.now});
    if assessment {
        let limit = ctx.data["gameConst"].config_count("maxSaveCnt")?.clamp(1, 8) as usize;
        let saves = ctx.save["archive"]["save"]
            .as_array_mut()
            .context("invalid sandbox assessment archives")?;
        saves.push(synopsis);
        if saves.len() > limit {
            saves.drain(..saves.len() - limit);
        }
        reindex_archives(saves);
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
        "riftReservedDay":ctx.private["riftReservedDay"],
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
                    || ctx.save["archive"]["save"].array_items()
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
) -> Result<bool> {
    let won = won && story::permits_node_clear(ctx, dungeon, node_id);
    let stage = stage_at(&mut ctx.save[dungeon], node_id)?;
    let current = number(&stage["state"]);
    stage["state"] = json!(current.max(if won { 2 } else { 1 }));
    if won {
        unlock_node(ctx, dungeon, node_id)?;
    }
    Ok(won)
}

fn unlock_node(ctx: &mut Context<'_>, dungeon: &str, node_id: &str) -> Result<()> {
    let node = &ctx.save[dungeon]["map"]["node"][node_id];
    ensure!(node.is_object(), "unknown sandbox node");
    let neighbors = node["relate"]["adj"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if number(&node["state"]) != 2 && ctx.ordinary_main(dungeon) {
        let score = match ctx.node_type(node).context("unknown sandbox V2 node type")? {
            "HOME" | "HOME_OUTPOST" | "SHOP" | "MARKET" | "HOME_PORTABLE" | "HOME_PORTABLE_RIFT" => 0,
            "NEST" | "EXPEDITION" | "GATE" => 500,
            "CAVE" => 1000,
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
    if count <= 0 || !ctx.ordinary_mode() {
        return;
    }
    for (id, target) in [
        ("achieve_3_1", 20),
        ("achieve_3_2", 50),
        ("achieve_3_3", 100),
    ] {
        economy::add_achievement(ctx, id, count, target);
    }
    for (zone, achievement) in [
        ("z_1_1", "achieve_3_4"),
        ("z_1_2", "achieve_3_5"),
        ("z_1_3", "achieve_3_6"),
        ("z_1_4", "achieve_3_7"),
        ("z_1_5", "achieve_3_23"),
    ] {
        if ctx.save["main"]["map"]["zone"][zone]["state"] == 1 {
            economy::record_achievement(ctx, achievement, 1, 1);
        }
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
    if ctx.active_dungeon() != "main" {
        return;
    }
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

pub(super) fn record_raid(ctx: &mut Context<'_>, kind: i64, name: &str) {
    if !ctx.ordinary_mode() {
        return;
    }
    let score = match name {
        "NORMAL" => 100,
        "ELITE" => 300,
        "BOSS" => 500,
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
        dungeon["stage"]["node"][node_id] = if defaults["id"] == stage_id {
            defaults.clone()
        } else {
            json!({"id":stage_id,"state":0,"view":"","action":[]})
        };
    }
    Ok(&mut dungeon["stage"]["node"][node_id])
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

fn roll(ctx: &Context<'_>, key: &str, upper: u64) -> u64 {
    let hash = crate::random::fnv1a(&[
        ctx.uid.as_bytes(), ctx.topic.as_bytes(), &ctx.now.to_le_bytes(), key.as_bytes(),
    ]);
    hash % upper.max(1)
}
