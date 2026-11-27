use std::collections::BTreeMap;

use anyhow::{Context as _, Result, bail, ensure};
use serde_json::{Value, json};

use super::{Action, Context, append_once, economy, field, flag, list, num, raid, strings, world};

pub(super) fn apply(ctx: &mut Context<'_>, action: Action, req: &Value) -> Result<Value> {
    match action {
        Action::RiftCreate => {
            if flag(&ctx.save["status"]["isRift"]) {
                return Ok(json!({}));
            }
            if ctx.save["riftInfo"]["reservation"].is_null() {
                let next_fixed = ctx.data["fixedRiftData"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .map(|(id, _)| id.as_str())
                    .find(|id| {
                        !strings(&ctx.save["riftInfo"]["fixFinish"]).any(|done| done == *id)
                    });
                let default = next_fixed
                    .or_else(|| ctx.data["riftConst"]["randomDungeonId"].as_str())
                    .context("陌域内容缺失")?
                    .to_string();
                reserve_rift(ctx, &default)?;
            } else if num(&ctx.save["status"]["state"]) == 2 {
                begin_reserved_rift(ctx)?;
            } else if num(&ctx.save["main"]["game"]["ap"]) == 0 {
                let assessment = num(&ctx.data["gameConst"]["daysBetweenAssessment"]).max(1);
                if num(&ctx.save["main"]["game"]["day"]) % assessment == 0 {
                    begin_reserved_rift(ctx)?;
                }
            }
        }
        Action::RiftSetDifficulty => set_difficulty(ctx, req)?,
        Action::RiftSetTeam => set_team(ctx, req)?,
        Action::RiftSettle => settle(ctx)?,
        Action::RiftClose => close(ctx)?,
        _ => bail!("无此陌域操作"),
    }
    Ok(json!({}))
}

fn ordered_keys(value: &Value) -> Vec<&str> {
    let mut keys: Vec<_> = value
        .as_object()
        .into_iter()
        .flatten()
        .map(|(id, _)| id.as_str())
        .collect();
    keys.sort_unstable();
    keys
}

fn pick<'a>(keys: &[&'a str], seed: u64) -> Option<&'a str> {
    (!keys.is_empty()).then(|| keys[seed as usize % keys.len()])
}

