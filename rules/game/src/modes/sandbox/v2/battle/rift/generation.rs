use std::collections::{BTreeSet, VecDeque};
use anyhow::{bail, ensure, Context as _, Result};
use dtnext_rules_core::prelude::*;
use super::{field, flag, list, num, raid, strings, world, ConfigValue, Context};

pub(super) fn terrain_pool(id: &str) -> &'static str {
    match id.rsplit('_').next() {
        Some("01") => "plain",
        Some("02") => "reach",
        _ => "normal",
    }
}

pub(super) fn generate(
    ctx: &Context<'_>,
    reservation: &Value,
    level: i64,
) -> Result<(Value, Option<String>)> {
    let id = field(reservation, "map")?;
    let map = &ctx.data["mapData"][id];
    let center = field(map, "centerNodeId")?;
    let goal = field(reservation, "mainTarget")?;
    let rift = field(reservation, "rift")?;
    let hunt = ctx.data["riftConst"]["huntDungeonId"] == rift;
    let days = ctx.data["riftMainTargetData"][goal].config_positive("targetDayCount")?
        - i64::from(hunt && level == 7);
    ensure!(flag(&map["mapConfig"]["isRift"]) && days > 0, "陌域地图或探访时限无效");
    let climate = match field(reservation, "climate")? {
        "sandbox_1_climate_01" => "RAINFOREST",
        "sandbox_1_climate_02" => "DESERT",
        "sandbox_1_climate_03" => "VOLCANO",
        _ => bail!("未知陌域天气"),
    };
    let climate = ctx.package.enum_value("enum__Torappu_SandboxV2WeatherType", climate)
        .context("缺少陌域天气类型")?;
    let zone = field(&map["zones"]["z_rift"], "zoneId")?;
    let seed = if ctx.data["fixedRiftData"][rift].is_object() {
        crate::tower::tower_seed(ctx.topic, 0, 0, id)
    } else {
        crate::tower::tower_seed(ctx.uid, reservation.config_positive("instId")? as u64, level, id)
    };
    let ap = ctx.save["main"]["game"].config_positive("maxAp")?;
    let mut dungeon = world::empty_dungeon(id, 1, ap, days, 0);
    dungeon["map"]["season"]["type"] = json!(ctx.data["riftConst"].config_count("dungeonSeasonId")?);
    dungeon["map"]["zone"][zone] = json!({"state":1,"weather":climate});
    let nodes = topology(map, center, field(reservation, "terrain")?)?;
    let mut stages = assign_stages(ctx, &nodes, hunt, level, seed)?;
    let target = match goal {
        "res_collection" | "partner_battle" => None,
        id if id.starts_with("defend_base_") => Some(0),
        _ => {
            let animal = goal.starts_with("wild_hunt_") || matches!(goal, "prey_hunt_1" | "dum_hunt");
            let index = (1..nodes.len())
                .filter(|&i| !animal || matches!(stages[i].0, "COLLECT" | "HUNT"))
                .filter(|&i| nodes[i].depth as i64 <= days * ap)
                .max_by_key(|&i| (nodes[i].depth, crate::tower::tower_seed(nodes[i].id, seed, 0, goal)))
                .context("没有可抵达的陌域目标区块")?;
            if let Some(stage) = boss_stage(goal) {
                stages[index] = ("CAVE", format!("{}_{stage}", ctx.topic));
            } else if goal.starts_with("hostage_rescue_") {
                stages[index] = ("COLLECT", format!("{}_01", ctx.topic));
            }
            Some(index)
        }
    };
    let mut lit = nodes[0].adjacent.clone();
    let bonus = match goal {
        "res_collection" => 2,
        "partner_battle" => 4,
        _ => 0,
    } + if reservation["team"] == "explorer" && num(&ctx.save["riftInfo"]["teamLv"]) >= 4 {
        2
    } else {
        0
    };
    let mut locked: Vec<_> = (1..nodes.len()).filter(|i| !lit.contains(i)).collect();
    locked.sort_by_key(|&i| crate::tower::tower_seed(nodes[i].id, seed, 0, "rift-initial"));
    lit.extend(locked.into_iter().take(bonus));

    let weather: BTreeSet<_> = ctx.data["weatherData"].object_entries()
        .filter(|(_, row)| row["weatherType"] == climate)
        .filter_map(|(_, row)| row["weatherLevel"].as_i64())
        .collect();
    ensure!(!weather.is_empty(), "陌域天气等级缺失");
    let weather: Vec<_> = weather.into_iter().collect();
    for (index, (node, (kind, stage))) in nodes.iter().zip(&stages).enumerate() {
        ensure!(ctx.data["stageData"][stage].is_object(), "缺少陌域关卡 {stage}");
        let kind = ctx.package.enum_value(crate::modes::sandbox::v2::NODE_TYPE, kind)
            .with_context(|| format!("缺少陌域区块类型 {kind}"))?;
        let state = if index == 0 { 2 } else { i64::from(lit.contains(&index)) };
        let adj: Vec<_> = node.adjacent.iter().map(|&i| nodes[i].id).collect();
        let weather_level = if index == 0 {
            0
        } else {
            weather[crate::tower::tower_seed(node.id, seed, 0, "rift-weather") as usize % weather.len()]
        };
        dungeon["map"]["node"][node.id] = json!({
            "zone":zone,"state":state,"type":kind,"stageId":stage,"weatherLv":weather_level,
            "relate":{"pos":node.position,"adj":adj,"depth":node.depth}
        });
        if state > 0 {
            world::stage_at(&mut dungeon, node.id)?;
        }
    }
    let main = field(&ctx.save["main"]["game"], "mapId")?;
    let port = field(&ctx.data["mapData"][main], "monthModeNodeId")?;
    let stage = &ctx.save["main"]["stage"]["node"][port];
    ensure!(stage["port"].is_array(), "主世界缺少前进营地状态");
    for key in ["port", "building"] {
        if stage[key].is_array() {
            dungeon["stage"]["node"][center][key] = stage[key].clone();
        }
    }
    let objective = target.map(|i| nodes[i].id);
    install_objective(ctx, &mut dungeon, goal, objective, &nodes, &stages, seed)?;
    Ok((dungeon, objective.map(str::to_owned)))
}

