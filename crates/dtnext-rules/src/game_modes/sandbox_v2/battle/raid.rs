use std::collections::{BTreeMap, VecDeque};

use anyhow::{Context as _, Result};
use dtnext_data::Package;
use serde_json::{Value, json};

use super::{Context, append_once, economy, field, flag, list, num, object_mut, strings, world};

const RUSH_TYPE: &str = "enum__Torappu_SandboxV2EnemyRushType";

pub(super) fn rush_value(package: &Package, name: &str) -> Result<i64> {
    package.enum_value(RUSH_TYPE, name)
        .with_context(|| format!("缺少敌袭类型 {name}"))
}

struct RushKind<'a> {
    name: &'a str,
    value: i64,
}

impl<'a> RushKind<'a> {
    fn named(package: &Package, name: &'a str) -> Result<Self> {
        let value = rush_value(package, name)?;
        Ok(Self { name, value })
    }

    fn read(package: &'a Package, raid: &Value) -> Result<Self> {
        let value = raid["enemyRushType"].as_i64().context("缺少敌袭类型")?;
        let name = package.enum_name(RUSH_TYPE, value)
            .with_context(|| format!("未知敌袭类型 {value}"))?;
        Ok(Self { name, value })
    }
}

pub(super) fn group<'a>(data: &'a Value, id: &str) -> Option<&'a Value> {
    data["rushEnemyData"]["rushEnemyGroupConfigs"]
        .as_object()?
        .values()
        .flat_map(list)
        .find(|row| row["enemyGroupKey"] == id)
}

pub(super) fn group_count(group: &Value) -> i64 {
    list(&group["enemy"])
        .iter()
        .map(|row| num(&row["count"]))
        .sum()
}

pub(super) fn at_node(dungeon: &Value, node: &str) -> Vec<String> {
    dungeon["enemy"]["enemyRush"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, entry)| entry["path"].get(0).and_then(Value::as_str) == Some(node))
        .map(|(id, _)| id.clone())
        .collect()
}

fn center<'a>(data: &'a Value, dungeon: &Value) -> Option<&'a str> {
    let map = dungeon["game"]["mapId"].as_str()?;
    data["mapData"][map]["centerNodeId"].as_str()
}

pub(super) fn emergency<'a>(ctx: &Context<'a>, dungeon: &str) -> Option<&'a str> {
    let home = center(ctx.data, &ctx.save[dungeon])?;
    ctx.save[dungeon]["enemy"]["enemyRush"]
        .as_object()?
        .values()
        .any(|row| {
            num(&row["day"]) == 0 && row["path"].get(0).and_then(Value::as_str) == Some(home)
        })
        .then_some(home)
}

fn paths_to_home(dungeon: &Value, home: &str) -> BTreeMap<String, Vec<String>> {
    let nodes = &dungeon["map"]["node"];
    let mut paths = BTreeMap::from([(home.to_string(), vec![home.to_string()])]);
    let mut queue = VecDeque::from([home.to_string()]);
    while let Some(id) = queue.pop_front() {
        for neighbor in strings(&nodes[&id]["relate"]["adj"]) {
            if !paths.contains_key(neighbor) && nodes[neighbor].is_object() {
                let mut path = vec![neighbor.to_string()];
                path.extend(paths[&id].iter().cloned());
                paths.insert(neighbor.to_string(), path);
                queue.push_back(neighbor.to_string());
            }
        }
    }
    paths
}