pub(in crate::sandbox_v2) fn reserve_rift(ctx: &mut Context<'_>, rift: &str) -> Result<()> {
    ensure!(
        num(&ctx.save["status"]["state"]) == 1
            && !flag(&ctx.save["status"]["isRift"])
            && !flag(&ctx.save["status"]["isChallenge"]),
        "当前不能接取陌域委托"
    );
    let fixed = ctx.data["fixedRiftData"][rift].is_object();
    let hunt = ctx.data["riftConst"]["huntDungeonId"] == rift;
    let random = ctx.data["riftConst"]["randomDungeonId"] == rift;
    ensure!(fixed || hunt || random, "陌域编号无效");
    if ctx.save["riftInfo"]["reservation"]["rift"] == rift {
        return Ok(());
    }
    let current_day = num(&ctx.save["main"]["game"]["day"]);
    let unlocked = flag(&ctx.save["riftInfo"]["isUnlocked"]);
    ensure!(
        unlocked || hunt && flag(&ctx.save["challenge"]["hasSettleDayDoc"]),
        "陌域委托尚未开启"
    );
    if random {
        ensure!(
            ordered_keys(&ctx.data["fixedRiftData"])
                .iter()
                .all(|id| strings(&ctx.save["riftInfo"]["fixFinish"]).any(|done| done == *id)),
            "请先完成固有陌域"
        );
    }
    let last = ctx.save["riftInfo"]["reserveTimes"][rift].as_i64();
    let cycle = num(&ctx.data["gameConst"]["daysBetweenAssessment"]).max(1);
    ensure!(
        fixed || last.is_none_or(|day| current_day >= day.saturating_add(cycle)),
        "陌域委托仍在冷却中"
    );
    let seq = num(&ctx.private["riftSeq"]).max(0).saturating_add(1);
    let seed = crate::tower::tower_seed(ctx.uid, seq as u64, current_day, rift);
    let base = &ctx.data["mapData"];
    let mut climate =
        pick(&ordered_keys(&ctx.data["riftClimateParamData"]), seed >> 7).unwrap_or_default();
    let mut terrain =
        pick(&ordered_keys(&ctx.data["riftTerrainParamData"]), seed >> 17).unwrap_or_default();
    let mut enemy =
        pick(&ordered_keys(&ctx.data["riftEnemyParamData"]), seed >> 22).unwrap_or_default();
    let (map, goal, effect, subtarget, difficulty) = if fixed {
        let suffix = rift.rsplit('_').next().context("固有陌域编号无效")?;
        let map = format!("{}_rift_fixed_{suffix}", ctx.topic);
        let (goal, effect) = match suffix {
            "1" => ("wild_hunt_2", ""),
            "2" => ("defend_base_2", "sandbox_1_special_02"),
            "3" => ("thief_cap_1", "sandbox_1_special_03"),
            "4" => ("miner_convoy_1", "sandbox_1_special_04"),
            "5" => ("boss_hunt_7", "sandbox_1_special_05"),
            _ => bail!("固有陌域目标缺失"),
        };
        climate = match suffix {
            "2" | "4" => "sandbox_1_climate_02",
            "5" => "sandbox_1_climate_03",
            _ => "sandbox_1_climate_01",
        };
        terrain = "sandbox_1_landscape_01";
        enemy = "sandbox_1_enemy_none";
        (map, goal, effect, "", "")
    } else {
        let map_prefix = format!("{}_{}", ctx.topic, if hunt { "hunt_" } else { "rift_" });
        let keys: Vec<_> = ordered_keys(base)
            .into_iter()
            .filter(|id| id.starts_with(&map_prefix) && !id.contains("fixed"))
            .collect();
        let map = pick(&keys, seed).context("陌域地图缺失")?.to_string();
        let main = ordered_keys(&ctx.data["riftMainTargetData"]);
        let main: Vec<_> = main
            .into_iter()
            .filter(|id| {
                if hunt {
                    matches!(
                        *id,
                        "prey_hunt_1" | "res_collection" | "dum_hunt" | "partner_battle"
                    )
                } else {
                    id.starts_with("boss_hunt_")
                        || id.starts_with("wild_hunt_")
                        || id.starts_with("hostage_rescue_")
                }
            })
            .collect();
        let goal = pick(&main, seed >> 11).context("陌域目标缺失")?;
        let sub: &[&str] = if hunt {
            &[
                "sandbox_1_subquest_05",
                "sandbox_1_subquest_06",
                "sandbox_1_subquest_07",
            ]
        } else {
            &[
                "sandbox_1_subquest_02",
                "sandbox_1_subquest_03",
                "sandbox_1_subquest_04",
            ]
        };
        (
            map,
            goal,
            "",
            pick(sub, seed >> 28).unwrap_or_default(),
            if hunt {
                "hunt_difficulty_0"
            } else {
                "difficulty_0"
            },
        )
    };
    ensure!(base[&map].is_object(), "陌域地图缺失");
    ctx.save["riftInfo"]["reservation"] = json!({"instId": seq, "rift": rift, "mainTarget": goal, "subTarget": subtarget,
        "climate": climate, "terrain": terrain, "map": map, "enemy": enemy, "effect": effect, "difficulty": difficulty, "team": ""});
    ctx.save["riftInfo"]["reserveTimes"][rift] = json!(current_day);
    ctx.private["riftSeq"] = json!(seq);
    Ok(())
}

