use std::collections::{BTreeMap, BTreeSet, VecDeque};

use anyhow::{ensure, Context as _, Result};
use serde_json::{json, Value};

use super::{field, flag, list, num, raid, strings, world, Context};

pub(super) const AP: i64 = 2;

pub(super) fn terrain_pool(id: &str) -> &'static str {
    match id.rsplit('_').next() {
        Some("01") => "plain",
        Some("02") => "reach",
        _ => "normal",
    }
}

struct Node<'a> {
    id: &'a str,
    distance: f64,
    adjacent: BTreeSet<usize>,
    branch: usize,
    depth: usize,
    position: [f64; 2],
}

pub(super) fn generate(
    ctx: &Context<'_>,
    reservation: &Value,
    level: i64,
) -> Result<(Value, Option<String>)> {
    let map_id = field(reservation, "map")?;
    let rift_id = field(reservation, "rift")?;
    let goal = field(reservation, "mainTarget")?;
    let map = &ctx.data["mapData"][map_id];
    let center = field(map, "centerNodeId")?;
    let hunt = reservation["rift"] == ctx.data["riftConst"]["huntDungeonId"];
    let fixed = ctx.data["fixedRiftData"][rift_id].is_object();
    let duration = num(&ctx.data["riftMainTargetData"][goal]["targetDayCount"])
        - i64::from(hunt && level == 7);
    ensure!(
        duration > 0 && flag(&map["mapConfig"]["isRift"]),
        "陌域地图或探访限时缺失"
    );
    let climate = match field(reservation, "climate")?.rsplit('_').next() {
        Some("01") => "RAINFOREST",
        Some("02") => "DESERT",
        Some("03") => "VOLCANO",
        _ => anyhow::bail!("未知的陌域气候"),
    };
    let climate = ctx.package.enum_value("enum__Torappu_SandboxV2WeatherType", climate)
        .context("缺少陌域天气类型")?;
    let terrain = field(reservation, "terrain")?
        .rsplit('_')
        .next()
        .unwrap_or_default();
    let seq = num(&reservation["instId"]).max(0) as u64;
    let seed = if fixed {
        crate::tower::tower_seed("sandboxV2", 0, 0, map_id)
    } else {
        crate::tower::tower_seed(ctx.uid, seq, 0, map_id)
    };
    let mut dungeon = world::empty_dungeon(map_id, 1, AP, duration, 0);
    dungeon["map"]["season"]["type"] = ctx.data["riftConst"]["dungeonSeasonId"].clone();
    let zones = map["zones"].as_object().context("陌域天气区域缺失")?;
    let zone = zones.keys().next().context("陌域天气区域为空")?;
    for id in zones.keys() {
        dungeon["map"]["zone"][id] = json!({"state":1,"weather":climate});
    }

    let nodes = topology(map, center, terrain, seed)?;
    let mut assignment = stages(ctx, &nodes, seed, hunt, level)?;
    let target = goal_node(&nodes, &assignment, goal, duration, seed);
    let objective_id = target.map(|index| nodes[index].id);
    if let (Some(index), Some(stage)) = (target, boss_stage(goal)) {
        assignment[index] = ("CAVE", format!("{}_{}", ctx.topic, stage));
    } else if let Some(index) = target.filter(|_| goal.starts_with("hostage_rescue_")) {
        assignment[index] = ("COLLECT", format!("{}_01", ctx.topic));
    }

    let mut initially_lit = nodes[0].adjacent.clone();
    let initial_bonus =
        match goal {
            "res_collection" => 2,
            "partner_battle" => 4,
            _ => 0,
        } + if reservation["team"] == "explorer" && num(&ctx.save["riftInfo"]["teamLv"]) >= 4 {
            2
        } else {
            0
        };
    let mut locked: Vec<_> = (1..nodes.len())
        .filter(|index| !initially_lit.contains(index))
        .collect();
    locked.sort_by_key(|&index| crate::tower::tower_seed(nodes[index].id, seed, 0, "rift-initial"));
    initially_lit.extend(locked.into_iter().take(initial_bonus));
    for (index, (node, (kind, stage))) in nodes.iter().zip(&assignment).enumerate() {
        let state = if index == 0 {
            2
        } else {
            i64::from(initially_lit.contains(&index))
        };
        let neighbors = node
            .adjacent
            .iter()
            .map(|&index| nodes[index].id)
            .collect::<Vec<_>>();
        let weather = if index == 0 {
            0
        } else {
            (crate::tower::tower_seed(node.id, seed, 0, "rift-weather") % 4) as i64
        };
        let kind = ctx.package.enum_value(crate::sandbox_v2::NODE_TYPE, kind)
            .with_context(|| format!("缺少陌域节点类型 {kind}"))?;
        dungeon["map"]["node"][node.id] = json!({"zone":zone,"type":kind,"state":state,
            "relate":{"pos":node.position,"adj":neighbors,"depth":node.depth},"stageId":stage,"weatherLv":weather});
        if state > 0 {
            dungeon["stage"]["node"][node.id] = json!({"id":stage,"state":0,"view":"","action":[]});
        }
    }
    restore_port(ctx, &mut dungeon, center);
    install_objective(
        ctx,
        &mut dungeon,
        goal,
        objective_id,
        &nodes,
        &assignment,
        level,
        seed,
    )?;
    Ok((dungeon, objective_id.map(str::to_owned)))
}