fn spawn(
    ctx: &mut Context<'_>,
    dungeon: &str,
    group_id: &str,
    kind: &str,
    day: i64,
    steps: usize,
    source: &str,
) -> Result<()> {
    let Some(group) = group(ctx.data, group_id) else {
        return Ok(());
    };
    let home = center(ctx.data, &ctx.save[dungeon]).context("缺少敌袭目标驻地")?;
    let paths = paths_to_home(&ctx.save[dungeon], home);
    let playable = |path: &&Vec<String>| {
        let node = &ctx.save[dungeon]["map"]["node"][&path[0]];
        if dungeon != "main" || flag(&ctx.save["status"]["isGuide"]) {
            return true;
        }
        match kind {
            "NORMAL" => path.len() >= 3 && node["zone"] == "z_1_1",
            "ELITE" => {
                ctx.node_type(node) == Some("NEST")
                    && matches!(node["zone"].as_str(), Some("z_1_1" | "z_1_3"))
                    && intact_nest(&ctx.save[dungeon], &path[0])
            }
            _ => true,
        }
    };
    let mut candidates: Vec<&Vec<String>> = paths
        .values()
        .filter(|path| path.len() == steps + 1)
        .filter(playable)
        .collect();
    if candidates.is_empty() {
        if let Some(distance) = paths
            .values()
            .filter(playable)
            .map(Vec::len)
            .filter(|&len| len > 1)
            .min_by_key(|&len| len.abs_diff(steps + 1))
        {
            candidates.extend(
                paths
                    .values()
                    .filter(|path| path.len() == distance)
                    .filter(playable),
            );
        }
    }
    let path = if dungeon == "main"
        && group_id == "normal_guide1"
        && ["n2259", "n88A8", "n8340", "nB32E"]
            .iter()
            .all(|node| paths.contains_key(*node))
    {
        vec![
            "n2259".to_string(),
            "n88A8".to_string(),
            "n8340".to_string(),
            "nB32E".to_string(),
        ]
    } else if dungeon == "main" && day == 25 && group_id == "wilder_group" {
        let seed = crate::tower::tower_seed(ctx.uid, day as u64, 0, group_id);
        let preferred = if seed % 2 == 0 { "n97C7" } else { "nDDDC" };
        let Some(path) = paths.get(preferred).cloned() else {
            return Ok(());
        };
        path
    } else {
        if candidates.is_empty() {
            return Ok(());
        }
        let seed = crate::tower::tower_seed(ctx.uid, day as u64, 0, group_id);
        candidates[seed as usize % candidates.len()].clone()
    };
    let kind = RushKind::named(ctx.package, kind)?;
    let key = if dungeon == "main" && group_id == "normal_guide1" {
        "er_1".to_string()
    } else {
        format!("er_{day}_{}_{group_id}", kind.value)
    };
    object_mut(&mut ctx.save[dungeon]["enemy"]["enemyRush"])
        .entry(key)
        .or_insert_with(|| entry(group, path, kind, source, steps));
    Ok(())
}

fn entry(group: &Value, path: Vec<String>, kind: RushKind<'_>, source: &str, delay: usize) -> Value {
    let enemy: Vec<Value> = list(&group["enemy"])
        .iter()
        .map(|row| {
            let count = num(&row["count"]);
            json!([
                if kind.name == "RALLY" {
                    rally_count(count, 2)
                } else {
                    count
                },
                count
            ])
        })
        .collect();
    let remaining = delay.max(path.len().saturating_sub(1)) + if kind.name == "RALLY" { 2 } else { 0 };
    let mut result = json!({"enemyRushType": kind.value, "groupKey": group["enemyGroupKey"], "state": i64::from(remaining == 0),
        "day": remaining, "path": path, "enemy": enemy, "badge": 0,
        "src": {"type": i64::from(!source.is_empty()), "id": source}});
    if kind.name == "BOSS" {
        let mut bosses = serde_json::Map::new();
        for leader in leaders(group) {
            bosses.insert(leader.to_string(), json!({"hpRatio":10000,"modeIndex":0}));
        }
        result["boss"] = Value::Object(bosses);
    }
    result
}

fn leaders(group: &Value) -> impl Iterator<Item = &str> {
    let count = if group["enemyGroupKey"] == "event_3" {
        2
    } else {
        1
    };
    list(&group["enemy"])
        .iter()
        .take(count)
        .filter_map(|row| row["enemyKey"].as_str())
}

fn rally_count(count: i64, fifths: i64) -> i64 {
    (count * fifths + 4) / 5
}

fn intact_nest(dungeon: &Value, node: &str) -> bool {
    let stage = &dungeon["stage"]["node"][node];
    !list(&stage["nest"]).iter().any(|row| flag(&row["isDead"]))
}