fn set_difficulty(ctx: &mut Context<'_>, req: &Value) -> Result<()> {
    ensure!(!flag(&ctx.save["status"]["isRift"]), "陌域已经开始");
    let rift = field(&ctx.save["riftInfo"]["reservation"], "rift")?;
    let id = field(req, "difficulty")?;
    let row = &ctx.data["riftDifficultyData"][id];
    let previous = num(&ctx.save["riftInfo"]["difficultyLvMax"][rift]);
    let achieved = ctx.save["riftInfo"]["difficultyLvMax"][rift].is_number();
    ensure!(
        row["riftId"] == rift && num(&row["difficultyLevel"]) <= previous + i64::from(achieved),
        "陌域环境压力尚未解锁"
    );
    ctx.save["riftInfo"]["reservation"]["difficulty"] = json!(id);
    Ok(())
}

fn set_team(ctx: &mut Context<'_>, req: &Value) -> Result<()> {
    ensure!(
        !flag(&ctx.save["status"]["isRift"]) && ctx.save["riftInfo"]["reservation"].is_object(),
        "没有待开启的陌域委托"
    );
    let id = field(req, "team")?;
    ensure!(ctx.data["riftTeamBuffData"][id].is_array(), "陌域小队无效");
    ctx.save["riftInfo"]["reservation"]["team"] = json!(id);
    Ok(())
}

fn begin_reserved_rift(ctx: &mut Context<'_>) -> Result<bool> {
    if flag(&ctx.save["status"]["isRift"]) || ctx.save["riftInfo"]["reservation"].is_null() {
        return Ok(false);
    }
    let reservation = ctx.save["riftInfo"]["reservation"].clone();
    let map_id = field(&reservation, "map")?;
    let target = field(&reservation, "mainTarget")?;
    let max_day = num(&ctx.data["riftMainTargetData"][target]["targetDayCount"]).max(1);
    let ap = num(&ctx.save["main"]["game"]["maxAp"]).max(1);
    let mut dungeon = world::dungeon(ctx, map_id, 1, ap, max_day)?;
    let center = field(&ctx.data["mapData"][map_id], "centerNodeId")?;
    let port = ctx.data["mapData"][ctx.data["gameConst"]["mainMapId"]
        .as_str()
        .unwrap_or_default()]["monthModeNodeId"]
        .as_str()
        .unwrap_or_default();
    if let Some(stage_id) = ctx.save["main"]["map"]["node"][port]["stageId"].as_str() {
        dungeon["map"]["node"][center]["stageId"] = json!(stage_id);
        dungeon["stage"]["node"][center]["id"] = json!(stage_id);
    }
    for key in ["port", "building"] {
        let value = &ctx.save["main"]["stage"]["node"][port][key];
        if value.is_array() {
            dungeon["stage"]["node"][center][key] = value.clone();
        }
    }
    let pin = dungeon["map"]["node"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(id, row)| id.as_str() != center && num(&row["relate"]["depth"]) <= max_day)
        .max_by_key(|(_, row)| num(&row["relate"]["depth"]))
        .map(|(id, _)| id.as_str())
        .unwrap_or(center)
        .to_string();
    prepare_objective(ctx.data, &mut dungeon, &pin, target);
    let goal = if target.starts_with("defend_base_") {
        max_day - 1
    } else if target == "res_collection" {
        60
    } else if target == "dum_hunt" {
        2
    } else if target == "partner_battle" {
        4
    } else {
        1
    };
    let sub = match reservation["subTarget"].as_str().unwrap_or_default() {
        "sandbox_1_subquest_03" => 50,
        "sandbox_1_subquest_05" => 4,
        "sandbox_1_subquest_07" => 30,
        "" => 0,
        _ => 2,
    };
    ctx.save["riftInfo"]["gameInfo"] = json!({"status":0, "mainProgress":[0,goal], "subProgress":[0,sub],
        "mainFail":false,"pin":{"nodeId":pin,"badge":2,"src":{"type":2,"id":reservation["rift"]}}});
    ctx.save["rift"] = dungeon;
    ctx.save["riftInfo"]["settleInfo"] = Value::Null;
    ctx.private["beforeRift"] =
        json!({"state": ctx.save["status"]["state"], "usedChar": ctx.save["troop"]["usedChar"]});
    ctx.save["status"]["isRift"] = json!(true);
    ctx.save["status"]["state"] = json!(1);
    ctx.save["troop"]["usedChar"] = json!([]);
    ctx.private["battle"] = Value::Null;
    if reservation["rift"] == ctx.data["riftConst"]["huntDungeonId"] {
        ctx.mission("SandboxCreateHuntRift", 1, None)?;
    }
    Ok(true)
}