struct Node<'a> {
    id: &'a str,
    distance: f64,
    adjacent: BTreeSet<usize>,
    depth: usize,
    position: [f64; 2],
}

// 原包只保存最短距离和相机范围。按 PRTS「沙洲遗闻/陌域」四种地形的营地
// 出口和末端分支约束重建连通图，坐标和非目标区块分配并非官服逐点实录。
fn topology<'a>(map: &'a Value, center: &str, terrain: &str) -> Result<Vec<Node<'a>>> {
    let mut nodes = Vec::new();
    for (id, row) in map["nodes"].object_entries() {
        nodes.push(Node {
            id,
            distance: row["minDistance"].as_f64().context("缺少陌域节点距离")?,
            adjacent: BTreeSet::new(),
            depth: 0,
            position: [0.0; 2],
        });
    }
    nodes.sort_by(|a, b| a.distance.total_cmp(&b.distance).then_with(|| a.id.cmp(b.id)));
    ensure!(nodes.len() > 1 && nodes[0].id == center, "陌域地图没有起点");
    let branches = match terrain {
        "sandbox_1_landscape_01" => 3,
        "sandbox_1_landscape_02" => 2,
        "sandbox_1_landscape_03" | "sandbox_1_landscape_04" => 3,
        _ => bail!("未知陌域地形 {terrain}"),
    };
    ensure!(nodes.len() > branches, "陌域地图缺少相邻区块");
    let bounds = &map["mapConfig"]["cameraBoundMax"];
    let width = bounds["x"].as_f64().context("缺少陌域横向边界")?;
    let height = bounds["y"].as_f64().context("缺少陌域纵向边界")?;
    let radius = nodes[nodes.len() - 1].distance;
    ensure!(radius > 0.0, "陌域节点距离无效");
    for i in 1..nodes.len() {
        let layer = (i - 1) / branches;
        let branch = (i - 1) % branches;
        let parent = match (terrain, layer) {
            (_, 0) => 0,
            ("sandbox_1_landscape_04", _) => branch + 1,
            ("sandbox_1_landscape_03", n) if n % 2 == 0 => i - 2 * branches,
            _ => i - branches,
        };
        nodes[i].adjacent.insert(parent);
        nodes[parent].adjacent.insert(i);
        nodes[i].depth = nodes[parent].depth + 1;
        if terrain == "sandbox_1_landscape_01" && branch > 0 {
            nodes[i].adjacent.insert(i - 1);
            nodes[i - 1].adjacent.insert(i);
        }
        let angle = std::f64::consts::TAU * (branch as f64 + layer as f64 * branches as f64
            / nodes.len() as f64) / branches as f64;
        let ratio = nodes[i].distance / radius;
        nodes[i].position = [width * ratio * angle.cos(), height * ratio * angle.sin()];
    }
    Ok(nodes)
}