pub(in super::super) fn spawn_story(
    ctx: &mut Context<'_>,
    group_id: &str,
    source: &str,
    start: &str,
    target: &str,
    days: i64,
) -> Result<()> {
    let group = group(ctx.data, group_id).with_context(|| format!("缺少剧情敌袭 {group_id}"))?;
    let paths = paths_to_home(&ctx.save["main"], target);
    let path = paths.get(start).cloned().unwrap_or_else(|| {
        paths
            .values()
            .min_by_key(|path| path.len().abs_diff((days + 1).max(1) as usize))
            .cloned()
            .unwrap_or_else(|| vec![target.to_string()])
    });
    let kind = RushKind::named(ctx.package, "BOSS")?;
    let mut row = entry(group, path, kind, source, days.max(0) as usize);
    row["badge"] = json!(2);
    object_mut(&mut ctx.save["main"]["enemy"]["enemyRush"])
        .entry(format!("er_{source}"))
        .or_insert(row);
    Ok(())
}

pub(in super::super) fn trigger(
    ctx: &mut Context<'_>,
    dungeon: &str,
    node: &str,
    choice: &str,
) -> Result<()> {
    let (group_id, kind) = match choice {
        "choice_gate1_2" => ("balloon_group", "BOSS"),
        "choice_forest_1_5" => ("event_4", "ELITE"),
        "choice_bug_2_2" => ("event_1", "ELITE"),
        "choice_pig_1_2" => ("event_2", "ELITE"),
        _ => return Ok(()),
    };
    let Some(group) = group(ctx.data, group_id) else {
        return Ok(());
    };
    let map = field(&ctx.save[dungeon]["game"], "mapId")?;
    let home = field(&ctx.data["mapData"][map], "centerNodeId")?;
    let path = if choice == "choice_gate1_2" {
        vec![node.to_string()]
    } else if choice == "choice_pig_1_2" {
        let paths = paths_to_home(&ctx.save[dungeon], home);
        paths
            .into_values()
            .find(|path| ctx.save[dungeon]["map"]["node"][&path[0]]["stageId"] == "sandbox_1_37")
            .unwrap_or_else(|| vec![home.to_string()])
    } else {
        let paths = paths_to_home(&ctx.save[dungeon], home);
        paths
            .values()
            .find(|path| path.len() == 2)
            .cloned()
            .unwrap_or_else(|| vec![home.to_string()])
    };
    let kind = RushKind::named(ctx.package, kind)?;
    let key = format!("er_{choice}");
    object_mut(&mut ctx.save[dungeon]["enemy"]["enemyRush"])
        .entry(key)
        .or_insert_with(|| {
            entry(
                group,
                path,
                kind,
                choice,
                if choice == "choice_pig_1_2" { 5 } else { 0 },
            )
        });
    Ok(())
}

pub(super) fn advance_day(ctx: &mut Context<'_>, dungeon: &str) -> Result<()> {
    move_raids(ctx, dungeon)?;
    let day = num(&ctx.save[dungeon]["game"]["day"]);
    if dungeon == "rift" {
        let target = ctx.save["riftInfo"]["reservation"]["mainTarget"]
            .as_str()
            .unwrap_or_default();
        if target.starts_with("defend_base_") {
            if let Some(group_id) = normal_group(ctx.data, day) {
                spawn(ctx, dungeon, &group_id, "NORMAL", day, 2, "")?;
            } else {
                spawn(ctx, dungeon, "elite_group1", "ELITE", day, 2, "")?;
            }
        }
        return Ok(());
    }
    if flag(&ctx.save["status"]["isGuide"]) {
        return Ok(());
    }
    if flag(&ctx.save["status"]["isChallenge"]) {
        if day % 3 == 1 {
            if let Some(group_id) = normal_group(ctx.data, day) {
                spawn(ctx, dungeon, &group_id, "NORMAL", day, 3, "")?;
            }
            if day >= 4 {
                let bosses = [
                    "wilder_group",
                    "slwazd_group",
                    "dva_group",
                    "pilot_group",
                    "kodo_group",
                    "ghking_group",
                    "balloon_group",
                ];
                let week = (day / 3) as usize;
                spawn(ctx, dungeon, bosses[week % bosses.len()], "BOSS", day, 4, "")?;
                if week >= 3 {
                    spawn(
                        ctx,
                        dungeon,
                        bosses[(week + 3) % bosses.len()],
                        "BOSS",
                        day,
                        5,
                        "",
                    )?;
                }
            }
        }
    } else if num(&ctx.save["status"]["mode"]) != 2 {
        advance_main(ctx, day)?;
    }
    emergency_supply(ctx)?;
    Ok(())
}

