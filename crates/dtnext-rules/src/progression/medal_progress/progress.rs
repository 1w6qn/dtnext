use super::*;

fn roster_progress(
    pkg: &Package,
    chars: &[MedalChar],
    template: &str,
    param: &[String],
) -> Option<(i64, i64)> {
    fn count(chars: &[MedalChar], matches: impl Fn(&MedalChar) -> bool) -> i64 {
        chars.iter().filter(|entry| matches(entry)).count() as i64
    }
    let raw = param.first().map_or("", String::as_str);
    let target = param_num(param, 0, 0);
    let need = param_num(param, 1, match template {
        "CharEvolveCount" | "CharEvolvePhase" => 2,
        "CharSkillSpecCount" => 3,
        "CharSkillCount" => 7,
        _ => 5,
    });
    let hits = match template {
        "CharNum" => chars.len() as i64,
        "CharEvolveCount" => count(chars, |entry| entry.phase >= need),
        "CharSkillSpecCount" => count(chars, |entry| entry.highest_spec.is_some_and(|level| level >= need)),
        "CharSkillCount" if target > 0 => count(chars, |entry| entry.skill_level >= need),
        "CharEvolvePhase" if !raw.is_empty() => {
            let hit = chars.iter().any(|entry| entry.id.as_deref() == Some(raw) && entry.phase >= need);
            return Some((i64::from(hit), 1));
        }
        "GotChars" if !raw.contains(';') => count(chars, |entry| {
            entry.id.as_deref().is_some_and(|id| char_rarity(pkg, id) >= need)
        }),
        "GotChars" | "CharPotential" => {
            let ids: Vec<_> = raw.split(';').filter(|s| !s.is_empty()).collect();
            // 满潜判定直接比较 potentialRank，官服存档中 rank=4 的干员尚未计入。
            let potential = template == "CharPotential";
            if potential && ids.is_empty() {
                return Some((count(chars, |entry| entry.potential >= need), target));
            }
            let hits = count(chars, |entry| {
                entry.id.as_deref().is_some_and(|id| ids.contains(&id))
                    && (!potential || entry.potential >= need)
            });
            return Some((hits, ids.len() as i64));
        }
        _ => return None,
    };
    Some((hits, target))
}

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
        "PlayerLevel" => Some((state.get_i64_or_zero(&["status", "level"]), param_num(param, 0, 0))),
        "JoinGameDays" => {
            let register = state.get_i64(&["status", "registerTs"]).filter(|&ts| ts > 0)?;
            Some((join_game_days(register, now), positive_param(param, 0)?))
        }
        "CharNum" | "GotChars" | "CharEvolveCount" | "CharPotential" | "CharSkillSpecCount"
        | "CharSkillCount" | "CharEvolvePhase" => {
            let chars = ctx.chars.get_or_init(|| char_entries(state));
            roster_progress(pkg, chars, template, param)
        }
        "GainSixStarGroupPoint" => {
            let group = required_param(param, 0)?;
            let target = positive_param(param, 1)?;
            let point = state.get_i64(&["dungeon", "sixStar", "groups", group, "point"])?;
            Some((point, target))
        }
        "Rlv2PassNode" | "Rlv2EndingCollect" | "Rlv2CollectRelic" | "Rlv2GetTeamReward" | "Rlv2BpLevel" => {
            let theme = required_param(param, 0)?;
            let target = positive_param(param, 1)?;
            let row = ctx.rlv2_theme(state, theme)?;
            let progress = match template {
                // 勋章只统计常规行动与实践者列表中的结局。
                "Rlv2EndingCollect" => row.ending_modes.len() as i64,
                "Rlv2CollectRelic" => row.relics_owned,
                "Rlv2GetTeamReward" => row.team_rewards,
                "Rlv2BpLevel" => rlv2_bp_level(pkg, theme, row.bp_point),
                _ => match theme {
                    "rogue_4" => match counter_progress(&ctx.baselines, state, template, param, target) {
                        Some(Derived::Progress { progress, .. }) => row.stage_sum.max(progress),
                        _ => row.stage_sum,
                    },
                    "rogue_2" => row.stage_sum.max(rlv2::caerula_progress_value(state, "passedNodes")),
                    _ => row.stage_sum,
                },
            };
            Some((progress, target))
        }
        "Rlv2EndingWithModeGrade" if param.first().is_some_and(|theme| matches!(theme.as_str(), "rogue_2" | "rogue_4" | "rogue_6")) => {
            let target = positive_param(param, 2)?;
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
            let target = positive_param(param, 0)?;
            let need = positive_param(param, 1)?;
            let curve = dtnext_rules_core::favor::FavorCurve::from_package(pkg).ok()?;
            let counts = ctx.favor.get_or_insert_with(|| {
                let chars = ctx.chars.get_or_init(|| char_entries(state));
                curve.percent_counts(chars.iter().map(|entry| entry.favor_points))
            });
            let hits = counts.iter().filter(|(percent, _)| *percent >= need).map(|(_, count)| count).sum();
            Some((hits, target))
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
            let season_id = required_param(param, 0)?;
            let nodes = required_param(param, 1)?;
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
            let season_id = required_param(param, 0)?;
            let ids = required_param(param, 1)?;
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
        "CrisisStageScoreBeforeTime" => {
            // 存档只有赛季永久点数，无法逐关核对风险等级。
            let season_id = required_param(param, 0)?;
            let threshold = positive_param(param, 2)?;
            let deadline = param_num(param, 3, 0);
            let &(permanent, _) = ctx.crisis_points
                .get_or_insert_with(|| load_crisis_points(state))
                .get(season_id)?;
            let in_window = deadline <= 0 || now <= deadline;
            Some((i64::from(in_window && permanent >= threshold), 1))
        }
        "RecalRuneStageScoreSome" => {
            let season_id = required_param(param, 0)?;
            let stage_id = required_param(param, 1)?;
            let threshold = positive_param(param, 2)?;
            let record = state.get_i64_or_zero(&["recalRune", "seasons", season_id, "stage", stage_id, "record"]);
            Some((i64::from(record >= threshold), 1))
        }
        "CampaignsDiamondLimit" => {
            // 只有参战记录才能证明参与剿灭，getInfo 也会给新号建立上限字段。
            let target = positive_param(param, 0)?;
            let root = state.get(&["campaignsV2"])?;
            let participated = root["campaignCurrentFee"].as_i64().is_some_and(|fee| fee > 0)
                || root["instances"].as_object().is_some_and(|instances| {
                    instances.values().any(|entry| entry["maxKills"].as_i64().is_some_and(|kills| kills > 0))
                });
            crate::campaign::total_fee(&root, pkg).filter(|_| participated).map(|fee| (fee, target))
        }
        _ => return ctx.editions.evaluate(state, template, param, &ctx.baselines),
    }?;
    Some(Derived::Progress { progress, target })
}
