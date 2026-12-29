use super::super::*;
use super::{binary_progress, crisis, roguelike};

fn first_gain_times(chars: &[MedalChar]) -> HashMap<String, i64> {
    let mut times = HashMap::<String, i64>::new();
    for entry in chars {
        let (Some(id), Some(ts)) = (&entry.id, entry.gain_time) else {
            continue;
        };
        times
            .entry(id.to_owned())
            .and_modify(|t| *t = (*t).min(ts))
            .or_insert(ts);
    }
    times
}

pub(super) fn roster_progress(
    pkg: &Package,
    ctx: &mut Ctx,
    state: &mut PlayerState,
    rule: RosterRule,
    param: &[String],
) -> Option<(i64, i64)> {
    use RosterRule::*;

    fn count(chars: &[MedalChar], matches: impl Fn(&MedalChar) -> bool) -> i64 {
        chars.iter().filter(|entry| matches(entry)).count() as i64
    }
    let chars = ctx.chars.get_or_init(|| char_entries(state));
    let threshold = |default| param_num(param, 1, default);
    let hits = match rule {
        Count => chars.len() as i64,
        Evolved => {
            let need = threshold(2);
            count(chars, |entry| entry.phase >= need)
        }
        SkillLevel => {
            let need = threshold(7);
            count(chars, |entry| entry.skill_level >= need)
        }
        Specialization => {
            // CharSkillSpecCount 按技能数统计，同一干员的多项专精分别计入。
            let need = threshold(3);
            let levels = ctx.specializations.get_or_insert_with(|| skill_specializations(state));
            levels.iter().filter(|&&level| level >= need).count() as i64
        }
        Phase => {
            let id = required_param(param, 0)?;
            let need = threshold(2);
            let hit = chars.iter().any(|entry| entry.id.as_deref() == Some(id) && entry.phase >= need);
            return Some((i64::from(hit), 1));
        }
        Owned if positive_param(param, 0).is_some() => {
            let need = threshold(5);
            count(chars, |entry| entry.id.as_deref().and_then(|id| char_rarity(pkg, id))
                .is_some_and(|rank| rank >= need))
        }
        Owned | Potential | GainedBefore => {
            let ids: BTreeSet<_> = param.first()?.split(';')
                .map(str::trim).filter(|id| !id.is_empty()).collect();
            if ids.is_empty() {
                return None;
            }
            let hits = if matches!(rule, GainedBefore) {
                let deadline = param.get(1)?.trim().parse::<i64>().ok()?;
                let gain = ctx.first_gain.get_or_insert_with(|| first_gain_times(chars));
                ids.iter().filter(|&&id| gain.get(id).is_some_and(|&ts| ts <= deadline)).count()
            } else {
                // 满潜直接比较 potentialRank，官服存档中 rank=4 的干员尚未计入。
                let need = threshold(5);
                ids.iter().filter(|&&id| chars.iter().any(|entry| {
                    entry.id.as_deref() == Some(id)
                        && (!matches!(rule, Potential) || entry.potential >= need)
                })).count()
            };
            return Some((hits as i64, ids.len() as i64));
        }
        Favor => {
            let need = positive_param(param, 1)?;
            let curve = dtnext_rules_core::favor::FavorCurve::from_package(pkg).ok()?;
            let counts = ctx.favor.get_or_insert_with(|| {
                curve.percent_counts(chars.iter().map(|entry| entry.favor_points))
            });
            counts.iter().filter(|(percent, _)| *percent >= need).map(|(_, count)| count).sum()
        }
    };
    Some((hits, positive_param(param, 0)?))
}