fn move_raids(ctx: &mut Context<'_>, dungeon: &str) -> Result<()> {
    let home = center(ctx.data, &ctx.save[dungeon]).unwrap_or_default();
    let has_rampart: Vec<String> = ctx.save["buff"]["rune"]["node"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, runes)| strings(runes).any(|rune| rune == "node_upgrade_battle"))
        .map(|(node, _)| node.clone())
        .collect();
    let mut cleared = Vec::new();
    let mut escaped = Vec::new();
    let rushes = object_mut(&mut ctx.save[dungeon]["enemy"]["enemyRush"]);
    for (id, rush) in rushes.iter_mut() {
        let kind = RushKind::read(ctx.package, rush)?;
        let countdown = num(&rush["day"]).max(0);
        if countdown > 0 {
            let distance = list(&rush["path"]).len().saturating_sub(1) as i64;
            let waiting = countdown - distance;
            if kind.name == "RALLY" && waiting > 0 {
                if let Some(enemies) = rush["enemy"].as_array_mut() {
                    for pair in enemies {
                        let total = num(&pair[1]);
                        let from = if waiting >= 2 { 2 } else { 4 };
                        pair[0] = json!(
                            num(&pair[0]) + rally_count(total, if from == 2 { 4 } else { 5 })
                                - rally_count(total, from)
                        );
                    }
                }
            }
            let movement = waiting <= 0 || kind.name == "RALLY" && waiting == 1;
            if movement {
                if let Some(path) = rush["path"].as_array_mut().filter(|path| path.len() > 1) {
                    path.remove(0);
                }
            }
            let remaining = (countdown - if movement && waiting == 1 { 2 } else { 1 }).max(0);
            rush["day"] = json!(remaining);
            rush["state"] = json!(i64::from(remaining == 0));
            if dungeon == "main" && kind.name == "THIEF" && countdown == 1 {
                escaped.push(id.clone());
                continue;
            }
        }
        let node = rush["path"]
            .get(0)
            .and_then(Value::as_str)
            .unwrap_or_default();
        let (left, total) = population(rush);
        if kind.name != "BOSS"
            && kind.name != "THIEF"
            && total > 0
            && left.saturating_mul(10) < total
            && !hidden_recruits(rush, &kind)
            && node != home
            && has_rampart.iter().any(|id| id == node)
        {
            cleared.push((id.clone(), kind));
        }
    }
    for id in escaped {
        rushes.remove(&id);
        object_mut(&mut ctx.private["world"]["raid"]["thiefLoot"]).remove(&id);
    }
    for (id, _) in &cleared {
        rushes.remove(id);
    }
    if dungeon == "main" {
        for (_, kind) in cleared {
            record_clear(ctx, kind);
        }
    }
    Ok(())
}

fn hidden_recruits(raid: &Value, kind: &RushKind<'_>) -> bool {
    kind.name == "RALLY"
        && num(&raid["day"]) > list(&raid["path"]).len().saturating_sub(1) as i64
}

fn population(raid: &Value) -> (i64, i64) {
    list(&raid["enemy"])
        .iter()
        .fold((0, 0), |(left, total), pair| {
            (left + num(&pair[0]), total + num(&pair[1]))
        })
}

fn advance_main(ctx: &mut Context<'_>, day: i64) -> Result<()> {
    let scheduled = match day {
        3 => Some(("normal_guide1", "NORMAL", 3, "challenge_rush_enemy_1")),
        5 => Some(("normal_guide2", "NORMAL", 3, "challenge_rush_enemy_2")),
        10 => Some(("normal_guide3", "NORMAL", 4, "challenge_rush_enemy_3")),
        15 => Some(("normal_guide4", "NORMAL", 5, "challenge_rush_enemy_4")),
        25 => Some(("wilder_group", "BOSS", 5, "challenge_rush_enemy_5")),
        60 => Some(("dva_group", "BOSS", 4, "challenge_rush_enemy_6")),
        100 => Some(("slwazd_group", "BOSS", 7, "challenge_rush_enemy_7")),
        _ => None,
    };
    if let Some((group, kind, distance, source)) = scheduled {
        return spawn(ctx, "main", group, kind, day, distance, source);
    }
    if day > 15 && day % 3 == 1 {
        if let Some(group_id) = normal_group(ctx.data, day) {
            spawn(ctx, "main", &group_id, "NORMAL", day, 3, "")?;
        }
        let week = day / 3;
        if week % 2 == 0 {
            let group_id = format!("elite_group{}", week % 10 + 1);
            spawn(ctx, "main", &group_id, "ELITE", day, 4, "")?;
        } else if week % 3 == 0 {
            let group_id = format!("rally_group{}", week % 5 + 1);
            spawn(ctx, "main", &group_id, "RALLY", day, 3, "")?;
        }
        spawn_bandit(ctx, day)?;
    }
    Ok(())
}

