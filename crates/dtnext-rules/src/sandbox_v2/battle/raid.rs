use std::collections::{BTreeMap, VecDeque};

use anyhow::Result;
use serde_json::{Value, json};

use super::{Context, append_once, economy, field, flag, list, num, object_mut, strings, world};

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
    kind: i64,
    day: i64,
    steps: usize,
    source: &str,
) -> Result<()> {
    let Some(group) = group(ctx.data, group_id) else {
        return Ok(());
    };
    let map = field(&ctx.save[dungeon]["game"], "mapId")?;
    let home = field(&ctx.data["mapData"][map], "centerNodeId")?;
    let paths = paths_to_home(&ctx.save[dungeon], home);
    let mut candidates: Vec<&Vec<String>> = paths
        .values()
        .filter(|path| path.len() == steps + 1)
        .collect();
    if candidates.is_empty() {
        if let Some(distance) = paths.values().map(Vec::len).filter(|&len| len > 1).max() {
            candidates.extend(paths.values().filter(|path| path.len() == distance));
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
    } else {
        if candidates.is_empty() {
            return Ok(());
        }
        let seed = crate::tower::tower_seed(ctx.uid, day as u64, 0, group_id);
        candidates[seed as usize % candidates.len()].clone()
    };
    let key = if dungeon == "main" && group_id == "normal_guide1" {
        "er_1".to_string()
    } else {
        format!("er_{day}_{kind}")
    };
    object_mut(&mut ctx.save[dungeon]["enemy"]["enemyRush"])
        .entry(key)
        .or_insert_with(|| entry(group, path, kind, source));
    Ok(())
}

fn entry(group: &Value, path: Vec<String>, kind: i64, source: &str) -> Value {
    let enemy: Vec<Value> = list(&group["enemy"])
        .iter()
        .map(|row| json!([row["count"], row["count"]]))
        .collect();
    let remaining = path.len().saturating_sub(1);
    json!({"enemyRushType": kind, "groupKey": group["enemyGroupKey"], "state": i64::from(remaining == 0),
        "day": remaining, "path": path, "enemy": enemy, "badge": 0,
        "src": {"type": i64::from(!source.is_empty()), "id": source}})
}

pub(super) fn trigger(
    ctx: &mut Context<'_>,
    dungeon: &str,
    node: &str,
    choice: &str,
) -> Result<()> {
    let (group_id, kind) = match choice {
        "choice_gate1_2" => ("bandit_group1", 3),
        "choice_forest_1_5" => ("event_4", 1),
        "choice_bug_2_2" => ("event_1", 1),
        "choice_pig_1_2" => ("event_2", 1),
        _ => return Ok(()),
    };
    let Some(group) = group(ctx.data, group_id) else {
        return Ok(());
    };
    let map = field(&ctx.save[dungeon]["game"], "mapId")?;
    let home = field(&ctx.data["mapData"][map], "centerNodeId")?;
    let path = if choice == "choice_gate1_2" {
        vec![node.to_string()]
    } else {
        let paths = paths_to_home(&ctx.save[dungeon], home);
        paths
            .values()
            .find(|path| path.len() == 2)
            .cloned()
            .unwrap_or_else(|| vec![home.to_string()])
    };
    let key = format!("er_{choice}");
    object_mut(&mut ctx.save[dungeon]["enemy"]["enemyRush"])
        .entry(key)
        .or_insert_with(|| entry(group, path, kind, choice));
    Ok(())
}

pub(super) fn advance_day(ctx: &mut Context<'_>, dungeon: &str) -> Result<()> {
    let rushes = object_mut(&mut ctx.save[dungeon]["enemy"]["enemyRush"]);
    for rush in rushes.values_mut() {
        if let Some(path) = rush["path"].as_array_mut().filter(|path| path.len() > 1) {
            path.remove(0);
            let remaining = path.len() - 1;
            rush["day"] = json!(remaining);
            rush["state"] = json!(if remaining == 0 { 1 } else { 0 });
        }
    }
    let day = num(&ctx.save[dungeon]["game"]["day"]);
    if dungeon == "rift" {
        let target = ctx.save["riftInfo"]["reservation"]["mainTarget"]
            .as_str()
            .unwrap_or_default();
        if target.starts_with("defend_base_") || target == "partner_battle" {
            if let Some(group_id) = normal_group(ctx.data, day) {
                spawn(ctx, dungeon, &group_id, 0, day, 2, "")?;
            }
        } else if target.starts_with("thief_cap_") && day == 2 {
            spawn(ctx, dungeon, "thief_group1", 5, day, 2, "")?;
        }
        return Ok(());
    }
    if num(&ctx.save["status"]["mode"]) == 2 && !flag(&ctx.save["status"]["isChallenge"]) {
        return Ok(());
    }
    if flag(&ctx.save["status"]["isChallenge"]) {
        if day % 3 == 1 {
            let group_id = normal_group(ctx.data, day);
            if let Some(group_id) = group_id {
                spawn(ctx, dungeon, &group_id, 0, day, 3, "")?;
            }
            if day >= 4 {
                let boss = [
                    "wilder_group",
                    "slwazd_group",
                    "dva_group",
                    "pilot_group",
                    "kodo_group",
                    "ghking_group",
                    "balloon_group",
                ];
                spawn(
                    ctx,
                    dungeon,
                    boss[(day / 3) as usize % boss.len()],
                    2,
                    day,
                    4,
                    "",
                )?;
            }
        }
        return Ok(());
    }
    let (group_id, distance, source) = match day {
        3 => ("normal_guide1".to_string(), 3, "challenge_rush_enemy_1"),
        5 => ("normal_guide2".to_string(), 3, "challenge_rush_enemy_2"),
        10 => ("normal_guide3".to_string(), 4, "challenge_rush_enemy_3"),
        15 => ("normal_guide4".to_string(), 5, "challenge_rush_enemy_4"),
        day if day > 15 && day % 3 == 1 => {
            let Some(group_id) = normal_group(ctx.data, day) else {
                return Ok(());
            };
            (group_id, 3, "")
        }
        _ => return Ok(()),
    };
    spawn(ctx, dungeon, &group_id, 0, day, distance, source)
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

#[derive(Default)]
pub(super) struct Outcome {
    pub current: i64,
    pub total: i64,
    pub cleared: i64,
    pub thief_cleared: bool,
}

pub(super) fn settle(
    ctx: &mut Context<'_>,
    dungeon: &str,
    node: &str,
    ids: &Value,
    output: &Value,
) -> Outcome {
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
        let left: i64 = list(&rush["enemy"]).iter().map(|pair| num(&pair[0])).sum();
        let kind = num(&rush["enemyRushType"]);
        let mut bosses = Vec::new();
        if let Some(statuses) = output["bossStatus"][id].as_object() {
            let group_id = rush["groupKey"].as_str().unwrap_or_default();
            let group = group(ctx.data, group_id);
            for (boss, status) in statuses {
                let known = rush["boss"][boss].is_object()
                    || group.is_some_and(|group| {
                        list(&group["enemy"])
                            .iter()
                            .any(|row| row["enemyKey"] == boss.as_str())
                    });
                if known {
                    let hp = num(&status["hpRatio"]).clamp(0, 10_000);
                    object_mut(&mut rush["boss"]).insert(
                        boss.clone(),
                        json!({"hpRatio": hp,
                        "modeIndex": num(&status["modeIndex"]).max(0)}),
                    );
                    if hp == 0 && kind == 2 {
                        bosses.push(boss.clone());
                    }
                }
            }
        }
        result.current += before - left;
        result.total += before;
        if left == 0 && before > 0 {
            object_mut(&mut ctx.save[dungeon]["enemy"]["enemyRush"]).remove(id);
            result.cleared += 1;
            result.thief_cleared |= kind == 5;
            if dungeon == "main" {
                world::record_raid(ctx, kind);
                if !flag(&ctx.save["status"]["isChallenge"])
                    && !flag(&ctx.save["status"]["isGuide"])
                {
                    match kind {
                        1 => {
                            economy::add_achievement(ctx, "achieve_3_8", 1, 3);
                            economy::add_achievement(ctx, "achieve_3_9", 1, 10);
                        }
                        3 => economy::add_achievement(ctx, "achieve_3_10", 1, 1),
                        4 => economy::add_achievement(ctx, "achieve_3_11", 1, 1),
                        _ => {}
                    }
                }
                for boss in bosses {
                    append_once(&mut ctx.save["base"]["bossKill"], json!(boss));
                }
            }
        }
    }
    result
}
