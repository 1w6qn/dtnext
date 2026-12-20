use super::*;

// 已完成成就只保留达成标记，内容表阈值只能证明进度下界。
fn sandbox_v3_achievement(
    ctx: &mut Ctx,
    state: &mut PlayerState,
    theme: &str,
    achieve: &str,
    complete_threshold: i64,
) -> Option<i64> {
    let topic = ctx.sandbox_v3_topic(state, theme)?;
    let collect = topic.get("collect");
    let done = collect
        .and_then(|collect| collect.get("complete"))
        .and_then(|complete| complete.get("achievement"))
        .and_then(Value::as_array)
        .is_some_and(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .any(|id| id == achieve)
        });
    if done {
        return Some(complete_threshold);
    }
    let cur = collect
        .and_then(|collect| collect.get("pending"))
        .and_then(|pending| pending.get("achievement"))
        .and_then(|achievement| achievement.get(achieve))
        .and_then(Value::as_array)
        .and_then(|pair| pair.first())
        .and_then(Value::as_i64)
        .unwrap_or(0);
    (cur > 0).then_some(cur)
}

pub(super) fn sandbox_progress(
    ctx: &mut Ctx,
    state: &mut PlayerState,
    template: &str,
    param: &[String],
) -> Option<(i64, i64)> {
    match template {
        "Sbv2BattleFinishWithChar" | "Sbv2PassRiftCount" => {
            let index = if template == "Sbv2BattleFinishWithChar" { 2 } else { 1 };
            progress_pair(counter_progress(&ctx.baselines, state, template, param, param_num(param, index, 0))?)
        }
        "Sbv2UpgradeBase" => {
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            let topic = state.object_row(&["sandboxPerm", "template", "SANDBOX_V2", theme])?;
            let level = topic.member("base").and_then(|base| base.get_i64("baseLv")).unwrap_or(0);
            Some((level, target))
        }
        "Sbv2FinishQuest" => {
            // V2 的 quest.complete 保存任务行 ID，必须精确匹配。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let cond = param.get(1).map(String::as_str).unwrap_or("");
            if theme.is_empty() || cond.is_empty() {
                return None;
            }
            state.object_row(&["sandboxPerm", "template", "SANDBOX_V2", theme])?;
            let done = state.get(&["sandboxPerm", "template", "SANDBOX_V2", theme, "quest", "complete"])
                .as_ref().and_then(Value::as_array)
                .is_some_and(|list| list.iter().any(|item| item.as_str() == Some(cond)));
            Some((i64::from(done), 1))
        }
        "Sbv2UnlockCook" => {
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            state.object_row(&["sandboxPerm", "template", "SANDBOX_V2", theme])?;
            let count = state.object_len(&["sandboxPerm", "template", "SANDBOX_V2", theme, "cook", "book"])
                .unwrap_or(0) as i64;
            Some((count, target))
        }
        "Sbv2PlaceBuilding" => {
            let theme = param.first().map(String::as_str).unwrap_or("");
            let building_id = param.get(1).map(String::as_str).unwrap_or("");
            if theme.is_empty() {
                return None;
            }
            state.object_row(&["sandboxPerm", "template", "SANDBOX_V2", theme])?;
            let placed = state.object_rows(&["sandboxPerm", "template", "SANDBOX_V2", theme, "main", "stage", "node"])
                .is_some_and(|mut nodes| nodes.any(|(_, node)| {
                    node.get_value("building").as_ref().and_then(Value::as_array).is_some_and(|list| {
                        list.iter().any(|item| {
                            let key = item.get("key").and_then(Value::as_str).unwrap_or("");
                            building_id.is_empty() || key == building_id
                        })
                    })
                }));
            Some((i64::from(placed), 1))
        }
        "Sbv2PassRiftLevel" => {
            // 百变陌域与狩猎陌域各有难度体系，同级狩猎通关不能计入。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let difficulty = param.get(1).map(String::as_str).unwrap_or("");
            if theme.is_empty() {
                return None;
            }
            let need = difficulty
                .rsplit("_")
                .next()
                .and_then(|tail| tail.parse::<i64>().ok());
            state.object_row(&["sandboxPerm", "template", "SANDBOX_V2", theme])?;
            let done = state.object_rows(&["sandboxPerm", "template", "SANDBOX_V2", theme, "riftInfo", "difficultyLvMax"])
                .is_some_and(|mut levels| levels.any(|(id, level)| {
                    id.starts_with("random_dungeon_")
                        && need.is_none_or(|need| level.as_i64().is_some_and(|level| level >= need))
                }));
            Some((i64::from(done), 1))
        }
        "Sbv2CatchAnimal" => {
            // 导入档只能从兽栏和仓库推导捕获数下界，两者可能与新捕捉记录重叠。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            let wanted: Vec<&str> = param
                .get(2)
                .map(String::as_str)
                .unwrap_or("")
                .split(";")
                .filter(|id| !id.is_empty())
                .collect();
            let in_wanted = |id: &str| wanted.is_empty() || wanted.contains(&id);
            state.object_row(&["sandboxPerm", "template", "SANDBOX_V2", theme])?;
            let mut caught = 0i64;
            if let Some(nodes) = state.object_rows(&["sandboxPerm", "template", "SANDBOX_V2", theme, "main", "stage", "node"]) {
                for (_, node) in nodes {
                    let Some(Value::Array(animals)) = node.get_value("animal") else {
                        continue;
                    };
                    for animal in animals {
                        let Some(enemies) = animal.get("enemy").and_then(Value::as_array) else {
                            continue;
                        };
                        for enemy in enemies {
                            let id = enemy.get("id").and_then(Value::as_str).unwrap_or("");
                            if !in_wanted(id) {
                                continue;
                            }
                            caught += enemy.get("count").and_then(Value::as_i64).unwrap_or(0);
                        }
                    }
                }
            }
            if let Some(book) = state.object_rows(&["sandboxPerm", "template", "SANDBOX_V2", theme, "build", "animal"]) {
                for (id, count) in book {
                    if in_wanted(id) {
                        caught += count.as_i64().unwrap_or(0);
                    }
                }
            }
            let recorded = state.object_rows(&[ext::EXT, "medal", "sandboxV2Catches", theme])
                .into_iter().flatten()
                .filter(|(id, _)| in_wanted(id))
                .filter_map(|(_, count)| count.as_i64())
                .fold(0i64, i64::saturating_add);
            Some((caught.max(recorded), target))
        }
        "Sbv2UnlockTech" => {
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            state.object_row(&["sandboxPerm", "template", "SANDBOX_V2", theme])?;
            let count = state.get(&["sandboxPerm", "template", "SANDBOX_V2", theme, "tech", "unlock"])
                .as_ref().and_then(Value::as_array).map_or(0, |items| items.len() as i64);
            Some((count, target))
        }
        "Sbv2SurviveDays" => {
            // summary 仅是镜像，只有当前险途局的 main.game.day 能与历史最佳天数比较。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let mode = param.get(1).map(String::as_str).unwrap_or("");
            let target = param_num(param, 2, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            let topic = state.object_row(&["sandboxPerm", "template", "SANDBOX_V2", theme])?;
            let history_best = topic.member("challenge")
                .and_then(|challenge| challenge.member("best")?.get_i64("day"))
                .unwrap_or(0);
            let running = if mode == "challenge"
                && topic.member("status").and_then(|status| status.get_value("isChallenge")) == Some(Value::Bool(true))
            {
                topic.member("main")
                    .and_then(|main| main.member("game")?.get_i64("day"))
                    .unwrap_or(0)
            } else {
                0
            };
            Some((history_best.max(running), target))
        }
        "Sbv2KillBoss" => {
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            state.object_row(&["sandboxPerm", "template", "SANDBOX_V2", theme])?;
            let count = state.get(&["sandboxPerm", "template", "SANDBOX_V2", theme, "base", "bossKill"])
                .as_ref().and_then(Value::as_array).map_or(0, |items| items.len() as i64);
            Some((count, target))
        }
        "Sbv3BaseUpgrade" => {
            // 未进局时 summary.baseLv 可能已为 1，官服勋章仍为 0，须以主题档为准。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            let level = ctx.sandbox_v3_topic(state, theme)
                .and_then(|topic| {
                    topic
                        .get("base")
                        .and_then(|base| base.get("level"))
                        .and_then(Value::as_i64)
                })
                .unwrap_or(0);
            Some((level.max(0), target))
        }
        "Sbv3QuestFinish" => {
            // V3 的 quest.complete 可存任务线 ID，例如 mainline4_7 属于 mainline4。兼容直接记录的任务 ID。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let quest = param.get(1).map(String::as_str).unwrap_or("");
            if theme.is_empty() || quest.is_empty() {
                return None;
            }
            let line = quest
                .rsplit_once('_')
                .filter(|(_, tail)| !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()))
                .map(|(line, _)| line)
                .unwrap_or(quest);
            let topic = ctx.sandbox_v3_topic(state, theme)?;
            let group = topic.get("quest");
            let complete_done = group
                .and_then(|group| group.get("complete"))
                .and_then(Value::as_array)
                .is_some_and(|list| {
                    list.iter()
                        .filter_map(Value::as_str)
                        .any(|id| id == quest || id == line)
                });
            let pending_done = group
                .and_then(|group| group.get("pending"))
                .and_then(Value::as_array)
                .is_some_and(|list| {
                    list.iter().any(|item| {
                        item.get("id").and_then(Value::as_str) == Some(quest)
                            && item.get("state").and_then(Value::as_i64).unwrap_or(0) >= 1
                    })
                });
            Some((i64::from(complete_done || pending_done), 1))
        }
        "Sbv3BattleTaskCount" => {
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            let progress = sandbox_v3_achievement(ctx, state, theme, "achieve_3_26", 50)?;
            Some((progress, target))
        }
        "Sbv3DungeonKillEnemyType" => {
            let theme = param.first()?.as_str();
            let min_level = param_num(param, 1, 0);
            let target = param_num(param, 3, 0);
            if param.get(2)?.as_str() != "BOSS" || target <= 0 {
                return None;
            }
            let progress = state.get(&["dnExt", "sandboxV3", theme, "dungeonBossKills"])?;
            let count = progress.as_object()?.iter()
                .filter(|(key, _)| key.parse::<i64>().is_ok_and(|level| level >= min_level))
                .map(|(_, value)| value.as_i64().unwrap_or(0))
                .fold(0i64, i64::saturating_add);
            Some((count, target))
        }
        "Sbv3ElectricScore" => {
            // param = [主题, 产能]；getMethod「能源产能达到 3000」。
            // 产能进度保存在主题成就，完成阈值为 4000。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            let progress = sandbox_v3_achievement(ctx, state, theme, "achieve_2_3", 4000)?;
            Some((progress, target))
        }
        "Sbv3GainCookbook" => {
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            let topic = ctx.sandbox_v3_topic(state, theme)?;
            let count = topic
                .get("inventory")
                .and_then(|inventory| inventory.get("cookbook"))
                .and_then(Value::as_array)
                .map(|list| list.len() as i64)
                .unwrap_or(0);
            Some((count, target))
        }
        "Sbv3ClearDebris" => {
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            let topic = ctx.sandbox_v3_topic(state, theme)?;
            let count = topic
                .get("base")
                .and_then(|base| base.get("debris"))
                .and_then(Value::as_array)
                .map(|list| list.len() as i64)
                .unwrap_or(0);
            Some((count, target))
        }
        "Sbv3DeployBuilding" => {
            // base.building 按物品 ID 分组，每个坐标条目对应一座建筑。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let kind = param.get(1).map(String::as_str).unwrap_or("");
            let target = param_num(param, 2, 0);
            if theme.is_empty() || target <= 0 || kind != "DECORATION" {
                return None;
            }
            let prefix = format!("{theme}_building_base_decoration");
            let topic = ctx.sandbox_v3_topic(state, theme)?;
            let count = topic
                .get("base")
                .and_then(|base| base.get("building"))
                .and_then(Value::as_object)
                .map(|building| {
                    let mut hits = 0i64;
                    for (id, entries) in building {
                        if id.starts_with(&prefix) {
                            hits += entries.as_array().map_or(0, |entries| entries.len() as i64);
                        }
                    }
                    hits
                })
                .unwrap_or(0);
            Some((count, target))
        }
        "Sbv3PassDungeon" => {
            // 导入档只能推断难度通关下界，新局另计实际完成次数。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            let min_level = param
                .get(2)
                .and_then(|value| value.parse::<i64>().ok())
                .unwrap_or(0);
            let topic = ctx.sandbox_v3_topic(state, theme)?;
            let mut cleared = 0i64;
            if let Some(map) = topic
                .get("dungeon")
                .and_then(|dungeon| dungeon.get("difficulty"))
                .and_then(Value::as_object)
            {
                for (id, entry) in map {
                    let level = id
                        .rsplit("_")
                        .next()
                        .and_then(|tail| tail.parse::<i64>().ok())
                        .unwrap_or(min_level);
                    if level < min_level {
                        continue;
                    }
                    if entry.get("state").and_then(Value::as_i64).unwrap_or(0) >= 2 {
                        cleared += 1;
                    }
                }
            }
            if let Some(counts) = state.get(&["dnExt", "sandboxV3", theme, "dungeonClears"]) {
                let count = counts.as_object().into_iter().flatten()
                    .filter(|(key, _)| key.parse::<i64>().is_ok_and(|level| level >= min_level))
                    .map(|(_, value)| value.as_i64().unwrap_or(0))
                    .fold(0i64, i64::saturating_add);
                cleared = cleared.max(count);
            }
            Some((cleared, target))
        }
        "Sbv3TechUnlock" => {
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            let topic = ctx.sandbox_v3_topic(state, theme)?;
            let count = topic
                .get("tech")
                .and_then(|tech| tech.get("unlock"))
                .and_then(Value::as_array)
                .map(|list| list.len() as i64)
                .unwrap_or(0);
            Some((count, target))
        }
        _ => None,
    }
}