fn normal_group(data: &Value, day: i64) -> Option<String> {
    let rows = &data["rushEnemyData"]["rushEnemyGroupConfigs"];
    let group_ids: Vec<_> = list(
        rows.get("0")
            .or_else(|| rows.get("NORMAL"))
            .unwrap_or(&Value::Null),
    )
    .iter()
    .filter_map(|row| {
        row["enemyGroupKey"]
            .as_str()
            .filter(|id| id.starts_with("normal_group"))
    })
    .collect();
    (!group_ids.is_empty()).then(|| group_ids[(day / 3) as usize % group_ids.len()].to_string())
}

fn spawn_bandit(ctx: &mut Context<'_>, day: i64) -> Result<()> {
    let bandit = RushKind::named(ctx.package, "BANDIT")?;
    let dungeon = &ctx.save["main"];
    let nodes = &dungeon["map"]["node"];
    let mut candidates = Vec::new();
    for (town, stage) in dungeon["stage"]["node"].as_object().into_iter().flatten() {
        if ctx.node_type(&nodes[town]) != Some("MINE")
            || !list(&stage["mine"]).iter().any(|row| flag(&row["isDead"]))
        {
            continue;
        }
        if dungeon["enemy"]["enemyRush"]
            .as_object()
            .into_iter()
            .flat_map(|raids| raids.values())
            .any(|raid| {
                raid["enemyRushType"].as_i64() == Some(bandit.value)
                    && list(&raid["path"]).last().and_then(Value::as_str) == Some(town)
            })
        {
            continue;
        }
        candidates.extend(
            paths_to_home(dungeon, town)
                .into_values()
                .filter(|path| path.len() == 4),
        );
    }
    if candidates.is_empty() {
        return Ok(());
    }
    let seed = crate::tower::tower_seed(ctx.uid, day as u64, 0, "bandit");
    let path = candidates.swap_remove(seed as usize % candidates.len());
    let group_id = format!("bandit_group{}", (seed >> 24) % 4 + 1);
    let group = group(ctx.data, &group_id).context("缺少流寇敌袭配置")?;
    object_mut(&mut ctx.save["main"]["enemy"]["enemyRush"])
        .entry(format!("er_{day}_bandit"))
        .or_insert_with(|| entry(group, path, bandit, "", 3));
    Ok(())
}

pub(in super::super) fn refresh_conditions(ctx: &mut Context<'_>) -> Result<()> {
    if num(&ctx.save["status"]["state"]) != 1 || !ctx.ordinary_main(ctx.active_dungeon()) {
        return Ok(());
    }
    let gold = field(&ctx.data["basicConst"], "goldItemId")?.to_owned();
    for (source, threshold, stolen, group_id) in [
        ("bonus_thiefa_1", 1000, 233, "thief_group1"),
        ("bonus_thiefb_1", 2000, 666, "thief_group2"),
    ] {
        let key = format!("er_{source}");
        if flag(&ctx.private["world"]["raid"]["triggered"][source])
            || ctx.save["main"]["enemy"]["enemyRush"][&key].is_object()
            || list(&ctx.save["quest"]["pending"])
                .iter()
                .any(|row| row["id"] == source && flag(&row["state"]))
            || strings(&ctx.save["quest"]["complete"])
                .any(|id| source.strip_suffix("_1") == Some(id))
            || economy::item_count(ctx, &gold)? < threshold
        {
            continue;
        }
        let dungeon = &ctx.save["main"];
        let home = center(ctx.data, dungeon).context("缺少窃贼共有地图驻地")?;
        let paths = paths_to_home(dungeon, home);
        let options: Vec<_> = paths
            .into_values()
            .filter(|path| {
                path.len() == 5 && ctx.node_type(&dungeon["map"]["node"][&path[3]]) == Some("HOME_OUTPOST")
            })
            .collect();
        if options.is_empty() {
            continue;
        }
        let day = num(&dungeon["game"]["day"]);
        let seed = crate::tower::tower_seed(ctx.uid, day as u64, 0, source);
        let path = options[seed as usize % options.len()]
            .iter()
            .take(4)
            .rev()
            .cloned()
            .collect();
        let group = group(ctx.data, group_id).context("缺少窃贼敌袭配置")?;
        let kind = RushKind::named(ctx.package, "THIEF")?;
        let wave = entry(group, path, kind, source, 3);
        economy::change_item(ctx, &gold, -stolen)?;
        ctx.save["main"]["enemy"]["enemyRush"][&key] = wave;
        ctx.private["world"]["raid"]["triggered"][source] = json!(true);
        ctx.private["world"]["raid"]["thiefLoot"][&key] = json!(stolen);
    }
    Ok(())
}