fn prepare_objective(data: &Value, dungeon: &mut Value, pin: &str, target: &str) {
    if let Some(index) = target
        .strip_prefix("hostage_rescue_")
        .and_then(|suffix| suffix.parse::<u8>().ok())
    {
        let id = format!("npc_rift_trsrhuntr{index:02}");
        if data["npcData"][&id].is_object() {
            dungeon["npc"]["node"][pin] = json!([{"id":id,"instId":1,"type":0,"enable":true,
                "day":-1,"dialog":{"2":{}},"badge":2,"src":{"type":2,"id":target}}]);
        }
    }
    let group_id = match target {
        "wild_hunt_1" => "deer_god",
        "wild_hunt_2" => "turtle_god",
        "prey_hunt_1" => "xbcas_prey",
        _ if target.starts_with("miner_convoy_") => "messenger_group",
        _ => "",
    };
    if let Some(group) = raid::group(data, group_id) {
        let kind = match target {
            "wild_hunt_1" => 0,
            "wild_hunt_2" => 1,
            "prey_hunt_1" => 3,
            _ => 2,
        };
        let enemy_id = &group["enemy"][0]["enemyKey"];
        dungeon["enemy"]["rareAnimal"]["ra_1"] = json!({"rareAnimalType":kind,"enemyId":enemy_id,
            "enemyGroupKey":group_id,"day":0,"path":[pin],"badge":0,"src":{"type":2,"id":target}});
    }
    let stage_suffix = match target {
        "boss_hunt_1" => "82",
        "boss_hunt_2" => "21",
        "boss_hunt_3" => "22",
        "boss_hunt_5" => "84",
        "boss_hunt_6" => "23",
        "boss_hunt_7" => "19",
        "boss_hunt_8" => "18",
        "boss_hunt_9" => "83",
        "boss_hunt_10" => "20",
        _ => return,
    };
    let stage_id = format!("sandbox_1_{stage_suffix}");
    if data["stageData"][&stage_id].is_object() {
        dungeon["map"]["node"][pin]["stageId"] = json!(stage_id);
        dungeon["map"]["node"][pin]["type"] = json!(7);
        dungeon["stage"]["node"][pin]["id"] = json!(stage_id);
    }
}

pub(super) fn extra_runes(ctx: &Context<'_>, runes: &mut Vec<Value>) {
    let reservation = &ctx.save["riftInfo"]["reservation"];
    let team = reservation["team"].as_str().unwrap_or_default();
    let level = num(&ctx.save["riftInfo"]["teamLv"]).clamp(0, 6);
    let pressure = difficulty_level(ctx);
    let hunt = reservation["rift"] == ctx.data["riftConst"]["huntDungeonId"];
    let pressure_prefix = if hunt {
        "hunt_difficulty"
    } else {
        "dungeon_difficulty"
    };
    let candidates = (1..=level)
        .map(|lv| format!("{}_{team}_lv{lv:02}", ctx.topic))
        .chain(
            (if hunt { 0 } else { 1 }..=pressure)
                .map(|lv| format!("{}_{pressure_prefix}_{lv}", ctx.topic)),
        )
        .chain(std::iter::once(format!(
            "{}_rift_add_placeable_char_{level}",
            ctx.topic
        )))
        .chain(
            reservation["enemy"]
                .as_str()
                .and_then(|id| id.rsplit('_').next())
                .map(|short| {
                    format!(
                        "rift_enemy_replace_{}",
                        if short == "none" { "normal" } else { short }
                    )
                }),
        );
    for id in candidates.filter(|id| ctx.data["runeDatas"][id].is_object()) {
        runes.push(json!(id));
    }
}