fn topology<'a>(map: &'a Value, center: &str, terrain: &str, seed: u64) -> Result<Vec<Node<'a>>> {
    // The client table provides node IDs and distances. Documented terrain
    // branch constraints fill in links when the authored layout is unavailable.
    let mut nodes: Vec<_> = map["nodes"]
        .as_object()
        .context("陌域地图节点缺失")?
        .iter()
        .map(|(id, row)| Node {
            id,
            distance: row["minDistance"].as_f64().unwrap_or_default(),
            adjacent: BTreeSet::new(),
            branch: 0,
            depth: 0,
            position: [0.0; 2],
        })
        .collect();
    nodes.sort_by(|a, b| {
        (a.id != center)
            .cmp(&(b.id != center))
            .then_with(|| a.distance.total_cmp(&b.distance))
            .then_with(|| a.id.cmp(b.id))
    });
    ensure!(nodes.len() >= 2 && nodes[0].id == center, "陌域起点缺失");
    let roots = match terrain {
        "01" => 4,
        "02" => 2,
        _ => 3,
    }
    .min(nodes.len() - 1);
    let mut tips = (1..=roots).collect::<Vec<_>>();
    let mut fork = tips.clone();
    let rotation = (seed % 6283) as f64 / 1000.0;
    let scale = (nodes.last().context("陌域地图为空")?.distance / 1250.0).max(1.0);
    for index in 1..nodes.len() {
        let branch = (index - 1) % roots;
        let parent = if index <= roots {
            0
        } else if terrain == "04" {
            if index <= roots * 3 {
                branch + 1
            } else {
                fork[branch]
            }
        } else if terrain == "03" && (index - 1) / roots % 2 == 0 {
            fork[branch]
        } else {
            tips[branch]
        };
        connect(&mut nodes, parent, index);
        nodes[index].branch = branch;
        nodes[index].depth = nodes[parent].depth + 1;
        if nodes[index].depth >= nodes[tips[branch]].depth {
            fork[branch] = tips[branch];
            tips[branch] = index;
        }
        let angle = rotation
            + std::f64::consts::TAU * branch as f64 / roots as f64
            + (((seed >> (index % 50)) & 31) as f64 - 15.0) / 100.0;
        let radius = nodes[index].distance / scale;
        nodes[index].position = [
            (radius * angle.cos()).clamp(-1500.0, 1500.0),
            (radius * angle.sin()).clamp(-1120.0, 1120.0),
        ];
    }
    if terrain == "01" && roots >= 3 {
        for index in roots + 1..nodes.len() {
            let branch = nodes[index].branch;
            if let Some(other) = (roots + 1..index).rev().find(|&other| {
                nodes[other].branch == (branch + roots - 1) % roots
                    && nodes[other].depth == nodes[index].depth
            }) {
                connect(&mut nodes, other, index);
            }
        }
    }
    Ok(nodes)
}

