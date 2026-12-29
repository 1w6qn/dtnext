use super::super::*;

// 已完成成就只保留达成标记，内容表阈值只能证明进度下界。
fn achievement(topic: &Value, id: &str, threshold: i64) -> Option<i64> {
    let collect = &topic["collect"];
    if collect["complete"]["achievement"].array_items().any(|item| item.as_str() == Some(id)) {
        return Some(threshold);
    }
    let progress = collect["pending"]["achievement"][id][0].i64_or_zero();
    (progress > 0).then_some(progress)
}

fn dungeon_count(state: &mut PlayerState, theme: &str, key: &str, min_level: i64) -> Option<i64> {
    let counts = state.get(&[ext::EXT, "sandboxV3", theme, key])?;
    Some(counts.as_object()?.iter()
        .filter(|(id, _)| id.parse::<i64>().is_ok_and(|level| level >= min_level))
        .map(|(_, value)| value.i64_or_zero())
        .fold(0i64, i64::saturating_add))
}

fn difficulty_level(id: &str) -> Option<i64> {
    id.rsplit('_').next()?.parse().ok()
}

// 导入档只能从兽栏和仓库推导捕获数下界，两者可能与新捕捉记录重叠。
fn caught_animals(state: &mut PlayerState, theme: &str, ids: &str) -> i64 {
    let wanted: Vec<_> = ids.split(';').filter(|id| !id.is_empty()).collect();
    let matches = |id: &str| wanted.is_empty() || wanted.contains(&id);
    let mut caught = 0i64;
    let nodes = state.object_rows(&["sandboxPerm", "template", "SANDBOX_V2", theme, "main", "stage", "node"]);
    for (_, node) in nodes.into_iter().flatten() {
        let Some(Value::Array(animals)) = node.get_value("animal") else { continue };
        for enemy in animals.iter().flat_map(|animal| animal["enemy"].array_items()) {
            if matches(enemy["id"].str_or_empty()) {
                caught += enemy["count"].i64_or_zero();
            }
        }
    }
    let book = state.object_rows(&["sandboxPerm", "template", "SANDBOX_V2", theme, "build", "animal"]);
    for (id, count) in book.into_iter().flatten() {
        if matches(id) {
            caught += count.as_i64().unwrap_or(0);
        }
    }
    let recorded = state.object_rows(&[ext::EXT, "medal", "sandboxV2Catches", theme])
        .into_iter().flatten()
        .filter(|(id, _)| matches(id))
        .filter_map(|(_, count)| count.as_i64())
        .fold(0i64, i64::saturating_add);
    caught.max(recorded)
}

fn sandbox_v2(
    state: &mut PlayerState,
    template: &str,
    theme: &str,
    param: &[String],
) -> Option<(i64, i64)> {
    let arg = param.get(1).map_or("", String::as_str);
    let target = match template {
        "Sbv2FinishQuest" if arg.is_empty() => return None,
        "Sbv2FinishQuest" | "Sbv2PlaceBuilding" | "Sbv2PassRiftLevel" => 1,
        "Sbv2SurviveDays" => positive_param(param, 2)?,
        _ => positive_param(param, 1)?,
    };
    let topic = state.object_row(&["sandboxPerm", "template", "SANDBOX_V2", theme])?;
    let progress = match template {
        "Sbv2UpgradeBase" => topic.member("base").and_then(|base| base.get_i64("baseLv")).unwrap_or(0),
        "Sbv2FinishQuest" => {
            // V2 的 quest.complete 保存任务行 ID，必须精确匹配。
            let done = topic.member("quest").and_then(|quest| quest.get_value("complete"))
                .is_some_and(|list| list.array_items().any(|item| item.as_str() == Some(arg)));
            i64::from(done)
        }
        "Sbv2UnlockCook" => topic.member("cook")
            .and_then(|cook| cook.member("book")?.field_count()).unwrap_or(0) as i64,
        "Sbv2PlaceBuilding" => {
            let placed = state.object_rows(&["sandboxPerm", "template", "SANDBOX_V2", theme, "main", "stage", "node"])
                .is_some_and(|mut nodes| nodes.any(|(_, node)| {
                    node.get_value("building").is_some_and(|list| {
                        list.array_items().any(|item| arg.is_empty() || item["key"].str_or_empty() == arg)
                    })
                }));
            i64::from(placed)
        }
        "Sbv2PassRiftLevel" => {
            // 百变陌域与狩猎陌域各有难度体系，同级狩猎通关不能计入。
            let need = difficulty_level(arg);
            let done = state.object_rows(&["sandboxPerm", "template", "SANDBOX_V2", theme, "riftInfo", "difficultyLvMax"])
                .is_some_and(|mut levels| levels.any(|(id, level)| {
                    id.starts_with("random_dungeon_")
                        && need.is_none_or(|need| level.as_i64().is_some_and(|level| level >= need))
                }));
            i64::from(done)
        }
        "Sbv2CatchAnimal" => caught_animals(state, theme, param.get(2).map_or("", String::as_str)),
        "Sbv2UnlockTech" | "Sbv2KillBoss" => {
            let (group, key) = if template == "Sbv2UnlockTech" { ("tech", "unlock") } else { ("base", "bossKill") };
            topic.member(group).and_then(|row| row.get_value(key))
                .map_or(0, |list| list.array_items().len() as i64)
        }
        "Sbv2SurviveDays" => {
            // 只有当前险途局的 main.game.day 能与历史最佳天数比较。
            let best = topic.member("challenge")
                .and_then(|challenge| challenge.member("best")?.get_i64("day")).unwrap_or(0);
            let running = if arg == "challenge"
                && topic.member("status").and_then(|status| status.get_value("isChallenge")) == Some(Value::Bool(true))
            {
                topic.member("main").and_then(|main| main.member("game")?.get_i64("day")).unwrap_or(0)
            } else {
                0
            };
            best.max(running)
        }
        _ => return None,
    };
    Some((progress, target))
}

