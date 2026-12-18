//! 按模板回算进度和目标值。

use super::*;

/// 单个模板 → 当前进度/目标（进度条类）。返回 None 表示该模板本轮不处理。
pub(super) fn evaluate_progress(
    pkg: &Package,
    ctx: &mut Ctx,
    state: &mut PlayerState,
    template: &str,
    param: &[String],
    now: i64,
) -> Option<(i64, i64)> {
    match template {
        template if template.starts_with("ActMultiV3") => {
            crate::mission::multiplay_v3_medal_progress(state, pkg, now, template, param)
        }
        "ActMultiplayVerify2StageTotalScore" | "ActMultiplayVerify2PassStageWithScore" => {
            crate::mission::multiplay_verify2_medal_progress(state, pkg, now, template, param)
        }
        "PlayerLevel" => {
            let level = state.get_i64(&["status", "level"]).unwrap_or(0);
            Some((level, param_num(param, 0, 0)))
        }
        "JoinGameDays" => {
            let register = state.get_i64(&["status", "registerTs"]).unwrap_or(0);
            if register <= 0 {
                return None;
            }
            let target = param_num(param, 0, 0);
            if target <= 0 {
                return None;
            }
            Some((join_game_days(register, now), target))
        }
        "CharNum" => {
            let count = ctx.chars.get_or_init(|| char_entries(state)).len() as i64;
            Some((count, param_num(param, 0, 0)))
        }
        "GotChars" => {
            let raw = param.first().map(String::as_str).unwrap_or("");
            let chars = ctx.chars.get_or_init(|| char_entries(state));
            if raw.contains(';') {
                let wanted: Vec<&str> = raw.split(';').filter(|s| !s.is_empty()).collect();
                let hits = chars
                    .iter()
                    .filter(|entry| {
                        entry.id.as_deref().is_some_and(|id| wanted.contains(&id))
                    })
                    .count() as i64;
                Some((hits, wanted.len() as i64))
            } else {
                let need = param_num(param, 1, 5);
                let hits = chars
                    .iter()
                    .filter(|entry| {
                        entry.id.as_deref().is_some_and(|id| char_rarity(pkg, id) >= need)
                    })
                    .count() as i64;
                Some((hits, param_num(param, 0, 0)))
            }
        }
        "CharEvolveCount" => {
            let need = param_num(param, 1, 2);
            let hits = ctx
                .chars.get_or_init(|| char_entries(state))
                .iter()
                .filter(|entry| entry.phase >= need)
                .count() as i64;
            Some((hits, param_num(param, 0, 0)))
        }
        "CharPotential" => {
            // param = [分号分隔的干员清单, 潜能等级]；getMethod 文案是「…并提升潜能至满级」，
            // 官服档 char_286_cast3 的 potentialRank 为 4，medal_growth_potential_03 仍为 0/2，判定时不加一。
            let need = param_num(param, 1, 5);
            let raw = param.first().map(String::as_str).unwrap_or("");
            let wanted: Vec<&str> = raw.split(';').filter(|s| !s.is_empty()).collect();
            if !wanted.is_empty() {
                let hits = ctx
                    .chars.get_or_init(|| char_entries(state))
                    .iter()
                    .filter(|entry| {
                        entry.id.as_deref().is_some_and(|id| wanted.contains(&id))
                            && entry.potential >= need
                    })
                    .count() as i64;
                Some((hits, wanted.len() as i64))
            } else {
                let hits = ctx
                    .chars.get_or_init(|| char_entries(state))
                    .iter()
                    .filter(|entry| entry.potential >= need)
                    .count() as i64;
                Some((hits, param_num(param, 0, 0)))
            }
        }
        "CharSkillSpecCount" => {
            let need = param_num(param, 1, 3);
            let hits = ctx
                .chars.get_or_init(|| char_entries(state))
                .iter()
                .filter(|entry| entry.highest_spec.is_some_and(|level| level >= need))
                .count() as i64;
            Some((hits, param_num(param, 0, 0)))
        }
        "CharSkillCount" => {
            // param = [目标人数, 技能等级]（官服文案「拥有 N 名技能等级 Rank7 的干员」）。
            // 进度 = mainSkillLvl >= 等级的干员数；upgradeSkill 会写该字段，syncData 回算即推进。
            let target = param_num(param, 0, 0);
            let need = param_num(param, 1, 7);
            if target <= 0 {
                return None;
            }
            let hits = ctx
                .chars.get_or_init(|| char_entries(state))
                .iter()
                .filter(|entry| entry.skill_level >= need)
                .count() as i64;
            Some((hits, target))
        }
        "CharEvolvePhase" => {
            // param = [干员 id, 精英化阶段]：注意 param[0] 是干员而不是目标数量
            //（参考实现按 parseInt 解析会得到 NaN，这里按数据语义）。
            let char_id = param.first().map(String::as_str).unwrap_or("");
            let need = param_num(param, 1, 2);
            if char_id.is_empty() {
                return None;
            }
            let hit = ctx.chars.get_or_init(|| char_entries(state)).iter().any(|entry| {
                entry.id.as_deref() == Some(char_id)
                    && entry.phase >= need
            });
            Some((i64::from(hit), 1))
        }
        "GainSixStarGroupPoint" => {
            // param = [章节组（main_15/16/17）, 积分目标]；数据源 dungeon.sixStar.groups.<group>.point
            //（客户端 PlayerSixStarMilestone.point）。官方六星里程碑计点由通关事件累加，
            // 本仓暂不实现计点写入，故该模板只服务导入档 / 已有点数的存档。
            let group = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if group.is_empty() || target <= 0 {
                return None;
            }
            let point = state
                .get(&["dungeon", "sixStar", "groups", group, "point"])
                .and_then(|value| value.as_i64())?;
            Some((point, target))
        }
        "Rlv2KillWeather" => {
            counter_progress(&ctx.baselines, state, template, param, param_num(param, 1, 0))
                .and_then(progress_pair)
        }
        "PermUpgrade" | "UseAlchemy" | "Rlv2Recruit" | "Rlv2PassZone" | "Rlv2FinishBattleWithSpecChar"
            if param.first().is_some_and(|theme| theme == "rogue_4") =>
        {
            let target_index = match template {
                "Rlv2PassZone" => 2,
                "Rlv2FinishBattleWithSpecChar" => 3,
                _ => 1,
            };
            counter_progress(&ctx.baselines, state, template, param, param_num(param, target_index, 0))
                .and_then(progress_pair)
        }
        "Rlv2PassNode" => {
            // param = [主题, 节点数]。进度 = record.stageCnt 各关通关次数合计
            //（官服档 val 是达成时冻结值，当前合计只会更大；主题不存在 = 不处理）。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            let stage_sum = ctx.rlv2_theme(state, theme)?.stage_sum;
            let passed = if theme == "rogue_4" {
                stage_sum.max(counter_progress(&ctx.baselines, state, template, param, target)
                    .and_then(progress_pair).map(|(value, _)| value).unwrap_or(0))
            } else if theme == "rogue_2" {
                stage_sum.max(crate::rlv2::caerula_progress_value(state, "passedNodes"))
            } else {
                stage_sum
            };
            Some((passed, target))
        }
        "Rlv2EndingCollect" => {
            // param = [主题, 结局种数]；官服文案限定「常规行动或实践者列表下」，
            // 因此只并集 NORMAL 与 MONTH_TEAM 两个模式的 endingCnt（EASY/CHALLENGE/HARD 不计）。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            let row = ctx.rlv2_theme(state, theme)?;
            Some((row.ending_modes.len() as i64, target))
        }
        "Rlv2EndingWithModeGrade" if param.first().is_some_and(|theme| matches!(theme.as_str(), "rogue_2" | "rogue_4" | "rogue_6")) => {
            let target = param_num(param, 2, 0);
            if target <= 0 { return None; }
            let row = ctx.rlv2_theme(state, param.first()?)?;
            let best = param.get(1)?.split(',')
                .filter_map(|mode| row.ending_grade.get(mode))
                .copied().max().unwrap_or(0);
            Some((best, target))
        }
        "Rlv2PassZone" | "Rlv2CompleteNodeMission" | "Rlv2Recruit" | "Rlv2FinishBattleWithSpecChar"
            if param.first().is_some_and(|theme| theme == "rogue_2") =>
        {
            let (key, target) = match template {
                "Rlv2PassZone" => ("passedZone3", param_num(param, 2, 0)),
                "Rlv2CompleteNodeMission" => ("nodeMissions", param_num(param, 1, 0)),
                "Rlv2Recruit" => ("recruits", param_num(param, 1, 0)),
                _ => ("highmoreWins", param_num(param, 3, 0)),
            };
            (target > 0).then(|| (crate::rlv2::caerula_progress_value(state, key), target))
        }
        "Rlv2UnlockBand" if param.first().is_some_and(|theme| theme == "rogue_2") => {
            let band = state.get(&["rlv2", "outer", "rogue_2", "collect", "band"])?;
            let count = band.as_object()?.iter().filter(|(id, row)| {
                crate::rlv2::caerula_band_unlocked(id)
                    && row["state"].as_i64() == Some(1)
            }).count();
            Some((count as i64, param_num(param, 1, 0)))
        }
        "Rlv2CollectRelic" => {
            // param = [主题, 收藏品数]；进度 = collect.relic 里 state == 2（已收进编目）的件数。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            let row = ctx.rlv2_theme(state, theme)?;
            Some((row.relics_owned, target))
        }
        "Rlv2GetTeamReward" => {
            // param = [主题, 次数]；进度 = monthTeam.reward 的键数（不同实践者列表各一次）。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            let row = ctx.rlv2_theme(state, theme)?;
            Some((row.team_rewards, target))
        }
        "Rlv2BpLevel" => {
            // param = [主题, 等级]；进度 = bp.point 按内容表 milestones 的 tokenNum 阈值换算出的等级。
            let theme = param.first().map(String::as_str).unwrap_or("");
            let target = param_num(param, 1, 0);
            if theme.is_empty() || target <= 0 {
                return None;
            }
            let row = ctx.rlv2_theme(state, theme)?;
            let level = rlv2_bp_level(pkg, theme, row.bp_point);
            Some((level, target))
        }
        name if name.starts_with("Sbv2") || name.starts_with("Sbv3") => {
            sandbox_progress(ctx, state, template, param)
        }
        "CharFavorCount" => {
            let need = param_num(param, 1, 200);
            let counts = ctx.favor.get_or_insert_with(|| {
                let chars = ctx.chars.get_or_init(|| char_entries(state));
                crate::progression::favor::percent_counts(pkg, chars.iter().map(|entry| entry.favor_points))
            });
            let hits = counts.iter().filter(|(percent, _)| *percent >= need).map(|(_, count)| count).sum();
            Some((hits, param_num(param, 0, 0)))
        }
        "MissionCompleteSome" => {
            // param = [分号分隔的任务列表, 需要数量]；目标取 param[1]（列表长度只是可选任务总数）。
            let raw = param.first().map(String::as_str).unwrap_or("");
            if raw.contains(';') {
                let original = raw.starts_with("13sreActivity_")
                    && crate::act13side::reward_period_id(pkg, now) == Some(crate::act13side::ORIGINAL);
                let mut total = 0;
                let mut hits = 0;
                for id in raw.split(';').filter(|id| !id.is_empty()) {
                    total += 1;
                    let claimed = if original {
                        id.strip_prefix("13sreActivity_").is_some_and(|suffix| {
                            ctx.claimed.contains(&format!("13sideActivity_{suffix}"))
                        })
                    } else {
                        ctx.claimed.contains(id)
                    };
                    hits += i64::from(claimed);
                }
                let target = param_num(param, 1, total);
                Some((hits, target))
            } else {
                Some((ctx.claimed.len() as i64, param_num(param, 0, 0)))
            }
        }

        "CrisisV2NodeSome" => {
            // param = [赛季 id, 分号分隔的节点清单（<地图 id>^<节点键>）, 目标节点数]。
            // 「达成」按存档 state ≥ 1 计（ACTIVED 待领取也算，与参考实现阈值一致）：
            // 主测试地在 permanent.{challenge,runePack,reward}，轮换测试地在 temporary.<map>.challenge。
            let season_id = param.first().map(String::as_str).unwrap_or("");
            let nodes = param.get(1).map(String::as_str).unwrap_or("");
            if season_id.is_empty() || nodes.is_empty() {
                return None;
            }
            if ctx.crisis_v2.is_none() {
                ctx.crisis_v2 = Some(load_crisis_v2(state));
            }
            let Some(season) = ctx.crisis_v2.as_ref().and_then(|map| map.get(season_id)) else {
                return None;
            };
            let permanent_map = ctx.defs.crisis_perm_maps.get(season_id).map(String::as_str);
            let mut hits = 0i64;
            let mut listed = 0i64;
            for node in nodes.split(';').filter(|node| !node.is_empty()) {
                listed += 1;
                let Some((map_id, key)) = node.split_once('^') else {
                    continue;
                };
                let done = if permanent_map == Some(map_id) {
                    season.permanent_challenge.contains(key)
                        || season.rune_pack.contains(key)
                        || season.reward_done.contains(key)
                } else {
                    season
                        .temp_challenge
                        .get(map_id)
                        .is_some_and(|done| done.contains(key))
                };
                if done {
                    hits += 1;
                }
            }
            Some((hits, param_num(param, 2, listed)))
        }
        "CrisisV2DimScoreTotal" | "CrisisV2DimScoreSome" => {
            // param = [赛季 id, 主测试地关卡 id（level_ 前缀）, 维度表, 分数门槛]；目标恒 1。
            // DimScoreTotal = 「单局各维之和 ≥ 门槛」，读取最佳单局完整分数组。
            // DimScoreSome = 「任一维历史最高 ≥ 门槛」，读取各维历史最高。
            let season_id = param.first().map(String::as_str).unwrap_or("");
            let raw_map = param.get(1).map(String::as_str).unwrap_or("");
            let map_id = raw_map.strip_prefix("level_").unwrap_or(raw_map);
            let need = param.get(3).and_then(|raw| raw.trim().parse::<i64>().ok());
            if season_id.is_empty() || map_id.is_empty() {
                return None;
            }
            let Some(need) = need else {
                return None;
            };
            if need <= 0 {
                return None;
            }
            if ctx.crisis_v2.is_none() {
                ctx.crisis_v2 = Some(load_crisis_v2(state));
            }
            let Some(season) = ctx.crisis_v2.as_ref().and_then(|map| map.get(season_id)) else {
                return None;
            };
            let permanent_map = ctx.defs.crisis_perm_maps.get(season_id).map(String::as_str);
            let dims = if permanent_map == Some(map_id) {
                Some(if template == "CrisisV2DimScoreTotal" {
                    &season.score_total
                } else {
                    &season.score_single
                })
            } else {
                season.temp_scores.get(map_id)
            };
            let Some(dims) = dims else {
                return None;
            };
            if dims.is_empty() {
                return None;
            }
            let reached = if template == "CrisisV2DimScoreTotal" {
                dims.iter().sum::<i64>()
            } else {
                dims.iter().copied().max().unwrap_or(0)
            };
            Some((i64::from(reached >= need), 1))
        }
        "CrisisTaskSome" => {
            // param = [赛季 id, 分号分隔的常驻任务 id 清单, 目标任务数]；
            // 领取奖励后计入完成数。
            let season_id = param.first().map(String::as_str).unwrap_or("");
            let tasks = param.get(1).map(String::as_str).unwrap_or("");
            if season_id.is_empty() || tasks.is_empty() {
                return None;
            }
            if ctx.crisis_v1.is_none() {
                ctx.crisis_v1 = Some(load_crisis_v1(state));
            }
            let Some(season) = ctx.crisis_v1.as_ref().and_then(|map| map.get(season_id)) else {
                return None;
            };
            let hits = tasks
                .split(';')
                .filter(|task| !task.is_empty())
                .filter(|task| season.tasks_done.contains(*task))
                .count() as i64;
            Some((hits, param_num(param, 2, 0)))
        }
        "CrisisTempClearSome" => {
            let season_id = param.first()?;
            let rotations = param.get(1)?;
            let completed = crate::ext::ext_get(state, &["crisis", "v1Progress", season_id, "completedRotations"])?;
            let hits = rotations.split(';').filter(|round| completed[*round].as_bool() == Some(true)).count() as i64;
            Some((hits, param_num(param, 2, 0)))
        }
        "CrisisUnlockPermRuneSome" => {
            // param = [赛季 id, 分号分隔的 3 级词条 id 清单, 目标词条数]；
            // 合约状态最低位代表已解锁。
            let season_id = param.first().map(String::as_str).unwrap_or("");
            let runes = param.get(1).map(String::as_str).unwrap_or("");
            if season_id.is_empty() || runes.is_empty() {
                return None;
            }
            if ctx.crisis_v1.is_none() {
                ctx.crisis_v1 = Some(load_crisis_v1(state));
            }
            let Some(season) = ctx.crisis_v1.as_ref().and_then(|map| map.get(season_id)) else {
                return None;
            };
            let hits = runes
                .split(';')
                .filter(|rune| !rune.is_empty())
                .filter(|rune| season.rune_levels.get(*rune).is_some_and(|mask| mask & 1 != 0))
                .count() as i64;
            Some((hits, param_num(param, 2, 0)))
        }
        "TotalSimpleTokenCount" => {
            // param = [活动 id, 战斗统计键, 目标计数, (排除关卡清单)]：累计触发次数达目标。
            counter_progress(&ctx.baselines, state, template, param, param_num(param, 2, 0))
                .and_then(progress_pair)
        }
        "PassStageKilledTotal" => {
            // param = [通关门槛, 关卡清单, 敌人清单, 目标击杀数]：累计击杀清单内敌人达目标。
            counter_progress(&ctx.baselines, state, template, param, param_num(param, 3, 0))
                .and_then(progress_pair)
        }
        "ActivityKilledTotal" => {
            // param = [活动, 敌人清单(;), 目标击杀数]
            counter_progress(&ctx.baselines, state, template, param, param_num(param, 2, 0))
                .and_then(progress_pair)
        }
        "ActivityBattleHeal" => {
            // param = [活动, 目标治疗量]
            counter_progress(&ctx.baselines, state, template, param, param_num(param, 1, 0))
                .and_then(progress_pair)
        }
        "ActivityHoldTaichi" if crate::act9d0::rewarding(pkg, param.first()?, now) => {
            counter_progress(&ctx.baselines, state, template, param, param_num(param, 1, 0))
                .and_then(progress_pair)
        }
        "ActivityCutTree" | "ActivityConfinementTotal" | "Act25SideSimpleEventAtLeast" => {
            // param = [活动, 装置/统计键, 目标累计数]
            counter_progress(&ctx.baselines, state, template, param, param_num(param, 2, 0))
                .and_then(progress_pair)
        }
        "ActVecBreakV2SimpleEventAtLeast" => {
            // param = [活动, 未解析参数位(1/3), 统计键, 目标累计数]
            counter_progress(&ctx.baselines, state, template, param, param_num(param, 3, 0))
                .and_then(progress_pair)
        }
        "CrisisUseAssist" | "CrisisV2UseAssist" | crate::act46side::MEDAL_TEMPLATE => {
            counter_progress(&ctx.baselines, state, template, param, param_num(param, 1, 0))
                .and_then(progress_pair)
        }
        crate::act38side::MEDAL_TEMPLATE => Some((
            crate::act38side::medal_progress(state, pkg, now, param.first()?)?,
            param_num(param, 1, 0),
        )),
        "CrisisStageScoreBeforeTime" => {
            // param = [赛季 id, 关卡 id, 分数门槛, 截止时间戳]：赛季历史最高单场风险等级
            // >= 门槛且当前时刻不晚于截止时间即达成（deadline <= 0 表示不限时）。
            // 不校验关卡：存档只有赛季永久点数，没有逐关记录（slice120 风险 §8）。
            let season_id = param.first().map(String::as_str).unwrap_or("");
            let threshold = param_num(param, 2, 0);
            let deadline = param
                .get(3)
                .and_then(|raw| raw.trim().parse::<i64>().ok())
                .unwrap_or(0);
            if season_id.is_empty() || threshold <= 0 {
                return None;
            }
            if ctx.crisis_points.is_none() {
                ctx.crisis_points = Some(load_crisis_points(state));
            }
            let Some((permanent, _temporary)) = ctx
                .crisis_points
                .as_ref()
                .and_then(|map| map.get(season_id).copied())
            else {
                return None;
            };
            let in_window = deadline <= 0 || now <= deadline;
            Some((i64::from(in_window && permanent >= threshold), 1))
        }
        "RecalRuneStageScoreSome" => {
            // param = [赛季 id, 关卡 id, 分数门槛]：该关历史最高分 record >= 门槛即达成。
            // 存档路径与 recal_rune.rs ensure_stage_entry 一致。
            let season_id = param.first().map(String::as_str).unwrap_or("");
            let stage_id = param.get(1).map(String::as_str).unwrap_or("");
            let threshold = param_num(param, 2, 0);
            if season_id.is_empty() || stage_id.is_empty() || threshold <= 0 {
                return None;
            }
            let record = state
                .get(&[
                    "recalRune",
                    "seasons",
                    season_id,
                    "stage",
                    stage_id,
                    "record",
                ])
                .and_then(|value| value.as_i64())
                .unwrap_or(0);
            Some((i64::from(record >= threshold), 1))
        }
        "CampaignsDiamondLimit" => {
            // param = [本周合成玉上限]：官方在剿灭扫荡结算时写 val=本周上限（绝对量）。
            // 回算收紧为「分区存在 + 有参战记录 + 上限 >= 目标」，避免新号仅 getInfo
            // 建键就发章（slice120 裁决 b）。
            let target = param_num(param, 0, 0);
            if target <= 0 {
                return None;
            }
            let Some(Value::Object(root)) = state.get(&["campaignsV2"]) else {
                return None;
            };
            let participated = root
                .get("campaignCurrentFee")
                .and_then(Value::as_i64)
                .unwrap_or(0)
                > 0
                || root
                    .get("instances")
                    .and_then(Value::as_object)
                    .map(|instances| {
                        instances.values().any(|entry| {
                            entry.get("maxKills").and_then(Value::as_i64).unwrap_or(0) > 0
                        })
                    })
                    .unwrap_or(false);
            if !participated {
                return None;
            }
            let total_fee = match root.get("campaignTotalFee").and_then(Value::as_i64) {
                Some(value) if value > 0 => value,
                _ => 1800,
            };
            Some((total_fee, target))
        }
        "ActivityUnlockSiracusaArea" => {
            // param = [分号分隔的区域 id 清单, 目标数量]；`siracusaMap.area` 里值 > 0 的区域
            // 视为已解锁（真实档 9/9，与官服 val=[[9,9]] 零差异）。
            let wanted = split_stat_list(param.first().map(String::as_str).unwrap_or(""));
            if wanted.is_empty() {
                return None;
            }
            let target = match param_num(param, 1, 0) {
                value if value > 0 => value,
                _ => wanted.len() as i64,
            };
            let Some(Value::Object(area)) = state.get(&["siracusaMap", "area"]) else {
                return None;
            };
            let progress = wanted
                .iter()
                .filter(|id| area.get(id.as_str()).and_then(Value::as_i64).unwrap_or(0) > 0)
                .count() as i64;
            Some((progress, target))
        }
        "Act25SideFinInvestigation" => {
            let edition = crate::act25side::content::edition_at(pkg, now, true)?;
            let target = param_num(param, 0, 0);
            (target > 0).then(|| (crate::act25side::completed_areas(state, edition), target))
        }
        "ActivityLikeOperaComment" => {
            // param = [目标点赞数]；进度 = `siracusaMap.opera.like` 的键数（真实档 10/10）。
            let target = param_num(param, 0, 0);
            if target <= 0 {
                return None;
            }
            let Some(Value::Object(like)) = state.get(&["siracusaMap", "opera", "like"]) else {
                return None;
            };
            Some((like.len() as i64, target))
        }
        "ActivityTechTreeActive" => {
            crate::act17side::medal_group(pkg, now)?;
            let wanted = split_stat_list(param.first().map(String::as_str).unwrap_or(""));
            if wanted.is_empty() {
                return None;
            }
            let target = match param_num(param, 1, 0) {
                value if value > 0 => value,
                _ => wanted.len() as i64,
            };
            let Some(Value::Object(trees)) = state.get(&["deepSea", "techTrees"]) else {
                return None;
            };
            let progress = wanted
                .iter()
                .filter(|id| trees.get(id.as_str()).and_then(|tree| tree["state"].as_i64()) == Some(2))
                .count() as i64;
            Some((progress, target))
        }
        "ActivityTreasureGain" => {
            let wanted = split_stat_list(param.first().map(String::as_str).unwrap_or(""));
            if wanted.is_empty() {
                return None;
            }
            let target = match param_num(param, 1, 0) {
                value if value > 0 => value,
                _ => wanted.len() as i64,
            };
            let progress = crate::act17side::medal_treasure_count(state, pkg, now, &wanted)?;
            Some((progress, target))
        }
        "CharmUnlock" => {
            // param = [分号分隔的标志物 id 清单, 目标数量]；官服语义是**活动期内新解锁**的标志物数，
            // 不是拥有量：真实存档 `charm.charms` 恰好 48 键 = 清单全部 id（值全为 1），官服 val
            // 却是 [[1,48]] fts=-1（2026-11-12 官服存档对拍）。按拥有量回算会把这两枚一律点亮，
            // 属于确定性误达成。存档里没有「获得时间」、本仓也没有解锁标志物的事件端点 ⇒
            // 无法重算，退出回算保留存档原值（等有事件源再按活动窗口累加）。
            None
        }
        "GainCarAccessories" => None,
        "ActivityFinishCharCardTask" => {
            // param = [目标角色数]；进度 = `siracusaMap.card` 里「全部任务环 state==3」的角色数
            // （真实档 10/10，与第二枚官服 val=[[10,10]] 一致；第一枚官服 [[7,7]] 是事件时点
            // 冻结值——回算只会更高，已达成条目因 `fts>0` 冻结不受影响，记 WEAK）。
            let target = param_num(param, 0, 0);
            if target <= 0 {
                return None;
            }
            let Some(Value::Object(cards)) = state.get(&["siracusaMap", "card"]) else {
                return None;
            };
            let mut progress = 0i64;
            for card in cards.values() {
                let Some(rings) = card.get("taskRing").and_then(Value::as_object) else {
                    continue;
                };
                if rings.is_empty() {
                    continue;
                }
                let finished = rings
                    .values()
                    .all(|ring| ring.get("state").and_then(Value::as_i64).unwrap_or(0) >= 3);
                if finished {
                    progress += 1;
                }
            }
            Some((progress, target))
        }
        "ActVecBreakV2PassStageBeforeTime" => {
            // param = [活动 id, 通关门槛, 分号分隔的核心突破关卡清单, 截止时间戳]；语义是
            // 「在活动开始一周内 3★ 完成全部核心突破关」，因此目标 = 清单关数（数据没有单独的目标位）。
            // 截止时间之后的同步不再处理：既不可能再达成，也不把已有 val 改小（进度只增不减由
            // refresh 保证，这里直接返回 None 保留存档原值）。
            let gate = param_num(param, 1, 3).max(2);
            let wanted = split_stat_list(param.get(2).map(String::as_str).unwrap_or(""));
            if wanted.is_empty() {
                return None;
            }
            let deadline = param
                .get(3)
                .and_then(|raw| raw.trim().parse::<i64>().ok())
                .unwrap_or(0);
            if deadline > 0 && now > deadline {
                return None;
            }
            if state.get(&["dungeon", "stages"]).is_none() {
                return None;
            }
            let progress = wanted
                .iter()
                .filter(|id| {
                    state
                        .get_i64(&["dungeon", "stages", id.as_str(), "state"])
                        .unwrap_or(0)
                        >= gate
                })
                .count() as i64;
            Some((progress, wanted.len() as i64))
        }
        "ActVecBreakV2PassStageWithBuff" => {
            // param = [通关门槛, 分号分隔的核心突破关卡清单, 目标数量, 分号分隔的允许补给 rune 清单]；
            // 语义「活动期间 3★ 完成全部核心突破关，且首通时携带的战备补给都在允许集合内」。
            // 本仓在 vec_break 进攻首通时把开战瞬间的 activatedBuff 快照写进
            // dnExt.vecBreak.medalClear.<stageId>，这里只做集合判定：
            // - 缺记录（旧档 / 非 vecBreak 路径通关）= 未达成，不回算；
            // - 快照越界 = 该关永久不计（重打不是首通，官服同样不可补救）。
            let mut index = 0usize;
            while index < param.len() && param[index].trim().parse::<i64>().is_err() {
                index += 1;
            }
            let wanted = split_stat_list(param.get(index + 1).map(String::as_str).unwrap_or(""));
            let allowed = split_stat_list(param.get(index + 3).map(String::as_str).unwrap_or(""));
            if wanted.is_empty() || allowed.is_empty() {
                return None;
            }
            let target = match param_num(param, index + 2, 0) {
                value if value > 0 => value,
                _ => wanted.len() as i64,
            };
            let progress = wanted
                .iter()
                .filter(|id| {
                    crate::vec_break::stored_medal_clear(state, id)
                        .map(|snapshot| {
                            snapshot
                                .iter()
                                .all(|rune| allowed.iter().any(|known| known == rune))
                        })
                        .unwrap_or(false)
                })
                .count() as i64;
            Some((progress, target))
        }
        _ => None,
    }
}