fn emergency_supply(ctx: &mut Context<'_>) -> Result<()> {
    if emergency(ctx, "main").is_none()
        || flag(&ctx.private["world"]["raid"]["emergencySupply"])
        || flag(&ctx.save["status"]["isChallenge"])
    {
        return Ok(());
    }
    ctx.private["world"]["raid"]["emergencySupply"] = json!(true);
    let config = &ctx.data["basicConst"];
    let energy_unit = num(&config["drinkCostOnce"]);
    let drink = field(config, "staminaItemId")?.to_owned();
    let can_make = ctx.data["drinkMatData"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(id, row)| {
            economy::item_count(ctx, id)
                .unwrap_or(0)
                .saturating_mul(num(&row["count"]))
        })
        .fold(0_i64, i64::saturating_add);
    let energy = economy::item_count(ctx, &drink)?;
    if energy.saturating_add(can_make)
        < energy_unit.saturating_mul(num(&config["emptySquadDrinkCost"]))
    {
        economy::change_item(ctx, &drink, energy_unit.saturating_mul(4))?;
    }
    Ok(())
}

pub(super) fn record_crabs(ctx: &mut Context<'_>, output: &Value) -> Result<()> {
    const ID: &str = "er_bonus_crzcrabs_2";
    if !ctx.ordinary_mode() || ctx.save["main"]["enemy"]["enemyRush"][ID].is_object() {
        return Ok(());
    }
    let kills = output["enemyDeathDetail"]
        .as_object()
        .into_iter()
        .flat_map(|by_kind| by_kind.values())
        .filter_map(Value::as_object)
        .flatten()
        .filter(|(id, _)| matches!(id.as_str(), "enemy_7006_xbcrab" | "enemy_7006_xbcrab_2"))
        .map(|(_, count)| num(count).clamp(0, 100))
        .sum::<i64>();
    let captured = output["catchedAnimals"]
        .as_object()
        .into_iter()
        .flat_map(|rooms| rooms.values())
        .filter_map(Value::as_object)
        .flatten()
        .filter(|(id, _)| {
            matches!(
                id.as_str(),
                "enemy_7038_xbcrabb"
                    | "enemy_7038_xbcrabb_2"
                    | "sandbox_1_animal_5"
                    | "sandbox_1_animal_6"
            )
        })
        .map(|(_, count)| num(count).clamp(0, 100))
        .sum::<i64>();
    let progress = (num(&ctx.private["world"]["raid"]["crabs"]) + kills + captured).min(100);
    if progress == 0 {
        return Ok(());
    }
    ctx.private["world"]["raid"]["crabs"] = json!(progress);
    if progress == 100 {
        let dungeon = &ctx.save["main"];
        let home = center(ctx.data, dungeon).context("缺少磐蟹敌袭目标驻地")?;
        let path = paths_to_home(dungeon, home)
            .remove("n9EF3")
            .context("缺少射程以内区块路径")?;
        let group = group(ctx.data, "crazy_crabs").context("缺少磐蟹敌袭配置")?;
        let kind = RushKind::named(ctx.package, "NORMAL")?;
        ctx.save["main"]["enemy"]["enemyRush"][ID] = entry(group, path, kind, "bonus_crzcrabs_2", 5);
    }
    Ok(())
}