pub(in super::super) fn evaluate_progress(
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
        "ActMultiplayVerify2StageTotalScore" | "ActMultiplayVerify2PassStageWithScore" => {
            crate::multiplay_verify2::missions::medal_progress(state, pkg, now, template, param)
        }
        "PlayerLevel" => Some((
            state.get_i64_or_zero(&["status", "level"]),
            param_num(param, 0, 0),
        )),
        "JoinGameDays" => {
            let register = state
                .get_i64(&["status", "registerTs"])
                .filter(|&ts| ts > 0)?;
            Some((join_game_days(register, now), positive_param(param, 0)?))
        }
        "GainSixStarGroupPoint" => {
            let group = required_param(param, 0)?;
            let target = positive_param(param, 1)?;
            let point = state.get_i64(&["dungeon", "sixStar", "groups", group, "point"])?;
            Some((point, target))
        }
        "Rlv2EndingCollect" | "Rlv2CollectRelic" | "Rlv2GetTeamReward" | "Rlv2BpLevel" => {
            roguelike::theme_progress(pkg, ctx, state, template, param)
        }
        "Rlv2EndingWithModeGrade" => roguelike::ending_grade(ctx, state, param),
        "Rlv2UnlockBand" => roguelike::unlocked_bands(pkg, state, param),
        name if name.starts_with("Sbv2") || name.starts_with("Sbv3") => {
            sandbox_progress(ctx, state, template, param)
        }
        "MissionCompleteSome" => {
            // 任务列表允许任选，只有未指定数量时才要求完成整份列表。
            let raw = param.first().map(String::as_str).unwrap_or("");
            if raw.contains(';') {
                let ids = raw.split(';').filter(|id| !id.is_empty());
                let target = param_num(param, 1, ids.clone().count() as i64);
                let hits = ids.filter(|&id| ctx.claimed.contains(id)).count() as i64;
                Some((hits, target))
            } else {
                Some((ctx.claimed.len() as i64, param_num(param, 0, 0)))
            }
        }
        "CrisisV2NodeSome" => crisis::node_progress(ctx, state, param),
        "CrisisV2DimScoreTotal" | "CrisisV2DimScoreSome" => {
            let total = template == "CrisisV2DimScoreTotal";
            return crisis::reached_dimension_score(ctx, state, param, total)
                .map(binary_progress);
        }
        "CrisisTaskSome" => crisis::permanent_progress(ctx, state, param, |season, id| {
            season.tasks_done.contains(id)
        }),
        "CrisisUnlockPermRuneSome" => {
            crisis::permanent_progress(ctx, state, param, |season, id| {
                // 合约状态最低位代表已解锁。
                season.rune_levels.get(id).is_some_and(|mask| mask & 1 != 0)
            })
        }
        "CrisisTempClearSome" => crisis::rotation_progress(state, param),
        "CrisisStageScoreBeforeTime" => {
            return crisis::reached_score_before_time(ctx, state, param, now)
                .map(binary_progress);
        }
        "RecalRuneStageScoreSome" => {
            let season_id = required_param(param, 0)?;
            let stage_id = required_param(param, 1)?;
            let threshold = positive_param(param, 2)?;
            let record = state.get_i64_or_zero(&[
                "recalRune",
                "seasons",
                season_id,
                "stage",
                stage_id,
                "record",
            ]);
            return Some(binary_progress(record >= threshold));
        }
        "CampaignsDiamondLimit" => {
            // 只有参战记录才能证明参与剿灭，getInfo 也会给新号建立上限字段。
            let target = positive_param(param, 0)?;
            let participated = state.get_i64_or_zero(&["campaignsV2", "campaignCurrentFee"])
                > 0
                || state
                    .object_rows(&["campaignsV2", "instances"])
                    .is_some_and(|mut instances| {
                        instances.any(|(_, entry)| {
                            entry.get_i64("maxKills").is_some_and(|kills| kills > 0)
                        })
                    });
            if !participated {
                return None;
            }
            crate::campaign::total_fee(state, pkg).map(|fee| (fee, target))
        }
        _ => return ctx.editions.evaluate(state, template, param),
    }?;
    Some(Derived::Progress { progress, target })
}
