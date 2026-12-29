mod generation;

use crate::modes::sandbox::ConfigValue;
use std::collections::{BTreeMap, BTreeSet};
use anyhow::{bail, ensure, Context as _, Result};
use dtnext_rules_core::prelude::*;
use super::{append_once, economy, field, flag, list, num, raid, strings, world, Action, Context};

pub(in super::super) fn apply(ctx: &mut Context<'_>, action: Action, req: &Value) -> Result<Value> {
    match action {
        Action::RiftCreate => {
            if flag(&ctx.save["status"]["isRift"]) {
                return Ok(json!({}));
            }
            if ctx.save["riftInfo"]["reservation"].is_null() {
                let next_fixed = ctx.data["fixedRiftData"].object_entries()
                    .map(|(id, _)| id.as_str())
                    .find(|id| {
                        !strings(&ctx.save["riftInfo"]["fixFinish"]).any(|done| done == *id)
                    });
                let default = next_fixed
                    .or_else(|| ctx.data["riftConst"]["randomDungeonId"].as_str())
                    .context("陌域内容缺失")?
                    .to_string();
                reserve_rift(ctx, &default)?;
            } else {
                let game = &ctx.save["main"]["game"];
                let assessment = ctx.data["gameConst"].config_positive("daysBetweenAssessment")?;
                if num(&ctx.save["status"]["state"]) == 2
                    || (num(&game["ap"]) == 0 && num(&game["day"]) % assessment == 0)
                {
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
    let mut keys: Vec<_> = value.object_entries()
        .map(|(id, _)| id.as_str())
        .collect();
    keys.sort_unstable();
    keys
}

fn pick<'a>(keys: &[&'a str], seed: u64) -> Option<&'a str> {
    (!keys.is_empty()).then(|| keys[seed as usize % keys.len()])
}

pub(in crate::modes::sandbox::v2) fn reserve_rift(ctx: &mut Context<'_>, rift: &str) -> Result<()> {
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
    let hunt_ready = current_day > 1 && flag(&ctx.save["challenge"]["hasSettleDayDoc"]);
    ensure!(if hunt { hunt_ready } else { unlocked }, "陌域委托尚未开启");
    if random || fixed {
        let done = |id: &str| strings(&ctx.save["riftInfo"]["fixFinish"]).any(|done| done == id);
        ensure!(
            ordered_keys(&ctx.data["fixedRiftData"])
                .into_iter()
                .take_while(|&id| id != rift)
                .all(done),
            "请先完成前置固有陌域"
        );
        ensure!(
            rift != "fixed_dungeon_1" || !done(rift),
            "该固有陌域不可重复探访"
        );
    }
    let last = ctx.private["riftReservedDay"][rift].as_i64();
    let cycle = ctx.data["riftConst"].config_positive("refreshRate")?
        * ctx.data["gameConst"].config_positive("daysBetweenAssessment")?;
    ensure!(
        fixed || last.is_none_or(|day| current_day >= day.saturating_add(cycle)),
        "陌域委托仍在冷却中"
    );
    let seq = num(&ctx.private["riftSeq"])
        .max(num(&ctx.save["riftInfo"]["reservation"]["instId"]))
        .max(0)
        .saturating_add(1);
    let base = &ctx.data["mapData"];
    let (climate, terrain, enemy);
    let (map, goal, effect, subtarget, difficulty) = if fixed {
        let suffix = rift.strip_prefix("fixed_dungeon_").context("固有陌域编号无效")?;
        let map = format!("{}_rift_fixed_{suffix}", ctx.topic);
        let (goal, effect) = match suffix {
            "1" => ("wild_hunt_2", "sandbox_1_special_01"),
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
        let seed = crate::tower::tower_seed(ctx.uid, seq as u64, current_day, rift);
        climate = pick(&ordered_keys(&ctx.data["riftClimateParamData"]), seed >> 7)
            .context("陌域气候缺失")?;
        terrain = pick(&ordered_keys(&ctx.data["riftTerrainParamData"]), seed >> 17)
            .context("陌域地形缺失")?;
        enemy = pick(&ordered_keys(&ctx.data["riftEnemyParamData"]), seed >> 22)
            .context("陌域敌人配置缺失")?;
        let map_prefix = format!(
            "{}_{}_{}_",
            ctx.topic,
            if hunt { "hunt" } else { "rift" },
            generation::terrain_pool(terrain)
        );
        let keys: Vec<_> = ordered_keys(base)
            .into_iter()
            .filter(|id| id.starts_with(&map_prefix))
            .collect();
        let map = pick(&keys, seed).context("陌域地图缺失")?.to_string();
        let main: Vec<_> = ordered_keys(&ctx.data["riftMainTargetData"])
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
        let sub = if hunt {
            [
                "sandbox_1_subquest_05",
                "sandbox_1_subquest_06",
                "sandbox_1_subquest_07",
            ]
        } else {
            [
                "sandbox_1_subquest_02",
                "sandbox_1_subquest_03",
                "sandbox_1_subquest_04",
            ]
        };
        (
            map,
            goal,
            "",
            sub[(seed >> 28) as usize % sub.len()],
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
    if !fixed {
        if ctx.save["riftInfo"]["reserveTimes"][rift].is_null() {
            ctx.save["riftInfo"]["reserveTimes"][rift] = json!(1);
        }
        ctx.private["riftReservedDay"][rift] = json!(current_day);
    }
    ctx.private["riftSeq"] = json!(seq);
    Ok(())
}

fn pressure_for(data: &Value, rift: &str, difficulty: &str) -> Result<Option<i64>> {
    data["riftDifficultyData"]
        .get(difficulty)
        .filter(|row| row["riftId"] == rift)
        .map(|row| row.config_count("difficultyLevel"))
        .transpose()
}

fn set_difficulty(ctx: &mut Context<'_>, req: &Value) -> Result<()> {
    ensure!(!flag(&ctx.save["status"]["isRift"]), "陌域已经开始");
    let rift = field(&ctx.save["riftInfo"]["reservation"], "rift")?;
    let id = field(req, "difficulty")?;
    let previous = &ctx.save["riftInfo"]["difficultyLvMax"][rift];
    ensure!(
        pressure_for(ctx.data, rift, id)?
            .is_some_and(|level| level <= num(previous) + i64::from(previous.is_number())),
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

fn begin_reserved_rift(ctx: &mut Context<'_>) -> Result<()> {
    ensure!(ctx.private["battle"].is_null(), "请先完成当前战斗");
    let reservation = ctx.save["riftInfo"]["reservation"].clone();
    let team = field(&reservation, "team")?;
    ensure!(
        ctx.data["riftTeamBuffData"][team].is_array(),
        "请选择陌域战术倾向"
    );
    let level = difficulty_level(ctx)?;
    let goal = field(&reservation, "mainTarget")?;
    let (dungeon, objective) = generation::generate(ctx, &reservation, level)?;
    let main = match goal {
        "res_collection" => 60,
        "dum_hunt" => 2,
        "partner_battle" => 4,
        id if id.starts_with("defend_base_") => num(&dungeon["game"]["maxDay"]) - 1,
        _ => 1,
    };
    let sub = match reservation["subTarget"].str_or_empty() {
        "" => 0,
        "sandbox_1_subquest_02" | "sandbox_1_subquest_04" | "sandbox_1_subquest_06" => 2,
        "sandbox_1_subquest_03" => 50,
        "sandbox_1_subquest_05" => 4,
        "sandbox_1_subquest_07" => 30,
        id => bail!("未知陌域追加目标 {id}"),
    };
    let pin = objective.as_deref()
        .filter(|_| goal.starts_with("boss_hunt_") || goal.starts_with("defend_base_"))
        .map(|node| json!({"nodeId":node,"badge":4,"src":{"type":3,"id":goal}}));
    ctx.save["riftInfo"]["gameInfo"] = json!({
        "status":0, "mainProgress":[0,main], "subProgress":[0,sub], "mainFail":false, "pin":pin
    });
    ctx.save["riftInfo"]["settleInfo"] = Value::Null;
    ctx.private["riftObjective"] = json!(objective);
    ctx.private["riftLit"] = json!(lit_nodes(&dungeon));
    ctx.private["riftRare"] = dungeon["enemy"]["rareAnimal"].clone();
    ctx.private["beforeRift"] = json!({
        "state":ctx.save["status"]["state"], "usedChar":ctx.save["troop"]["usedChar"],
        "nodeRunes":ctx.save["buff"]["rune"]["node"], "extraDrink":ctx.save["cook"]["extraDrink"]
    });
    ctx.save["rift"] = dungeon;
    ctx.save["buff"]["rune"]["node"] = json!({});
    ctx.save["troop"]["usedChar"] = json!([]);
    ctx.save["status"]["isRift"] = json!(true);
    ctx.save["status"]["state"] = json!(1);
    if reservation["rift"] == ctx.data["riftConst"]["randomDungeonId"] && level >= 3 {
        let rate = ctx.save["cook"].config_count("extraDrink")?;
        ctx.save["cook"]["extraDrink"] = json!(rate * 70 / 100);
    }
    if reservation["rift"] == ctx.data["riftConst"]["huntDungeonId"] {
        ctx.mission("SandboxCreateHuntRift", 1, None)?;
    }
    Ok(())
}

fn lit_nodes(dungeon: &Value) -> BTreeSet<String> {
    dungeon["map"]["node"].object_entries()
        .filter(|(_, node)| num(&node["state"]) > 0)
        .map(|(id, _)| id.clone())
        .collect()
}

pub(super) fn extra_runes(ctx: &Context<'_>, node: &str, runes: &mut Vec<Value>) -> Result<()> {
    let reservation = &ctx.save["riftInfo"]["reservation"];
    let team = reservation["team"].str_or_empty();
    let level = num(&ctx.save["riftInfo"]["teamLv"]).clamp(1, 6);
    let pressure = difficulty_level(ctx)?;
    let hunt = reservation["rift"] == ctx.data["riftConst"]["huntDungeonId"];
    let random = reservation["rift"] == ctx.data["riftConst"]["randomDungeonId"];
    let mut candidates = (1..=level)
        .map(|lv| format!("{}_{team}_lv{lv:02}", ctx.topic))
        .collect::<Vec<_>>();
    let slot_level = if level == 5 { 4 } else { level };
    candidates.push(format!(
        "{}_rift_add_placeable_char_{slot_level}",
        ctx.topic
    ));
    if random {
        candidates
            .extend((1..=pressure).map(|lv| format!("{}_dungeon_difficulty_{lv}", ctx.topic)));
    } else if hunt {
        // The authored rune IDs represent hidden groups and effects and differ from pressure IDs.
        if pressure <= 1 {
            candidates.push(format!("{}_hunt_difficulty_0a", ctx.topic));
        }
        if pressure < 3 {
            candidates.push(format!("{}_hunt_difficulty_0", ctx.topic));
        } else {
            candidates.extend([1, 3].map(|lv| format!("{}_hunt_difficulty_{lv}", ctx.topic)));
        }
        candidates.extend((4..=pressure).map(|lv| format!("{}_hunt_difficulty_{lv}", ctx.topic)));
    }
    let effect = match reservation["effect"]
        .as_str()
        .and_then(|id| id.rsplit('_').next())
    {
        Some("02") => Some("01"),
        Some("03") => Some("02"),
        Some("04") => Some("03"),
        _ => None,
    };
    if let Some(effect) = effect {
        candidates.push(format!("{}_dungeon_specialbuff_{effect}", ctx.topic));
    }
    if let Some(enemy) = reservation["enemy"]
        .as_str()
        .and_then(|id| id.rsplit('_').next())
    {
        let enemy = if enemy == "none" { "normal" } else { enemy };
        candidates.push(format!("rift_enemy_replace_{enemy}"));
    }
    if reservation["mainTarget"]
        .as_str()
        .is_some_and(|target| target.starts_with("boss_hunt_"))
        && ctx.save["riftInfo"]["gameInfo"]["pin"]["nodeId"] == node
    {
        candidates.push(format!("{}_dungeon_bosshunt", ctx.topic));
    }
    let map_node = &ctx.save["rift"]["map"]["node"][node];
    let weather = num(&map_node["weatherLv"]);
    if let Some(zone) = map_node["zone"].as_str().filter(|_| weather > 0) {
        let climate = num(&ctx.save["rift"]["map"]["zone"][zone]["weather"]);
        if let Some(id) = ctx.data["weatherData"].object_entries()
            .find_map(|(id, row)| {
                (num(&row["weatherType"]) == climate && num(&row["weatherLevel"]) == weather)
                    .then_some(id)
            })
        {
            candidates.push(format!("{}_{id}", ctx.topic));
        }
    }
    for id in candidates
        .into_iter()
        .filter(|id| ctx.data["runeDatas"][id].is_object())
    {
        let value = json!(id);
        if !runes.contains(&value) {
            runes.push(value);
        }
    }
    Ok(())
}

fn difficulty_level(ctx: &Context<'_>) -> Result<i64> {
    let reservation = &ctx.save["riftInfo"]["reservation"];
    let rift = field(reservation, "rift")?;
    if ctx.data["fixedRiftData"][rift].is_object() {
        return Ok(0);
    }
    let id = field(reservation, "difficulty")?;
    pressure_for(ctx.data, rift, id)?.context("陌域难度配置与委托不符")
}

fn advance_progress(progress: &mut Value, count: i64) {
    let max = num(&progress[1]);
    if max > 0 {
        progress[0] = json!(num(&progress[0]).saturating_add(count.max(0)).min(max));
    }
}

const PARTNER: &str = "ra_partner";

pub(super) fn spawn_partner(ctx: &mut Context<'_>, node: &str, battle: &str) -> Result<()> {
    if ctx.save["riftInfo"]["reservation"]["mainTarget"] != "partner_battle" {
        return Ok(());
    }
    let groups = ctx.data["rushEnemyData"]["rushEnemyGroupConfigs"]
        .object_values()
        .flat_map(list)
        .filter(|row| row["enemyGroupKey"].as_str().is_some_and(|id| id.ends_with("_ally")))
        .collect::<Vec<_>>();
    ensure!(!groups.is_empty(), "纵兽出击缺少友方异兽编组");
    // 原包区分普通和闪光友方编组，无此目标的实测分布，按编组等权。
    let seed = crate::tower::tower_seed(battle, 0, 0, node);
    let group = groups[seed as usize % groups.len()];
    let enemy = field(&group["enemy"][0], "enemyKey")?;
    ctx.save["rift"]["enemy"]["rareAnimal"][PARTNER] = json!({
        "rareAnimalType":3, "enemyId":enemy, "enemyGroupKey":group["enemyGroupKey"],
        "day":0, "path":[node], "badge":0, "src":{"type":3,"id":"partner_battle"},
        "extra":{"hpRatio":10000,"found":true}
    });
    Ok(())
}

fn take_partner(ctx: &mut Context<'_>) -> Option<Value> {
    ctx.save["rift"]["enemy"]["rareAnimal"].as_object_mut()?.remove(PARTNER)
}

pub(super) fn advance_day(ctx: &mut Context<'_>) {
    let _ = take_partner(ctx);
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
        if achieved(&game["mainProgress"]) {
            game["pin"] = Value::Null;
        }
    }
    if max > 0 && day > max {
        game["status"] = json!(1);
    }
    if ctx.save["riftInfo"]["reservation"]["effect"] == "sandbox_1_special_05" {
        ctx.save["troop"]["usedChar"] = ctx.private["riftFatigue"]
            .as_array()
            .map_or_else(|| json!([]), |chars| json!(chars));
        ctx.private["riftFatigue"] = Value::Null;
    }
}

pub(super) fn battle_progress(
    ctx: &mut Context<'_>,
    node: &str,
    output: &Value,
    kills: i64,
    hunt: &super::settlement::Hunt,
    rewards: &BTreeMap<String, i64>,
    bosses: &[String],
    raids: &raid::Outcome,
    base_lost: bool,
) {
    let reservation = ctx.save["riftInfo"]["reservation"].clone();
    let goal = reservation["mainTarget"].str_or_empty();
    let sub = reservation["subTarget"].str_or_empty();
    let partner = take_partner(ctx);
    if base_lost {
        let game = &mut ctx.save["riftInfo"]["gameInfo"];
        game["mainFail"] = json!(true);
        game["status"] = json!(1);
        return;
    }
    let at_pin = ctx.private["riftObjective"] == node
        || ctx.save["riftInfo"]["gameInfo"]["pin"]["nodeId"] == node;
    if reservation["effect"] == "sandbox_1_special_05" {
        let operators = ctx.private["battle"]["operators"].clone();
        for id in list(&operators) {
            append_once(&mut ctx.private["riftFatigue"], id.clone());
        }
    }
    let progress = if goal.starts_with("boss_hunt_") {
        let key = ctx.data["riftMainTargetData"][goal]["questIconId"].str_or_empty();
        let done = |suffix: &str| {
            bosses.iter().any(|id| id.ends_with(suffix))
                || list(&ctx.save["rift"]["stage"]["node"][node]["cave"])
                    .iter()
                    .any(|enemy| {
                        num(&enemy["hpRatio"]) == 0
                            && enemy["key"].as_str().is_some_and(|id| id.ends_with(suffix))
                    })
        };
        i64::from(
            at_pin
                && key.rsplit_once('_').is_some_and(|(_, suffix)| done(suffix))
                && (goal != "boss_hunt_10" || done("xbbtl")),
        )
    } else if goal == "wild_hunt_1" {
        hunt.defeated_deer
    } else if goal == "wild_hunt_2" {
        hunt.defeated_turtles
    } else if goal == "prey_hunt_1" {
        hunt.defeated_beasts + hunt.caught_beasts
    } else if goal == "dum_hunt" {
        hunt.caught_packbeasts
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
        let alive = partner.is_some_and(|animal| animal["path"][0] == node)
            && !strings(&output["huntedUniEnemies"]).any(|id| id == PARTNER)
            && output["uniEnemyDeathDetail"][PARTNER].is_null()
            && output["uniEnemyStatus"][PARTNER]["hpRatio"].as_i64().is_none_or(|hp| hp > 0);
        if alive { raids.cleared } else { 0 }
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
    let sub_progress = match sub {
        "sandbox_1_subquest_02" | "sandbox_1_subquest_06" => hunt.captured,
        "sandbox_1_subquest_03" | "sandbox_1_subquest_07" => kills,
        "sandbox_1_subquest_04" => {
            let mut count = 0;
            for rune in strings(&ctx.save["buff"]["rune"]["node"][node]) {
                if rune.starts_with("node_upgrade_") {
                    let key = json!([node, rune]);
                    if append_once(&mut ctx.private["riftUpgrades"], key) {
                        count += 1;
                    }
                }
            }
            count
        }
        "sandbox_1_subquest_05" => {
            let prior: BTreeSet<_> = strings(&ctx.private["riftLit"])
                .map(str::to_owned)
                .collect();
            let current = lit_nodes(&ctx.save["rift"]);
            let count = current.difference(&prior).count() as i64;
            ctx.private["riftLit"] = json!(current);
            count
        }
        _ => 0,
    };
    let game = &mut ctx.save["riftInfo"]["gameInfo"];
    advance_progress(&mut game["mainProgress"], progress);
    advance_progress(&mut game["subProgress"], sub_progress);
    if achieved(&game["mainProgress"]) {
        game["pin"] = Value::Null;
    }
    if goal == "prey_hunt_1" {
        let lit = lit_nodes(&ctx.save["rift"]);
        if let Some(animals) = ctx.save["rift"]["enemy"]["rareAnimal"].as_object_mut() {
            for animal in animals.values_mut() {
                if animal["path"][0].as_str().is_some_and(|id| lit.contains(id)) {
                    animal["extra"]["found"] = json!(true);
                }
            }
        }
        generation::move_hunt_targets(ctx, node, &output["uniEnemyStatus"]);
    }
}

fn achieved(progress: &Value) -> bool {
    num(&progress[1]) > 0 && num(&progress[0]) >= num(&progress[1])
}

fn settle(ctx: &mut Context<'_>) -> Result<()> {
    if ctx.save["riftInfo"]["settleInfo"].is_object() {
        return Ok(());
    }
    ensure!(flag(&ctx.save["status"]["isRift"]), "当前不在陌域探访");
    ensure!(ctx.private["battle"].is_null(), "请先完成当前战斗");
    let info = &ctx.save["riftInfo"];
    let game = &info["gameInfo"];
    let success = !flag(&game["mainFail"]) && achieved(&game["mainProgress"]);
    let secondary = achieved(&game["subProgress"]);
    let reservation = info["reservation"].clone();
    let rift = field(&reservation, "rift")?;
    let level = difficulty_level(ctx)?;
    let fixed = ctx.data["fixedRiftData"][rift].is_object();
    ensure!((0..=7).contains(&level), "陌域报酬未配置压力等级 {level}");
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
        ctx.record_rift_clear()?;
        economy::refresh_upgrade_progress(ctx)?;
    }
    world::record_rift(ctx, score);
    let map = ctx.save["rift"]["game"]["mapId"].str_or_empty();
    let center = ctx.data["mapData"][map]["centerNodeId"].str_or_empty();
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
    let main_map = ctx.save["main"]["game"]["mapId"].str_or_empty();
    let main_port = ctx.data["mapData"][main_map]["monthModeNodeId"].str_or_empty();
    let rift_map = ctx.save["rift"]["game"]["mapId"].str_or_empty();
    let rift_port = ctx.data["mapData"][rift_map]["centerNodeId"].str_or_empty();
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
    if ctx.private["beforeRift"]["nodeRunes"].is_object() {
        ctx.save["buff"]["rune"]["node"] = ctx.private["beforeRift"]["nodeRunes"].clone();
    }
    if ctx.private["beforeRift"]["extraDrink"].is_number() {
        ctx.save["cook"]["extraDrink"] = ctx.private["beforeRift"]["extraDrink"].clone();
    }
    for key in [
        "riftObjective",
        "riftLit",
        "riftRare",
        "riftUpgrades",
        "riftFatigue",
    ] {
        ctx.private[key] = Value::Null;
    }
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
            let (material, count) = [
                ("wood", 10),
                ("wood", 16),
                ("stone", 10),
                ("stone", 12),
                ("stone", 14),
                ("iron", 8),
                ("iron", 9),
                ("iron", 10),
            ][level as usize];
            main.push(item(material, count));
        } else {
            main.push(item("gold", if level == 0 { 25 } else { 30 + level * 10 }));
        }
        if secondary {
            sub.push(item("gold", (40 + level * 10).min(100)));
        }
    } else {
        if win {
            main.extend([
                item("dimensioncoin", (16 + 4 * level).min(40)),
                item("diamond", [1, 2, 2, 2, 3, 3, 4, 4][level as usize]),
                item("condiment", [1, 2, 3, 3, 3, 3, 4, 4][level as usize]),
            ]);
        } else {
            main.push(item("gold", (40 + level * 10).min(100)));
        }
        let food = match (win, level) {
            (true, 2) => Some(("crab", 3)),
            (true, 3 | 4) => Some(("venison", 3)),
            (true, 5) => Some(("beef", 3)),
            (true, 6 | 7) => Some(("supermeat", 1)),
            (false, 3 | 4) => Some(("crab", 2)),
            (false, 5) => Some(("venison", 2)),
            (false, 6 | 7) => Some(("beef", 2)),
            _ => None,
        };
        if let Some((id, count)) = food {
            main.push(item(id, count));
        }
        if secondary {
            sub.push(item("dimensioncoin", (4 + level).min(10)));
        }
    }
    if !fixed {
        let base = [960, 1200, 1440, 1680, 1920, 2160, 1920, 2400][level as usize];
        score = i64::from(win) * base + i64::from(secondary) * (base / 4);
        if win {
            let reservation = &ctx.save["riftInfo"]["reservation"];
            let key = format!("{}.{}", ctx.topic, reservation["difficulty"].str_or_empty());
            let seed = crate::tower::tower_seed(ctx.uid, num(&reservation["instId"]) as u64, level, &key);
            if let Some(items) = crate::battle::drop_patterns::mode_bundle(
                ctx.package, "sandbox.rift", &key, seed,
            ) {
                main = items.to_vec();
            } else if dtnext_rules_drops::allow_estimates(ctx.package) {
                super::rewards::rift(ctx.topic, &mut main, hunt, level, seed);
            }
        }
    }
    (main, sub, score)
}
