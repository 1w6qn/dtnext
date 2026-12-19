//! Standard initial progress for newly created full-progress saves.

use std::collections::BTreeMap;

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{Value, json};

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
    seed_integrated_strategies(&mut draft, package, now)?;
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

fn entries<'a>(record: Record<'a>, field: &str) -> impl Iterator<Item = (&'a str, Record<'a>)> {
    record
        .records(field)
        .filter_map(|row| Some((row.str("Key")?, row.table("Value")?)))
}

fn enrolled(releases: &BTreeMap<&str, i64>, id: Option<&str>, now: i64) -> bool {
    id.filter(|id| !id.is_empty())
        .is_none_or(|id| releases.get(id).is_some_and(|&start| now >= start))
}

fn seed_development(
    unlocked: &mut Value,
    package: &Package,
    theme: &str,
    releases: &BTreeMap<&str, i64>,
    now: i64,
) {
    use crate::rlv2::{theme_developments, unlock_difficulty_links};

    let Some(nodes) = theme_developments(package, theme) else {
        return;
    };
    for row in nodes.records() {
        let Some((id, node)) = row.str("Key").zip(row.table("Value")) else {
            continue;
        };
        if node.i64("TokenCost").is_some_and(|cost| cost > 0)
            && enrolled(releases, node.str("EnrollId"), now)
            && unlocked[id].as_i64().unwrap_or(0) <= 0
            && unlocked[id].as_bool() != Some(true)
            && !unlocked[id].is_object()
        {
            unlocked[id] = json!(1);
        }
    }
    unlock_difficulty_links(nodes, unlocked);
}

fn seed_integrated_strategies(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    use crate::rlv2::ensure_outer_theme;
    use dtnext_rules_core::tables::RLV2_TABLE as TABLE;

    let mut themes = package.keys(TABLE, "Topics").unwrap_or_default();
    themes.sort_unstable();
    for theme in themes {
        let Some(topic) = package.record(TABLE, "Topics", &theme) else {
            continue;
        };
        if !topic.i64("StartTime").is_some_and(|start| start <= now) {
            continue;
        }
        let Some(detail) = package.record(TABLE, "Details", &theme) else {
            continue;
        };
        let Some(init) = detail
            .records("Init")
            .find(|row| row.i64("ModeId") == Some(2))
        else {
            continue;
        };
        let path = ["rlv2", "outer", &theme];
        ensure_outer_theme(state, package, &theme, &detail, &init)?;
        let mut outer = state.get(&path).unwrap_or_default();
        let releases = entries(detail, "Enrolls")
            .filter_map(|(id, row)| Some((id, row.i64("EnrollTime")?)))
            .collect::<BTreeMap<_, _>>();
        for row in detail
            .records("Difficulties")
            .filter(|row| enrolled(&releases, row.str("EnrollId"), now))
        {
            let Some(mode @ ("NORMAL" | "EASY" | "MONTH_TEAM" | "CHALLENGE")) = row
                .i64("ModeDifficulty")
                .and_then(|id| package.enum_name("enum__Torappu_RoguelikeTopicMode", id))
            else {
                continue;
            };
            let Some(grade) = row.i64("Grade").filter(|grade| *grade >= 0) else {
                continue;
            };
            seed_open(&mut outer["collect"]["mode"][mode], 1);
            let unlocked = if matches!(mode, "NORMAL" | "EASY") {
                2
            } else {
                1
            };
            seed_open(
                &mut outer["collect"]["modeGrade"][mode][grade.to_string()],
                unlocked,
            );
        }
        seed_development(
            &mut outer["buff"]["unlocked"],
            package,
            &theme,
            &releases,
            now,
        );
        // Development and difficulty do not imply endings, past runs, claims, or deposits.
        state.set_value(&path, outer)?;
    }
    Ok(())
}

fn seed_open(slot: &mut Value, status: i64) {
    if slot["state"].as_i64().unwrap_or(0) < status {
        slot["state"] = json!(status);
        if slot.get("progress").is_none() {
            slot["progress"] = Value::Null;
        }
    }
}