type Stage = (&'static str, String);

fn assign_stages(
    ctx: &Context<'_>,
    nodes: &[Node<'_>],
    hunt: bool,
    level: i64,
    seed: u64,
) -> Result<Vec<Stage>> {
    let mut pool = BTreeSet::new();
    for (_, row) in ctx.save["main"]["map"]["node"].object_entries() {
        let kind = match ctx.node_type(row) {
            Some("COLLECT") => "COLLECT",
            Some("HUNT") => "HUNT",
            Some("BATTLE") => "BATTLE",
            _ => continue,
        };
        let stage = field(row, "stageId")?;
        if ctx.data["stageData"][stage].is_object() {
            pool.insert((kind, stage.to_owned()));
        }
    }
    if hunt {
        for (kind, suffix) in [
            ("COLLECT", 97), ("BATTLE", 98), ("COLLECT", 99), ("BATTLE", 100),
            ("COLLECT", 101), ("HUNT", 102), ("HUNT", 103), ("HUNT", 104),
            ("COLLECT", 105), ("COLLECT", 106),
        ] {
            let stage = format!("{}_{suffix}", ctx.topic);
            if ctx.data["stageData"][&stage].is_object() {
                pool.insert((kind, stage));
            }
        }
    }
    let material = match (hunt, level) {
        (true, 2 | 3) => "sandbox_1_stone",
        (true, 4 | 5) => "sandbox_1_iron",
        (true, 6 | 7) => "sandbox_1_diamond",
        _ => "",
    };
    let mut candidates: Vec<_> = pool.into_iter().collect();
    candidates.sort_by_key(|(_, id)| crate::tower::tower_seed(id, seed, level, "rift-stage"));
    let mut assigned = vec![("HOME_PORTABLE_RIFT", format!("{}_32", ctx.topic))];
    let mut used = BTreeSet::new();
    for i in 1..nodes.len() {
        let kind = ["COLLECT", "HUNT", "BATTLE"][(i - 1) % 3];
        let stage = candidates.iter()
            .filter(|(ty, _)| *ty == kind)
            .min_by_key(|(_, id)| {
                let preview = &ctx.data["rewardConfigData"]["stageDetailPreviewRewardDict"][id];
                let preferred = !material.is_empty()
                    && list(&preview["rewardList"]).iter().any(|row| row["rewardItem"] == material);
                (used.contains(id), !preferred)
            })
            .with_context(|| format!("陌域缺少 {kind} 关卡"))?;
        used.insert(stage.1.clone());
        assigned.push(stage.clone());
    }
    Ok(assigned)
}

fn boss_stage(goal: &str) -> Option<&'static str> {
    Some(match goal {
        "boss_hunt_1" => "82",
        "boss_hunt_2" => "21",
        "boss_hunt_3" => "22",
        "boss_hunt_5" => "84",
        "boss_hunt_6" => "23",
        "boss_hunt_7" => "19",
        "boss_hunt_8" => "18",
        "boss_hunt_9" => "83",
        "boss_hunt_10" => "20",
        _ => return None,
    })
}

fn install_objective(
    ctx: &Context<'_>,
    dungeon: &mut Value,
    goal: &str,
    target: Option<&str>,
    nodes: &[Node<'_>],
    stages: &[Stage],
    seed: u64,
) -> Result<()> {
    if goal == "partner_battle" {
        let groups = ctx.data["rushEnemyData"]["rushEnemyGroupConfigs"].object_entries()
            .flat_map(|(_, rows)| list(rows))
            .filter_map(|row| row["enemyGroupKey"].as_str())
            .filter(|key| key.starts_with("elite_group"))
            .collect::<Vec<_>>();
        ensure!(!groups.is_empty(), "缺少驻扎敌袭");
        for (i, node) in nodes.iter().enumerate().skip(1) {
            let index = crate::tower::tower_seed(node.id, seed, 0, goal) as usize % groups.len();
            let path = vec![node.id.to_owned()];
            dungeon["enemy"]["enemyRush"][format!("er_rift_{i}")] =
                raid::rift_entry(ctx, groups[index], "ELITE", path, goal)?;
        }
        return Ok(());
    }
    let Some(target) = target else { return Ok(()) };
    if let Some(suffix) = goal.strip_prefix("hostage_rescue_") {
        let npc = format!("npc_rift_trsrhuntr{suffix:0>2}");
        ensure!(ctx.data["npcData"][&npc].is_object(), "缺少陌域寻宝人 {npc}");
        dungeon["npc"]["node"][target] = json!([{
            "id":npc,"instId":1,"type":0,"enable":true,"day":-1,
            "dialog":{"2":{}},"badge":4,"src":{"type":3,"id":goal}
        }]);
    } else if matches!(goal, "miner_convoy_1" | "thief_cap_1") {
        let (group, kind) = if goal == "miner_convoy_1" {
            ("messenger_group", "MESSENGER")
        } else {
            ("thief_group1", "THIEF")
        };
        let path = raid::paths_to_home(dungeon, nodes[0].id).remove(target)
            .context("陌域任务区块无法到达前进营地")?;
        dungeon["enemy"]["enemyRush"]["er_rift_1"] = raid::rift_entry(ctx, group, kind, path, goal)?;
    } else if goal.starts_with("wild_hunt_") || matches!(goal, "prey_hunt_1" | "dum_hunt") {
        let (kind, group) = match goal {
            "wild_hunt_1" => (0, "deer_god"),
            "wild_hunt_2" => (1, "turtle_god"),
            "prey_hunt_1" => {
                let groups = ["xbcas_prey", "xbsmi_prey", "xbrok_prey"];
                (3, groups[seed as usize % groups.len()])
            }
            "dum_hunt" => (3, ""),
            _ => bail!("未知陌域捕猎目标 {goal}"),
        };
        let enemy = if goal == "dum_hunt" {
            "enemy_7049_xbnum"
        } else {
            let row = raid::group(ctx.data, group).context("缺少陌域目标兽群")?;
            field(&row["enemy"][0], "enemyKey")?
        };
        let mut spawns = vec![target];
        if goal == "dum_hunt" {
            let other = nodes.iter().zip(stages)
                .find(|(node, (kind, _))| node.id != target && matches!(*kind, "COLLECT" | "HUNT"))
                .context("缺少第二只放归驮兽的区块")?;
            spawns.push(other.0.id);
        }
        for (index, node) in spawns.into_iter().enumerate() {
            let found = goal != "dum_hunt" && (kind != 3 || num(&dungeon["map"]["node"][node]["state"]) > 0);
            dungeon["enemy"]["rareAnimal"][format!("ra_{}", index + 1)] = json!({
                "rareAnimalType":kind,"enemyId":enemy,"enemyGroupKey":group,
                "day":0,"path":[node],"badge":0,"src":{"type":3,"id":goal},
                "extra":{"hpRatio":10000,"found":found}
            });
        }
    }
    Ok(())
}

pub(super) fn move_hunt_targets(ctx: &mut Context<'_>, from: &str, statuses: &Value) {
    let map = &ctx.save["rift"]["map"]["node"];
    let mut visited = BTreeSet::from([from]);
    let mut queue = VecDeque::from([(from, 0)]);
    while let Some((node, hops)) = queue.pop_front() {
        if hops == 2 {
            continue;
        }
        for neighbor in strings(&map[node]["relate"]["adj"]) {
            if visited.insert(neighbor) {
                queue.push_back((neighbor, hops + 1));
            }
        }
    }
    let candidates: Vec<_> = visited
        .into_iter()
        .filter(|&node| node != from && matches!(num(&map[node]["type"]), 5 | 6))
        .map(str::to_owned)
        .collect();
    if candidates.is_empty() {
        return;
    }
    let sequence = num(&ctx.private["battleSeq"]).max(0) as u64;
    let day = num(&ctx.save["rift"]["game"]["day"]);
    let rares = some_or!(ctx.save["rift"]["enemy"]["rareAnimal"].as_object_mut(), return);
    for (id, status) in statuses.object_entries() {
        let hp = num(&status["hpRatio"]);
        if hp <= 0 || !ctx.private["riftRare"][id].is_object() {
            continue;
        }
        if let Some(rare) = rares.get_mut(id).filter(|rare| rare["path"][0] == from) {
            let seed = crate::tower::tower_seed(ctx.uid, sequence, day, id);
            rare["path"] = json!([candidates[seed as usize % candidates.len()]]);
            rare["extra"]["hpRatio"] = json!(hp.saturating_add(2000).min(10000));
        }
    }
}