fn difficulty_level(ctx: &Context<'_>) -> i64 {
    let id = ctx.save["riftInfo"]["reservation"]["difficulty"]
        .as_str()
        .unwrap_or_default();
    num(&ctx.data["riftDifficultyData"][id]["difficultyLevel"]).clamp(0, 7)
}

fn advance_progress(progress: &mut Value, count: i64) {
    let max = num(&progress[1]);
    if max > 0 {
        progress[0] = json!(num(&progress[0]).saturating_add(count.max(0)).min(max));
    }
}

pub(super) fn advance_day(ctx: &mut Context<'_>) {
    let day = num(&ctx.save["rift"]["game"]["day"]);
    let max = num(&ctx.save["rift"]["game"]["maxDay"]);
    let defend = ctx.save["riftInfo"]["reservation"]["mainTarget"]
        .as_str()
        .is_some_and(|target| target.starts_with("defend_base_"));
    let game = &mut ctx.save["riftInfo"]["gameInfo"];
    if num(&game["status"]) != 0 {
        return;
    }
    if defend {
        advance_progress(&mut game["mainProgress"], 1);
    }
    if max > 0 && day > max {
        game["status"] = json!(1);
    }
}

pub(super) fn battle_progress(
    ctx: &mut Context<'_>,
    node: &str,
    output: &Value,
    kills: i64,
    captured: i64,
    rewards: &BTreeMap<String, i64>,
    bosses: &[String],
    raids: &raid::Outcome,
    base_lost: bool,
) {
    let reservation = ctx.save["riftInfo"]["reservation"].clone();
    let goal = reservation["mainTarget"].as_str().unwrap_or_default();
    let sub = reservation["subTarget"].as_str().unwrap_or_default();
    let stage_explored = flag(&ctx.save["rift"]["stage"]["node"][node]["state"]);
    let game = &mut ctx.save["riftInfo"]["gameInfo"];
    if base_lost {
        game["mainFail"] = json!(true);
        game["status"] = json!(1);
        return;
    }
    let at_pin = game["pin"]["nodeId"] == node;
    let progress = if goal.starts_with("boss_hunt_") {
        let key = ctx.data["riftMainTargetData"][goal]["questIconId"]
            .as_str()
            .unwrap_or_default();
        i64::from(
            at_pin
                && bosses.iter().any(|id| {
                    key.rsplit_once('_')
                        .is_some_and(|(_, suffix)| id.ends_with(suffix))
                }),
        )
    } else if goal.starts_with("wild_hunt_") || goal == "prey_hunt_1" || goal == "dum_hunt" {
        captured
    } else if goal.starts_with("miner_convoy_") {
        list(&output["messengerReachExitUids"]).len() as i64
    } else if goal.starts_with("thief_cap_") {
        i64::from(raids.thief_cleared)
    } else if goal.starts_with("hostage_rescue_") {
        i64::from(
            at_pin
                && list(&output["npcOutput"]).iter().any(|npc| {
                    npc["npcId"]
                        .as_str()
                        .is_some_and(|id| id.starts_with("npc_rift_trsrhuntr"))
                        && flag(&npc["isFinished"])
                }),
        )
    } else if goal == "partner_battle" {
        raids.cleared
    } else if goal == "res_collection" {
        rewards
            .iter()
            .filter(|(id, _)| {
                ["_wood", "_stone", "_iron", "_diamond"]
                    .iter()
                    .any(|suffix| id.ends_with(suffix))
            })
            .map(|(_, count)| count)
            .sum()
    } else {
        0
    };
    advance_progress(&mut game["mainProgress"], progress);
    let sub_progress = match sub {
        "sandbox_1_subquest_02" | "sandbox_1_subquest_06" => captured,
        "sandbox_1_subquest_03" | "sandbox_1_subquest_07" => kills,
        "sandbox_1_subquest_04" => i64::from(!list(&output["placedItems"]).is_empty()),
        "sandbox_1_subquest_05" => i64::from(stage_explored),
        _ => 0,
    };
    advance_progress(&mut game["subProgress"], sub_progress);
}