fn record_clear(ctx: &mut Context<'_>, kind: RushKind<'_>) {
    world::record_raid(ctx, kind.value, kind.name);
    if !ctx.ordinary_mode() {
        return;
    }
    match kind.name {
        "ELITE" => {
            economy::add_achievement(ctx, "achieve_3_8", 1, 3);
            economy::add_achievement(ctx, "achieve_3_9", 1, 10);
        }
        "BANDIT" => economy::add_achievement(ctx, "achieve_3_10", 1, 1),
        "RALLY" => economy::add_achievement(ctx, "achieve_3_11", 1, 1),
        _ => {}
    }
}

#[derive(Default)]
pub(super) struct Outcome {
    pub current: i64,
    pub total: i64,
    pub cleared: i64,
    pub thief_cleared: bool,
    pub cleared_sources: Vec<String>,
    pub rewards: BTreeMap<String, i64>,
}

pub(super) fn settle(
    ctx: &mut Context<'_>,
    dungeon: &str,
    node: &str,
    ids: &Value,
    output: &Value,
    won: bool,
) -> Result<Outcome> {
    let mut result = Outcome::default();
    for id in strings(ids) {
        let rush = &mut ctx.save[dungeon]["enemy"]["enemyRush"][id];
        if rush["path"].get(0).and_then(Value::as_str) != Some(node) {
            continue;
        }
        let before: i64 = list(&rush["enemy"]).iter().map(|pair| num(&pair[0])).sum();
        let counts = &output["rushEnemies"][id];
        if let Some(counts) = counts
            .as_array()
            .filter(|counts| counts.len() == list(&rush["enemy"]).len())
        {
            if let Some(enemy) = rush["enemy"].as_array_mut() {
                for (pair, remaining) in enemy.iter_mut().zip(counts) {
                    if let Some(remaining) = remaining.as_i64() {
                        pair[0] = json!(remaining.clamp(0, num(&pair[0]).max(0)));
                    }
                }
            }
        }
        let kind = RushKind::read(ctx.package, rush)?;
        let group_id = rush["groupKey"].as_str().unwrap_or_default().to_string();
        let source = rush["src"]["id"].as_str().unwrap_or_default().to_string();
        let configured = group(ctx.data, &group_id);
        let mut bosses = Vec::new();
        if let Some(group) = configured.filter(|_| kind.name == "BOSS") {
            for (index, boss) in leaders(group).enumerate() {
                let supplied = &output["bossStatus"][id][boss];
                let previous = &rush["boss"][boss];
                let have_counts = counts
                    .as_array()
                    .is_some_and(|counts| counts.len() == list(&rush["enemy"]).len());
                let defeat = have_counts && won && num(&rush["enemy"][index][0]) == 0;
                let hp = supplied["hpRatio"]
                    .as_i64()
                    .or_else(|| defeat.then_some(0))
                    .or_else(|| previous["hpRatio"].as_i64())
                    .unwrap_or(10_000)
                    .clamp(0, 10_000);
                let mode = supplied["modeIndex"]
                    .as_i64()
                    .unwrap_or_else(|| num(&previous["modeIndex"]))
                    .max(0);
                rush["boss"][boss] = json!({"hpRatio": hp,"modeIndex":mode});
                if let Some(slot) = rush["enemy"]
                    .as_array_mut()
                    .and_then(|rows| rows.get_mut(index))
                {
                    slot[0] = json!(i64::from(hp > 0));
                }
                if hp == 0 {
                    bosses.push(boss.to_string());
                }
            }
        }
        let (left, _) = population(rush);
        result.current += (before - left).max(0);
        result.total += before;
        if left == 0 && before > 0 && (won || !hidden_recruits(rush, &kind)) {
            object_mut(&mut ctx.save[dungeon]["enemy"]["enemyRush"]).remove(id);
            result.cleared += 1;
            result.thief_cleared |= kind.name == "THIEF";
            if !source.is_empty() {
                result.cleared_sources.push(source);
            }
            if dungeon == "main" {
                record_clear(ctx, kind);
                let gold = object_mut(&mut ctx.private["world"]["raid"]["thiefLoot"])
                    .remove(id)
                    .as_ref()
                    .map(num)
                    .unwrap_or_default();
                let roll = crate::tower::tower_seed(
                    ctx.uid,
                    num(&ctx.save[dungeon]["game"]["day"]) as u64,
                    0,
                    id,
                );
                for (item, count) in loot(ctx.topic, &group_id, roll, gold) {
                    *result.rewards.entry(item).or_default() += count;
                }
                if group_id == "crazy_crabs" {
                    ctx.private["world"]["raid"]["crabs"] = json!(0);
                }
                for boss in bosses {
                    if !flag(&ctx.save["status"]["isChallenge"]) {
                        append_once(&mut ctx.save["base"]["bossKill"], json!(boss));
                    }
                }
            }
        }
    }
    Ok(result)
}

