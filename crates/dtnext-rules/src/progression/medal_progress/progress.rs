use super::*;

pub(super) fn evaluate_progress(
    pkg: &Package,
    ctx: &mut Ctx,
    state: &mut PlayerState,
    template: &str,
    param: &[String],
    now: i64,
) -> Option<Derived> {
    let (progress, target) = match template {
        template if template.starts_with("ActMultiV3") => {
            crate::multiplay_v3::missions::medal_progress(state, pkg, now, template, param)
        }
        activity::act44side::MEDAL_TEMPLATE
            if param.first().is_some_and(|id| id == crate::multiplay_verify2::ID) =>
        {
            crate::multiplay_verify2::missions::medal_progress(state, pkg, now, template, param)
        }
        "ActMultiplayVerify2StageTotalScore" | "ActMultiplayVerify2PassStageWithScore" => {
            crate::multiplay_verify2::missions::medal_progress(state, pkg, now, template, param)
        }
        "PlayerLevel" => {
            let level = state.get_i64(&["status", "level"]).unwrap_or(0);
            Some((level, param_num(param, 0, 0)))
        }
        "JoinGameDays" => {
            let register = state.get_i64(&["status", "registerTs"])?;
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
            // 满潜判定直接比较 potentialRank，官服存档中 rank=4 的干员尚未计入。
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
            let char_id = param.first()?.as_str();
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
            let group = param.first()?.as_str();
            let target = param_num(param, 1, 0);
            if group.is_empty() || target <= 0 {
                return None;
            }
            let point = state.get_i64(&["dungeon", "sixStar", "groups", group, "point"])?;
            Some((point, target))
        }
        "Rlv2KillWeather" | "Rlv2CopperDraw" | "Rlv2MoveByScrap" | "Rlv2TotemResonance"
        | "Rlv2GainCapsule" | "Rlv2SpecialZoneEnter" => {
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
        "Rlv2PassNode" | "Rlv2EndingCollect" | "Rlv2CollectRelic" | "Rlv2GetTeamReward" | "Rlv2BpLevel" => {
            let theme = param.first()?.as_str();
            let target = param.get(1)?.trim().parse::<i64>().ok()?;
            if theme.is_empty() || target <= 0 {
                return None;
            }
            let row = ctx.rlv2_theme(state, theme)?;
            let progress = match template {
                // 勋章只统计常规行动与实践者列表中的结局。
                "Rlv2EndingCollect" => row.ending_modes.len() as i64,
                "Rlv2CollectRelic" => row.relics_owned,
                "Rlv2GetTeamReward" => row.team_rewards,
                "Rlv2BpLevel" => rlv2_bp_level(pkg, theme, row.bp_point),
                _ => match theme {
                    "rogue_4" => counter_progress(&ctx.baselines, state, template, param, target)
                        .and_then(progress_pair)
                        .map_or(row.stage_sum, |(value, _)| row.stage_sum.max(value)),
                    "rogue_2" => row.stage_sum.max(rlv2::caerula_progress_value(state, "passedNodes")),
                    _ => row.stage_sum,
                },
            };
            Some((progress, target))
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
            (target > 0).then(|| (rlv2::caerula_progress_value(state, key), target))
        }
        "Rlv2UnlockBand" if param.first().is_some_and(|theme| theme == "rogue_2") => {
            let band = state.get(&["rlv2", "outer", "rogue_2", "collect", "band"])?;
            let count = band.as_object()?.iter().filter(|(id, row)| {
                rlv2::caerula_band_unlocked(id)
                    && row["state"].as_i64() == Some(1)
            }).count();
            Some((count as i64, param_num(param, 1, 0)))
        }
        name if name.starts_with("Sbv2") || name.starts_with("Sbv3") => {
            sandbox_progress(ctx, state, template, param)
        }
        "CharFavorCount" => {
            let need = param_num(param, 1, 200);
            let counts = ctx.favor.get_or_insert_with(|| {
                let chars = ctx.chars.get_or_init(|| char_entries(state));
                dtnext_rules_core::favor::percent_counts(pkg, chars.iter().map(|entry| entry.favor_points))
            });
            let hits = counts.iter().filter(|(percent, _)| *percent >= need).map(|(_, count)| count).sum();
            Some((hits, param_num(param, 0, 0)))
        }
        "MissionCompleteSome" => {
            // param = [分号分隔的任务列表, 需要数量]；目标取 param[1]（列表长度只是可选任务总数）。
            let raw = param.first().map(String::as_str).unwrap_or("");
            if raw.contains(';') {
                let (hits, total) = ctx.editions.mission_list(raw, &ctx.claimed);
                let target = param_num(param, 1, total);
                Some((hits, target))
            } else {
                Some((ctx.claimed.len() as i64, param_num(param, 0, 0)))
            }
        }

        "CrisisV2NodeSome" => {
            // 节点键格式为「地图 ID^节点键」，ACTIVED 待领取也算达成。
            let season_id = param.first()?.as_str();
            let nodes = param.get(1)?.as_str();
            if season_id.is_empty() || nodes.is_empty() {
                return None;
            }
            let season = ctx.crisis_v2.get_or_insert_with(|| load_crisis_v2(state)).get(season_id)?;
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
            // DimScoreTotal 要求同一局的完整分数，只有 DimScoreSome 能使用各维历史最高。
            let season_id = param.first()?.as_str();
            let raw_map = param.get(1)?.as_str();
            let map_id = raw_map.strip_prefix("level_").unwrap_or(raw_map);
            let need = param.get(3)?.trim().parse::<i64>().ok()?;
            if season_id.is_empty() || map_id.is_empty() || need <= 0 {
                return None;
            }
            let season = ctx.crisis_v2.get_or_insert_with(|| load_crisis_v2(state)).get(season_id)?;
            let permanent_map = ctx.defs.crisis_perm_maps.get(season_id).map(String::as_str);
            let dims = if permanent_map == Some(map_id) {
                if template == "CrisisV2DimScoreTotal" {
                    &season.score_total
                } else {
                    &season.score_single
                }
            } else {
                season.temp_scores.get(map_id)?
            };
            if dims.is_empty() {
                return None;
            }
            let reached = if template == "CrisisV2DimScoreTotal" {
                dims.iter().sum::<i64>()
            } else {
                dims.iter().copied().max()?
            };
            Some((i64::from(reached >= need), 1))
        }
        "CrisisTaskSome" | "CrisisUnlockPermRuneSome" => {
            let season_id = param.first()?.as_str();
            let ids = param.get(1)?;
            if season_id.is_empty() || ids.is_empty() {
                return None;
            }
            let season = ctx.crisis_v1.get_or_insert_with(|| load_crisis_v1(state)).get(season_id)?;
            let hits = ids.split(';').filter(|id| !id.is_empty()).filter(|&id| {
                if template == "CrisisTaskSome" {
                    season.tasks_done.contains(id)
                } else {
                    // 合约状态最低位代表已解锁。
                    season.rune_levels.get(id).is_some_and(|mask| mask & 1 != 0)
                }
            }).count();
            Some((hits as i64, param_num(param, 2, 0)))
        }
        "CrisisTempClearSome" => {
            let season_id = param.first()?;
            let rotations = param.get(1)?;
            let completed = ext::ext_get(state, &["crisis", "v1Progress", season_id, "completedRotations"])?;
            let hits = rotations.split(';').filter(|round| completed[*round].as_bool() == Some(true)).count() as i64;
            Some((hits, param_num(param, 2, 0)))
        }
        "TotalSimpleTokenCount" => {
            counter_progress(&ctx.baselines, state, template, param, param_num(param, 2, 0))
                .and_then(progress_pair)
        }
        "PassStageKilledTotal" => {
            counter_progress(&ctx.baselines, state, template, param, param_num(param, 3, 0))
                .and_then(progress_pair)
        }
        "CrisisUseAssist" | "CrisisV2UseAssist" => {
            counter_progress(&ctx.baselines, state, template, param, param_num(param, 1, 0))
                .and_then(progress_pair)
        }
        "CrisisStageScoreBeforeTime" => {
            // 存档只有赛季永久点数，无法逐关核对风险等级。
            let season_id = param.first()?.as_str();
            let threshold = param_num(param, 2, 0);
            let deadline = param
                .get(3)
                .and_then(|raw| raw.trim().parse::<i64>().ok())
                .unwrap_or(0);
            if season_id.is_empty() || threshold <= 0 {
                return None;
            }
            let &(permanent, _) = ctx.crisis_points
                .get_or_insert_with(|| load_crisis_points(state))
                .get(season_id)?;
            let in_window = deadline <= 0 || now <= deadline;
            Some((i64::from(in_window && permanent >= threshold), 1))
        }
        "RecalRuneStageScoreSome" => {
            let season_id = param.first()?.as_str();
            let stage_id = param.get(1)?.as_str();
            let threshold = param_num(param, 2, 0);
            if season_id.is_empty() || stage_id.is_empty() || threshold <= 0 {
                return None;
            }
            let record = state.get_i64(&["recalRune", "seasons", season_id, "stage", stage_id, "record"]).unwrap_or(0);
            Some((i64::from(record >= threshold), 1))
        }
        "CampaignsDiamondLimit" => {
            // 只有参战记录才能证明参与剿灭，getInfo 也会给新号建立上限字段。
            let target = param_num(param, 0, 0);
            if target <= 0 {
                return None;
            }
            let root = state.get(&["campaignsV2"])?;
            let participated = root["campaignCurrentFee"].as_i64().is_some_and(|fee| fee > 0)
                || root["instances"].as_object().is_some_and(|instances| {
                    instances.values().any(|entry| entry["maxKills"].as_i64().is_some_and(|kills| kills > 0))
                });
            participated.then(|| (crate::campaign::total_fee(&root, pkg), target))
        }
        _ => return ctx.editions.evaluate(state, template, param, &ctx.baselines),
    }?;
    Some(Derived::Progress { progress, target })
}