fn achieved(progress: &Value) -> bool {
    num(&progress[1]) > 0 && num(&progress[0]) >= num(&progress[1])
}

fn settle(ctx: &mut Context<'_>) -> Result<()> {
    if ctx.save["riftInfo"]["settleInfo"].is_object() {
        return Ok(());
    }
    ensure!(flag(&ctx.save["status"]["isRift"]), "当前不在陌域探访");
    let info = &ctx.save["riftInfo"];
    let game = &info["gameInfo"];
    let success = !flag(&game["mainFail"]) && achieved(&game["mainProgress"]);
    let secondary = achieved(&game["subProgress"]);
    let reservation = info["reservation"].clone();
    let rift = field(&reservation, "rift")?;
    let level = difficulty_level(ctx);
    let fixed = ctx.data["fixedRiftData"][rift].is_object();
    let hunt = reservation["rift"] == ctx.data["riftConst"]["huntDungeonId"];
    let first = !strings(&info["fixFinish"]).any(|id| id == rift);
    let (main_items, bonus_items, score) =
        rewards(ctx, rift, level, success, secondary, fixed, hunt, first);
    for (id, count) in main_items.iter().chain(&bonus_items) {
        economy::change_item(ctx, id, *count)?;
    }
    if success {
        if fixed {
            append_once(&mut ctx.save["riftInfo"]["fixFinish"], json!(rift));
            let count = list(&ctx.save["riftInfo"]["fixFinish"]).len() as i64;
            economy::record_achievement(ctx, "achieve_3_15", count, 5);
        } else {
            let max = &mut ctx.save["riftInfo"]["difficultyLvMax"][rift];
            *max = json!(num(max).max(level));
            if hunt {
                if level >= 7 {
                    economy::record_achievement(ctx, "achieve_3_32", 1, 1);
                }
            } else {
                economy::record_achievement(ctx, "achieve_3_16", 1, 1);
                if level >= 6 {
                    economy::record_achievement(ctx, "achieve_3_17", 1, 1);
                }
            }
        }
        ctx.record_rift_clear();
        economy::refresh_upgrade_progress(ctx)?;
    }
    world::record_rift(ctx, score);
    let map = ctx.save["rift"]["game"]["mapId"]
        .as_str()
        .unwrap_or_default();
    let center = ctx.data["mapData"][map]["centerNodeId"]
        .as_str()
        .unwrap_or_default();
    let hp = ctx.save["rift"]["stage"]["node"][center]["port"]
        .get(0)
        .and_then(|v| v["hpRatio"].as_i64())
        .unwrap_or(10_000);
    let make = |items: &[(String, i64)]| -> Vec<Value> {
        items
            .iter()
            .map(|(id, count)| json!({"id":id,"count":count}))
            .collect()
    };
    ctx.save["riftInfo"]["settleInfo"] =
        json!({"reward":{"main":make(&main_items),"sub":make(&bonus_items)},"portHp":hp});
    ctx.save["riftInfo"]["gameInfo"]["status"] = json!(1);
    ctx.private["battle"] = Value::Null;
    Ok(())
}