// PRTS「沙洲遗闻/敌袭记录」r421145 给出基础掉落档位，内容包仅提供预览物品。
fn loot(topic: &str, group: &str, roll: u64, stolen: i64) -> Vec<(String, i64)> {
    let item = |name, quantity| (format!("{topic}_{name}"), quantity);
    let (coin, variance, meals, boss_tier) = match group {
        "crazy_crabs" => return vec![item("gold", 50), item("crab", 20)],
        "balloon_group" => return vec![item("wheat", 15)],
        "thief_group1" | "thief_group2" if stolen > 0 => {
            return vec![
                item("gold", stolen),
                item("diamond", if group == "thief_group1" { 1 } else { 2 }),
            ];
        }
        "normal_guide1" | "normal_guide2" | "normal_guide3" | "normal_guide4"
        | "normal_tutorial" => (40, 4, 2, 0),
        "normal_group2" | "normal_group7" | "normal_group10" | "normal_group11"
        | "elite_group1" | "elite_group2" | "elite_group3" | "elite_group4" | "elite_group5"
        | "elite_group6" | "elite_group7" | "elite_group10" | "event_1" | "bandit_group3"
        | "bandit_group4" => (75, 6, 2, 0),
        "normal_group1" | "normal_group3" | "normal_group5" | "normal_group6" | "normal_group8"
        | "normal_group9" | "bandit_group1" | "bandit_group2" | "event_3" => (50, 4, 2, 0),
        "event_2" | "event_4" => (50, 4, 3, 0),
        "elite_group8" | "elite_group9" => (99, 11, 3, 0),
        "rally_group1" | "rally_group5" => (77, 7, 2, 0),
        "rally_group2" | "rally_group3" | "rally_group4" => (100, 8, 3, 0),
        "wilder_group" | "dva_group" | "slwazd_group" => (100, 8, 3, 1),
        "pilot_group" | "kodo_group" | "ghking_group" => (125, 10, 4, 2),
        _ => return Vec::new(),
    };
    let gold = coin + [0, variance, -variance][roll as usize % 3];
    let meals = match meals {
        2 => {
            [item("crab", 8), item("venison", 3), item("beef", 2)][(roll >> 8) as usize % 3].clone()
        }
        3 => [item("crab", 12), item("venison", 4), item("beef", 3)][(roll >> 8) as usize % 3]
            .clone(),
        _ => [item("venison", 6), item("beef", 4)][(roll >> 8) as usize % 2].clone(),
    };
    let mut rewards = vec![item("gold", gold), meals];
    if boss_tier == 1 {
        rewards.push([item("wood", 14), item("stone", 7)][(roll >> 16) as usize % 2].clone());
        rewards.push([item("supermeat", 1), item("ttlmeat", 1)][(roll >> 24) as usize % 2].clone());
        let buildings = ["building_10", "building_13", "building_8", "building_5"];
        rewards.extend(
            buildings
                .into_iter()
                .enumerate()
                .filter(|(i, _)| *i != (roll >> 32) as usize % 4)
                .map(|(_, id)| item(id, 1)),
        );
    } else if boss_tier == 2 {
        rewards.push(
            [item("wood", 20), item("stone", 10), item("iron", 5)][(roll >> 16) as usize % 3]
                .clone(),
        );
        rewards.push([item("supermeat", 2), item("ttlmeat", 2)][(roll >> 24) as usize % 2].clone());
        let buildings = ["building_11", "building_14", "building_9", "building_6"];
        let first = (roll >> 32) as usize % 4;
        let second = (first + 1 + (roll >> 40) as usize % 3) % 4;
        rewards.extend([item(buildings[first], 1), item(buildings[second], 1)]);
        rewards.push(
            [item("building_24", 1), item("building_26", 1)][(roll >> 48) as usize % 2].clone(),
        );
    }
    rewards
}
