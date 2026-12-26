use super::super::*;

pub(super) fn action_target_index(template: &str) -> usize {
    match template {
        "Rlv2PassZone" => 2,
        "Rlv2FinishBattleWithSpecChar" => 3,
        _ => 1,
    }
}

pub(super) fn theme_progress(
    pkg: &Package,
    ctx: &Ctx,
    state: &mut PlayerState,
    template: &str,
    param: &[String],
) -> Option<(i64, i64)> {
    let theme = required_param(param, 0)?;
    let target = positive_param(param, 1)?;
    let row = ctx.rlv2_theme(state, theme)?;
    let progress = match (template, theme) {
        // 勋章只统计常规行动与实践者列表中的结局。
        ("Rlv2EndingCollect", _) => row.ending_modes.len() as i64,
        ("Rlv2CollectRelic", _) => row.relics_owned,
        ("Rlv2GetTeamReward", _) => row.team_rewards,
        ("Rlv2BpLevel", _) => rlv2_bp_level(pkg, theme, row.bp_point),
        ("Rlv2PassNode", "rogue_4") => {
            match counter_progress(&ctx.baselines, state, template, param, target) {
                Some(Derived::Progress { progress, .. }) => row.stage_sum.max(progress),
                _ => row.stage_sum,
            }
        }
        ("Rlv2PassNode", "rogue_2") => row
            .stage_sum
            .max(rlv2::rogue_2_progress_value(state, "passedNodes")),
        _ => row.stage_sum,
    };
    Some((progress, target))
}

pub(super) fn ending_grade(
    ctx: &Ctx,
    state: &mut PlayerState,
    param: &[String],
) -> Option<(i64, i64)> {
    let target = positive_param(param, 2)?;
    let row = ctx.rlv2_theme(state, param.first()?)?;
    let best = param
        .get(1)?
        .split(',')
        .filter_map(|mode| row.ending_grade.get(mode))
        .copied()
        .max()
        .unwrap_or(0);
    Some((best, target))
}

pub(super) fn rogue_2_action(
    state: &mut PlayerState,
    template: &str,
    param: &[String],
) -> Option<(i64, i64)> {
    let key = match template {
        "Rlv2PassZone" => "passedZone3",
        "Rlv2CompleteNodeMission" => "nodeMissions",
        "Rlv2Recruit" => "recruits",
        _ => "highmoreWins",
    };
    let target = positive_param(param, action_target_index(template))?;
    Some((rlv2::rogue_2_progress_value(state, key), target))
}

pub(super) fn rogue_2_bands(state: &mut PlayerState, param: &[String]) -> Option<(i64, i64)> {
    let band = state.get(&["rlv2", "outer", "rogue_2", "collect", "band"])?;
    let count = band
        .as_object()?
        .iter()
        .filter(|(id, row)| rlv2::rogue_2_band_unlocked(id) && row["state"].as_i64() == Some(1))
        .count();
    Some((count as i64, param_num(param, 1, 0)))
}