fn close(ctx: &mut Context<'_>) -> Result<()> {
    if !flag(&ctx.save["status"]["isRift"]) {
        return Ok(());
    }
    settle(ctx)?;
    let main_map = ctx.save["main"]["game"]["mapId"]
        .as_str()
        .unwrap_or_default();
    let main_port = ctx.data["mapData"][main_map]["monthModeNodeId"]
        .as_str()
        .unwrap_or_default();
    let rift_map = ctx.save["rift"]["game"]["mapId"]
        .as_str()
        .unwrap_or_default();
    let rift_port = ctx.data["mapData"][rift_map]["centerNodeId"]
        .as_str()
        .unwrap_or_default();
    if !main_port.is_empty() && !rift_port.is_empty() {
        for key in ["building", "port"] {
            let state = ctx.save["rift"]["stage"]["node"][rift_port][key].clone();
            if state.is_array() {
                ctx.save["main"]["stage"]["node"][main_port][key] = state;
            }
        }
    }
    ctx.save["rift"] = Value::Null;
    for key in ["reservation", "gameInfo", "settleInfo"] {
        ctx.save["riftInfo"][key] = Value::Null;
    }
    ctx.save["status"]["isRift"] = json!(false);
    ctx.save["status"]["state"] = json!(ctx.private["beforeRift"]["state"].as_i64().unwrap_or(1));
    ctx.save["troop"]["usedChar"] = ctx.private["beforeRift"]["usedChar"]
        .as_array()
        .map_or_else(|| json!([]), |ids| json!(ids));
    ctx.private["beforeRift"] = Value::Null;
    economy::refresh_building_runes(ctx);
    Ok(())
}

type RewardList = Vec<(String, i64)>;

fn rewards(
    ctx: &Context<'_>,
    rift: &str,
    level: i64,
    win: bool,
    secondary: bool,
    fixed: bool,
    hunt: bool,
    first: bool,
) -> (RewardList, RewardList, i64) {
    let mut main = Vec::new();
    let mut sub = Vec::new();
    let mut score = 0;
    let item = |suffix, amount| (format!("{}_{suffix}", ctx.topic), amount);
    if fixed {
        let n = rift
            .rsplit('_')
            .next()
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(1)
            .clamp(1, 5)
            - 1;
        if win {
            score = [1000, 1500, 2000, 2000, 2500][n];
            if first {
                main.extend([
                    item("dimensioncoin", [10, 15, 20, 25, 35][n]),
                    item("gold", [100, 150, 200, 250, 350][n]),
                    item("condiment", if n < 2 { 1 } else { 2 }),
                ]);
                if n >= 2 {
                    main.push(item("diamond", n as i64 - 1));
                }
            }
        }
    } else if hunt {
        if win {
            main.push(item("preserve", [1, 1, 1, 2, 2, 3, 3, 4][level as usize]));
            main.push(item(
                if level <= 1 {
                    "wood"
                } else if level <= 4 {
                    "stone"
                } else {
                    "iron"
                },
                10 + level * 2,
            ));
        } else {
            main.push(item("gold", if level == 0 { 25 } else { 30 + level * 10 }));
        }
        if secondary {
            sub.push(item("gold", 40 + level * 10));
        }
    } else {
        if win {
            main.extend([
                item("dimensioncoin", (16 + 4 * level).min(40)),
                item("diamond", [1, 2, 2, 2, 3, 3, 4, 4][level as usize]),
                item("condiment", [1, 2, 3, 3, 3, 3, 4, 4][level as usize]),
            ]);
        } else {
            main.push(item("gold", 40 + level * 10));
        }
        if secondary {
            sub.push(item("dimensioncoin", (4 + level).min(10)));
        }
    }
    if !fixed {
        let base = if !hunt && level == 6 {
            1920
        } else {
            960 + 240 * level
        };
        score = i64::from(win) * base + i64::from(secondary) * (base / 4);
    }
    (main, sub, score)
}
