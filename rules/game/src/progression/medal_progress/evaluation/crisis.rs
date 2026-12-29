use super::super::*;

impl Ctx<'_> {
    fn crisis_season_points(
        &mut self,
        state: &mut PlayerState,
        season_id: &str,
    ) -> Option<(i64, i64)> {
        self.crisis_points
            .get_or_insert_with(|| load_crisis_points(state))
            .get(season_id)
            .copied()
    }

    fn crisis_v2_season(
        &mut self,
        state: &mut PlayerState,
        season_id: &str,
    ) -> Option<(&CrisisV2Season, Option<&str>)> {
        let season = self
            .crisis_v2
            .get_or_insert_with(|| load_crisis_v2(state))
            .get(season_id)?;
        let permanent_map = self
            .defs
            .crisis_perm_maps
            .get(season_id)
            .map(String::as_str);
        Some((season, permanent_map))
    }
}

pub(super) fn reached_stage_score(
    ctx: &mut Ctx,
    state: &mut PlayerState,
    param: &[String],
) -> Option<bool> {
    let season_id = required_param(param, 0)?;
    let stages = required_param(param, 1)?;
    let threshold = param.get(3)?.trim().parse::<i64>().ok()?;
    let (permanent, temporary) = ctx.crisis_season_points(state, season_id)?;
    let scores = ext::ext_get(state, &["crisis", "v1Progress", season_id, "scores"]);
    let score = if stages.contains(';') {
        scores.as_ref().map_or(temporary, |scores| {
            stages
                .split(';')
                .filter_map(|stage| scores[stage].as_i64())
                .max()
                .unwrap_or(-1)
        })
    } else {
        scores
            .as_ref()
            .and_then(|scores| scores[stages].as_i64())
            .unwrap_or(permanent)
    };
    Some(score >= threshold)
}

pub(super) fn reached_score_before_time(
    ctx: &mut Ctx,
    state: &mut PlayerState,
    param: &[String],
    now: i64,
) -> Option<bool> {
    // 此模板只能按赛季永久点数回算，无法逐关核对风险等级。
    let season_id = required_param(param, 0)?;
    let threshold = positive_param(param, 2)?;
    let deadline = param_num(param, 3, 0);
    let (permanent, _) = ctx.crisis_season_points(state, season_id)?;
    Some((deadline <= 0 || now <= deadline) && permanent >= threshold)
}

pub(super) fn permanent_progress(
    ctx: &mut Ctx,
    state: &mut PlayerState,
    param: &[String],
    completed: impl Fn(&CrisisV1Season, &str) -> bool,
) -> Option<(i64, i64)> {
    let season_id = required_param(param, 0)?;
    let ids = required_param(param, 1)?;
    let season = ctx
        .crisis_v1
        .get_or_insert_with(|| load_crisis_v1(state))
        .get(season_id)?;
    let hits = ids
        .split(';')
        .filter(|id| !id.is_empty())
        .filter(|&id| completed(season, id))
        .count();
    Some((hits as i64, param_num(param, 2, 0)))
}

pub(super) fn rotation_progress(state: &mut PlayerState, param: &[String]) -> Option<(i64, i64)> {
    let season_id = param.first()?;
    let rotations = param.get(1)?;
    let completed = ext::ext_get(
        state,
        &["crisis", "v1Progress", season_id, "completedRotations"],
    )?;
    let hits = rotations
        .split(';')
        .filter(|round| completed[*round].as_bool() == Some(true))
        .count();
    Some((hits as i64, param_num(param, 2, 0)))
}

pub(super) fn node_progress(
    ctx: &mut Ctx,
    state: &mut PlayerState,
    param: &[String],
) -> Option<(i64, i64)> {
    let season_id = required_param(param, 0)?;
    let nodes = required_param(param, 1)?;
    let (season, permanent_map) = ctx.crisis_v2_season(state, season_id)?;
    let mut hits = 0;
    let mut listed = 0;
    for node in nodes.split(';').filter(|node| !node.is_empty()) {
        listed += 1;
        let Some((map_id, key)) = node.split_once('^') else {
            continue;
        };
        // ACTIVED 待领取也算达成。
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
        hits += i64::from(done);
    }
    Some((hits, param_num(param, 2, listed)))
}

pub(super) fn reached_dimension_score(
    ctx: &mut Ctx,
    state: &mut PlayerState,
    param: &[String],
    total: bool,
) -> Option<bool> {
    let season_id = required_param(param, 0)?;
    let raw_map = param.get(1)?.as_str();
    let map_id = raw_map.strip_prefix("level_").unwrap_or(raw_map);
    let need = positive_param(param, 3)?;
    if map_id.is_empty() {
        return None;
    }
    let (season, permanent_map) = ctx.crisis_v2_season(state, season_id)?;
    // DimScoreTotal 要求同一局的完整分数，只有 DimScoreSome 能使用各维历史最高。
    let dims = if permanent_map != Some(map_id) {
        season.temp_scores.get(map_id)?
    } else if total {
        &season.score_total
    } else {
        &season.score_single
    };
    if dims.is_empty() {
        return None;
    }
    let reached = if total {
        dims.iter().sum::<i64>()
    } else {
        dims.iter().copied().max()?
    };
    Some(reached >= need)
}