pub(in super::super) fn sandbox_progress(
    ctx: &mut Ctx,
    state: &mut PlayerState,
    template: &str,
    param: &[String],
) -> Option<(i64, i64)> {
    if template == "Sbv3DungeonKillEnemyType" {
        if param.get(2)? != "BOSS" {
            return None;
        }
        let target = positive_param(param, 3)?;
        let count = dungeon_count(state, param.first()?, "dungeonBossKills", param_num(param, 1, 0))?;
        return Some((count, target));
    }
    let theme = required_param(param, 0)?;
    if template.starts_with("Sbv2") {
        return sandbox_v2(state, template, theme, param);
    }
    let target = match template {
        "Sbv3QuestFinish" => 1,
        "Sbv3DeployBuilding" if param.get(1)? != "DECORATION" => return None,
        "Sbv3DeployBuilding" => positive_param(param, 2)?,
        _ => positive_param(param, 1)?,
    };
    let topic = ctx.sandbox_v3_topic(state, theme);
    let progress = match template {
        // 未进局时 summary.baseLv 可能已为 1，官服勋章仍为 0，须以主题档为准。
        "Sbv3BaseUpgrade" => topic.map_or(0, |topic| topic["base"]["level"].i64_or_zero().max(0)),
        "Sbv3QuestFinish" => {
            // V3 的 quest.complete 可存任务线 ID，例如 mainline4_7 属于 mainline4。
            let quest = required_param(param, 1)?;
            let line = quest.rsplit_once('_')
                .filter(|(_, tail)| !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()))
                .map_or(quest, |(line, _)| line);
            let group = &topic?["quest"];
            let completed = group["complete"].array_items().filter_map(Value::as_str)
                .any(|id| id == quest || id == line);
            let pending = group["pending"].array_items().any(|item| {
                item.field_str("id") == Some(quest) && item["state"].i64_or_zero() >= 1
            });
            i64::from(completed || pending)
        }
        "Sbv3BattleTaskCount" => achievement(topic?, "achieve_3_26", 50)?,
        "Sbv3ElectricScore" => achievement(topic?, "achieve_2_3", 4000)?,
        "Sbv3GainCookbook" => topic?["inventory"]["cookbook"].array_items().len() as i64,
        "Sbv3ClearDebris" => topic?["base"]["debris"].array_items().len() as i64,
        "Sbv3TechUnlock" => topic?["tech"]["unlock"].array_items().len() as i64,
        "Sbv3DeployBuilding" => {
            let prefix = format!("{theme}_building_base_decoration");
            topic?["base"]["building"].object_entries()
                .filter(|(id, _)| id.starts_with(&prefix))
                .map(|(_, entries)| entries.array_items().len() as i64)
                .sum()
        }
        "Sbv3PassDungeon" => {
            // 导入档只能推断难度通关下界，新局另计实际完成次数。
            let min_level = param.get(2).and_then(|value| value.parse().ok()).unwrap_or(0);
            let cleared = topic?["dungeon"]["difficulty"].object_entries().filter(|(id, entry)| {
                difficulty_level(id).is_none_or(|level| level >= min_level) && entry["state"].i64_or_zero() >= 2
            }).count() as i64;
            cleared.max(dungeon_count(state, theme, "dungeonClears", min_level).unwrap_or(0))
        }
        _ => return None,
    };
    Some((progress, target))
}
