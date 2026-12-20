//! Standard initial progress for newly created full-progress saves.

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::Value;

use crate::{
    RuleError, autochess, campaign,
    recal_rune::{self, RecalRuneTables},
    tower,
};

pub(super) fn seed(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    let mut draft = state.fork();
    seed_hologram(&mut draft, package, now)?;
    seed_campaign(&mut draft, package, now)?;
    tower::seed_maxed_unlocks(&mut draft, package, now)?;
    tower::seed_template_milestones(&mut draft, package, now)?;
    seed_stronghold_access(&mut draft, package, now)?;
    *state = draft;
    Ok(())
}

fn seed_hologram(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    let tables = RecalRuneTables::load(package);
    let scores: Vec<_> = tables
        .playable_seasons(state, now)
        .into_iter()
        .flat_map(|season| {
            season.stages().filter_map(|(id, stage)| {
                let score = stage
                    .maximum_valid_score()
                    .ok()
                    .filter(|score| *score > 0)?;
                Some((season.season_id.as_str(), id, score))
            })
        })
        .collect();
    if scores.is_empty() {
        return Ok(());
    }
    tables.sync_progress(state, now)?;
    for (season, stage, score) in scores {
        let record = [
            recal_rune::ROOT,
            "seasons",
            season,
            "stage",
            stage,
            "record",
        ];
        let status = [recal_rune::ROOT, "seasons", season, "stage", stage, "state"];
        if state.get_i64(&record).unwrap_or(0) < score {
            state.set_i64(&record, score)?;
        }
        if state.get_i64(&status).unwrap_or(0) < 1 {
            state.set_i64(&status, 1)?;
        }
    }
    // 'runes' tracks runes actually cleared; only the native claim is run.
    for season in tables.playable_seasons(state, now) {
        for (kind, senior, required) in [
            (0, false, tables.junior_reward_medals()),
            (1, true, tables.senior_reward_medals()),
        ] {
            if required <= 0 || season.reward(senior).is_none() {
                continue;
            }
            let earned = season
                .stages()
                .filter(|(id, stage)| {
                    let threshold = if senior {
                        stage.senior_medal_score
                    } else {
                        stage.junior_medal_score
                    };
                    threshold > 0
                        && state
                            .get_i64(&[
                                recal_rune::ROOT,
                                "seasons",
                                &season.season_id,
                                "stage",
                                id,
                                "record",
                            ])
                            .unwrap_or(0)
                            >= threshold
                })
                .count();
            if i64::try_from(earned).is_ok_and(|earned| earned >= required) {
                recal_rune::gain_season_reward(
                    state,
                    &tables,
                    Some(package),
                    now,
                    &season.season_id,
                    kind,
                )?;
            }
        }
    }
    Ok(())
}

fn seed_campaign(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    use campaign::CampaignStageKind::Training;
    use dtnext_rules_core::backflow::campaign::CAMPAIGN_TABLE;

    let mut stages = package
        .keys(CAMPAIGN_TABLE, "Campaigns")
        .unwrap_or_default();
    stages.sort_unstable();
    for stage in stages {
        let Ok(kind) = campaign::validate_campaign_stage(state, package, now, &stage) else {
            continue;
        };
        let kills = campaign::campaign_max_kills(package, &stage)?;
        if kills <= 0 {
            continue;
        }
        let path = ["campaignsV2", "instances", &stage, "maxKills"];
        if state.get_i64(&path).unwrap_or(0) < kills {
            state.set_i64(&path, kills)?;
        }
        let sweep_path = ["campaignsV2", "sweepMaxKills", &stage];
        if kind != Training && state.get_i64(&sweep_path).unwrap_or(0) < kills {
            state.set_i64(&sweep_path, kills)?;
        }
        // Break rewards only apply the one-time ladder and its weekly cap
        // increase. They never add this week's earned Orundum or use a card.
        campaign::break_reward(state, package, now, &stage, &[])?;
    }
    // The separate rotation milestones award only the permanent cap increase.
    campaign::settle_earned_ex_missions(state, package, now)?;
    // Ordinary refresh computes availability; no weekly contribution is minted.
    campaign::refresh(state, package, now)?;
    Ok(())
}

fn seed_stronghold_access(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let Some(data) = autochess::AutoChessData::load(package) else {
        return Ok(());
    };
    let Some((activity, version)) = data.active_version(now) else {
        return Ok(());
    };
    if data.is_legacy() {
        return Ok(());
    }
    let Some(season) = data.season(activity, version) else {
        return Ok(());
    };
    if let Some(id) = season
        .pointer("/trainingData/trainingConstData/trainingModeId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
    {
        let path = ["autochessPerm", "trainingModeFin", id];
        if state.get_i64(&path).unwrap_or(0) < 1 {
            state.set_i64(&path, 1)?;
        }
    }
    for (id, row) in season["modeDataDict"].as_object().into_iter().flatten() {
        if row["startTime"].as_i64().is_some_and(|start| start <= now) {
            state.set_value(
                &["autochessPerm", "seasons", activity, "mode", id, "unlock"],
                Value::Bool(true),
            )?;
        }
    }
    for id in season["bandDataListDict"]
        .as_object()
        .into_iter()
        .flat_map(|rows| rows.keys())
    {
        let path = ["autochessPerm", "band", id];
        if state.get_i64(&path).unwrap_or(0) < 1 {
            state.set_i64(&path, 1)?;
        }
    }
    autochess::season::refresh_version(state, package, &data, activity, version, now)?;
    Ok(())
}