fn connect(nodes: &mut [Node<'_>], from: usize, to: usize) {
    nodes[from].adjacent.insert(to);
    nodes[to].adjacent.insert(from);
}

fn stages(
    ctx: &Context<'_>,
    nodes: &[Node<'_>],
    seed: u64,
    hunt: bool,
    level: i64,
) -> Result<Vec<(&'static str, String)>> {
    let mut pools = BTreeMap::<&str, Vec<&str>>::new();
    for row in ctx.save["main"]["map"]["node"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(_, row)| row)
    {
        let Some(kind @ ("BATTLE" | "COLLECT" | "HUNT")) = ctx.node_type(row) else {
            continue;
        };
        let Some(stage) = row["stageId"].as_str() else {
            continue;
        };
        if ctx.data["stageData"][stage].is_object() {
            pools.entry(kind).or_default().push(stage);
        }
    }
    let supplemental = [
        ("COLLECT", "01"),
        ("COLLECT", "02"),
        ("COLLECT", "03"),
        ("COLLECT", "04"),
        ("HUNT", "09"),
        ("HUNT", "10"),
        ("HUNT", "11"),
        ("BATTLE", "72"),
    ];
    let hunt_stages = [
        ("COLLECT", "97"),
        ("BATTLE", "98"),
        ("COLLECT", "99"),
        ("BATTLE", "100"),
        ("COLLECT", "101"),
        ("HUNT", "102"),
        ("HUNT", "103"),
        ("HUNT", "104"),
        ("COLLECT", "105"),
        ("COLLECT", "106"),
    ];
    let extra: Vec<_> = supplemental
        .into_iter()
        .chain(hunt_stages.into_iter().filter(|_| hunt))
        .map(|(kind, suffix)| (kind, format!("{}_{}", ctx.topic, suffix)))
        .collect();
    for (kind, stage) in &extra {
        if ctx.data["stageData"][stage].is_object() {
            pools.entry(*kind).or_default().push(stage);
        }
    }
    for pool in pools.values_mut() {
        pool.sort_unstable();
        pool.dedup();
    }
    let port = format!("{}_32", ctx.topic);
    ensure!(ctx.data["stageData"][&port].is_object(), "陌域前进营地缺失");
    let mut result = vec![("HOME_PORTABLE_RIFT", port)];
    let preferred_material = if hunt {
        match level {
            2 | 3 => "stone",
            4 | 5 => "iron",
            6.. => "diamond",
            _ => "wood",
        }
    } else {
        ""
    };
    let kinds = ["COLLECT", "HUNT", "COLLECT", "BATTLE", "HUNT", "COLLECT", "HUNT", "BATTLE"];
    for (index, node) in nodes.iter().enumerate().skip(1) {
        let kind = kinds[(index - 1) % kinds.len()];
        let pool = pools.get(kind).context("陌域关卡池为空")?;
        let choose = crate::tower::tower_seed(node.id, seed, level, "rift-stage");
        let preferred: Vec<_> = pool
            .iter()
            .copied()
            .filter(|stage| {
                list(
                    &ctx.data["rewardConfigData"]["stageDetailPreviewRewardDict"][*stage]
                        ["rewardList"],
                )
                .iter()
                .any(|row| {
                    row["rewardItem"]
                        .as_str()
                        .is_some_and(|id| id.rsplit('_').next() == Some(preferred_material))
                })
            })
            .collect();
        let candidates = if kind == "COLLECT" && !preferred.is_empty() && choose % 2 == 0 {
            &preferred
        } else {
            pool
        };
        let stage = candidates[choose as usize % candidates.len()];
        result.push((kind, stage.to_owned()));
    }
    Ok(result)
}

fn goal_node(
    nodes: &[Node<'_>],
    stages: &[(&str, String)],
    goal: &str,
    duration: i64,
    seed: u64,
) -> Option<usize> {
    if goal.starts_with("defend_base_") {
        return Some(0);
    }
    if matches!(goal, "res_collection" | "partner_battle") {
        return None;
    }
    let roaming = goal.starts_with("wild_hunt_") || matches!(goal, "prey_hunt_1" | "dum_hunt");
    nodes
        .iter()
        .enumerate()
        .skip(1)
        .filter(|&(index, node)| {
            (!roaming || matches!(stages[index].0, "COLLECT" | "HUNT"))
                && node.depth as i64 <= (duration * AP - 2).max(1)
        })
        .max_by_key(|(_, node)| {
            (
                node.depth,
                crate::tower::tower_seed(node.id, seed, 0, "rift-goal"),
            )
        })
        .map(|(index, _)| index)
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

fn restore_port(ctx: &Context<'_>, dungeon: &mut Value, center: &str) {
    let world_map = ctx.save["main"]["game"]["mapId"]
        .as_str()
        .unwrap_or_default();
    let port = ctx.data["mapData"][world_map]["monthModeNodeId"]
        .as_str()
        .unwrap_or_default();
    let main_stage = &ctx.save["main"]["stage"]["node"][port];
    for key in ["port", "building"] {
        if main_stage[key].is_array() {
            dungeon["stage"]["node"][center][key] = main_stage[key].clone();
        }
    }
    if !dungeon["stage"]["node"][center]["port"].is_array() {
        dungeon["stage"]["node"][center]["port"] = json!([{"key":ctx.data["gameConst"]["portableTrapId"],"pos":[7,11],"hpRatio":10000,"isDead":0}]);
    }
}

fn install_objective(
    ctx: &Context<'_>,
    dungeon: &mut Value,
    goal: &str,
    target: Option<&str>,
    nodes: &[Node<'_>],
    stages: &[(&str, String)],
    level: i64,
    seed: u64,
) -> Result<()> {
    if let Some(pin) = target {
        if let Some(index) = goal
            .strip_prefix("hostage_rescue_")
            .and_then(|suffix| suffix.parse::<u8>().ok())
        {
            let id = format!("npc_rift_trsrhuntr{index:02}");
            if ctx.data["npcData"][&id].is_object() {
                dungeon["npc"]["node"][pin] = json!([{"id":id,"instId":1,"type":0,"enable":true,"day":-1,
                    "dialog":{"2":{}},"badge":4,"src":{"type":3,"id":goal}}]);
            }
        }
        let rare = match goal {
            "wild_hunt_1" => Some((0, "enemy_7039_xbbird", "deer_god")),
            "wild_hunt_2" => Some((1, "enemy_7041_xbtor", "turtle_god")),
            "prey_hunt_1" => Some((3, hunt_enemy(level), "")),
            "dum_hunt" => Some((3, "enemy_7049_xbnum", "")),
            _ => None,
        };
        if let Some((kind, enemy, group)) = rare {
            let mut spawns = vec![pin];
            if goal == "dum_hunt" || goal == "prey_hunt_1" {
                if let Some(other) = nodes
                    .iter()
                    .zip(stages)
                    .skip(1)
                    .find(|(node, (kind, _))| node.id != pin && matches!(*kind, "COLLECT" | "HUNT"))
                {
                    spawns.push(other.0.id);
                }
            }
            for (index, node) in spawns.into_iter().enumerate() {
                dungeon["enemy"]["rareAnimal"][format!("ra_{}", index + 1)] = json!({"rareAnimalType":kind,"enemyId":enemy,
                    "enemyGroupKey":group,"day":0,"path":[node],"badge":0,"src":{"type":3,"id":goal},
                    "extra":{"hpRatio":10000,"found":kind!=3}});
            }
        }
    }
    if goal == "partner_battle" {
        for (index, (node, (kind, _))) in nodes.iter().zip(stages).enumerate().skip(1) {
            if matches!(*kind, "BATTLE" | "COLLECT" | "HUNT") {
                let group = format!(
                    "elite_group{}",
                    crate::tower::tower_seed(node.id, seed, 0, "rift-companion") % 10 + 1
                );
                install_raid(ctx, dungeon, index, &group, "ELITE", &[node.id], goal)?;
            }
        }
    } else if goal.starts_with("miner_convoy_") {
        if let Some(path) = target.and_then(|id| path_to_center(nodes, id)) {
            install_raid(ctx, dungeon, 1, "messenger_group", "MESSENGER", &path, goal)?;
        }
    } else if goal.starts_with("thief_cap_") {
        if let Some(path) = target.and_then(|id| path_to_center(nodes, id)) {
            install_raid(ctx, dungeon, 1, "thief_group1", "THIEF", &path, goal)?;
        }
    }
    Ok(())
}

fn path_to_center<'a>(nodes: &[Node<'a>], target: &str) -> Option<Vec<&'a str>> {
    let start = nodes.iter().position(|node| node.id == target)?;
    let mut visited = BTreeSet::from([start]);
    let mut queue = VecDeque::from([(start, vec![nodes[start].id])]);
    while let Some((index, path)) = queue.pop_front() {
        if index == 0 {
            return Some(path);
        }
        for &next in &nodes[index].adjacent {
            if visited.insert(next) {
                let mut path = path.clone();
                path.push(nodes[next].id);
                queue.push_back((next, path));
            }
        }
    }
    None
}

fn install_raid(
    ctx: &Context<'_>,
    dungeon: &mut Value,
    index: usize,
    group: &str,
    kind: &str,
    path: &[&str],
    goal: &str,
) -> Result<()> {
    if let Some(row) = raid::group(ctx.data, group) {
        let kind = raid::rush_value(ctx.package, kind)?;
        let enemy: Vec<_> = list(&row["enemy"])
            .iter()
            .map(|entry| json!([entry["count"], entry["count"]]))
            .collect();
        let day = path.len().saturating_sub(1);
        dungeon["enemy"]["enemyRush"][format!("er_rift_{index}")] = json!({"enemyRushType":kind,"groupKey":group,
            "state":i64::from(day==0),"day":day,"path":path,"enemy":enemy,"badge":4,"src":{"type":3,"id":goal}});
    }
    Ok(())
}

fn hunt_enemy(level: i64) -> &'static str {
    match level {
        0..=1 => "enemy_7051_xbcas",
        2..=3 => "enemy_7054_xbsmi",
        _ => "enemy_7057_xbrok",
    }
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
    let Some(rares) = ctx.save["rift"]["enemy"]["rareAnimal"].as_object_mut() else {
        return;
    };
    for (id, status) in statuses.as_object().into_iter().flatten() {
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
