//! 生息演算各主题的成就与进度回算。

use super::*;

/// Sbv3 成就桥接：读 `sandboxPerm.template.SANDBOX_V3.<主题>.collect`。
///
/// - `complete.achievement` 含 `achieve` ⇒ 该成就已完成，返回内容表阈值 `complete_threshold`
///   （成就阈值是「完成时已达」，只能当下界用）；
/// - 否则读 `pending.achievement[achieve] = [cur, max]` 的 `cur`；无条目/`cur<=0` 返回 `None`
///   （不让半程为 0 的勋章占条目）。
///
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
            // param = [主题, 目标等级]；进度 = 驻扎地等级 base.baseLv（客户端 BaseInfo.baseLv）。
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
            // param = [主题, 主线条件 id]；getMethod 是「完成全部主线剧情」，达成即 1/1。
            // Sbv2 的 quest.complete 存的是任务行 id（真实官服档 49 项里精确含 mainline3c），
            // 与参数完全同名，故精确相等即可；不存在 mainline3c_* 族，前缀匹配会放宽口径。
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
            // param = [主题, 菜谱数]；进度 = cook.book 的键数（已解锁的食品调和配方）。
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
            // param = [主题, 建筑 id]；getMethod 指「摆放作战中心」，判指定建筑是否已放在
            // 主地图任一节点（main.stage.node[*].building[].key）；参数为空时退化为「任一建筑」。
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
            // param = [主题, 难度 id]；getMethod 指「完成一次难度等级 3 的百变陌域探索」。
            // riftInfo.difficultyLvMax 的键是陌域地图 id、值是最高通关难度等级；内容表
            // riftDifficultyData.difficulty_3={riftId:"random_dungeon_1",difficultyLevel:3}，
            // 而 hunt_difficulty_3 属于狩猎陌域（hunt_dungeon_1），与百变陌域不是同一体系。
            // 故只统计 random_dungeon_* 地图的最高难度，hunt_dungeon_* 不计入。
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
            // param = [主题, 目标只数, 分号分隔的动物 id 清单]。已捕获动物有两个落点：
            // ① main.stage.node[*].animal[].enemy[]——兽栏已放入的猎获动物（官方真实档 1002.json
            //    HOME 节点含 sandbox_1_animal_7 count=1，且该档 _09 已达成）；
            // ② build.animal——背包里的动物道具库存（同上真实档 6 键值全 0）。
            // 导入档仅能从兽栏和仓库取下界。新捕捉记录可能与这两处重叠。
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
            let recorded = state.object_rows(&[crate::ext::EXT, "medal", "sandboxV2Catches", theme])
                .into_iter().flatten()
                .filter(|(id, _)| in_wanted(id))
                .filter_map(|(_, count)| count.as_i64())
                .fold(0i64, i64::saturating_add);
            Some((caught.max(recorded), target))
        }
        "Sbv2UnlockTech" => {
            // param = [主题, 科技节点数]；进度 = tech.unlock 的长度（已点亮技术脉络节点）。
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
            // param = [主题, 模式, 天数]；getMethod 是「单局险途测试演算生存 6 日」。
            // 险途最佳天数在 challenge.best.day（客户端 History.day；官方伪档 99999、真实档无
            // 险途记录时为 null）；当前进行中的险途局才读 main.game.day。
            // summary.SANDBOX_V2.<主题>.day/inChallenge 只是镜像，不作主来源。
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
            // param = [主题, 首领数]；进度 = base.bossKill 的长度（使生命值归零的无主地区块数）。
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
            // param = [主题, 目标等级]；进度 = 主题档的 base.level。
            //
            // 不能回退到 summary.SANDBOX_V3.<主题>.baseLv：官服真实档（2026-11-12 抓包）里
            // SANDBOX_V3.sandbox_2 整档为 null、summary.baseLv=1，而该勋章 val 是 [[0,5]]
            // ⇒ 官方只认主题档里的 base.level（无档 = 0），summary 是进局快照、不是勋章口径。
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
            // param = [主题, 主线终点任务 id]；getMethod 是「完成全部主线剧情」。
            // Sbv3 的 quest.complete 存的是 questLine id（客户端默认档为 mainline1..4），不是任务 id；
            // 内容表 sandbox_perm_table 的 questData[<任务 id>].questLine 给出映射（如
            // mainline4_7.questLine=mainline4）。本仓数据层暂无字典嵌套读取器，故用「任务 id 去掉
            // 末段数字得 line id」的等价推导；同时也接受服务端直接写入任务 id 的形态，并兼容
            // pending 中该任务 state>=1（COMPLETED）的中间态。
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
            // param = [主题, 食谱数]；进度 = inventory.cookbook 的长度（已解锁食谱）。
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
            // param = [主题, 地块数]；进度 = base.debris 的长度（每条是一个已清理地块坐标）。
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
            // param = [主题, 建筑类型, 数量]；getMethod「累计部署 3 个装饰建筑」。
            // base.building 的键是已摆放建筑的 itemId（值是该建筑的坐标/朝向列表）；
            // 当前主题的装饰建筑 itemId 以 <主题>_building_base_decoration 开头。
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
            // param = [主题, 次数, 难度下限]；getMethod「累计建设 N 次待开发区」。进度 =
            // 导入档保留难度通关下界，新局按实际完成次数累计。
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
            // param = [主题, 节点数]；进度 = tech.unlock 的长度（已点亮统筹系统节点）。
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
