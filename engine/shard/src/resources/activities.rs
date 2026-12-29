use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::{Context, Result};
use dtnext_data::Package;
use dtnext_rules::{rune, team_quest, CrisisTables, RecalRuneTables, TrainingGroundTables};

use super::{config_section, LOG_TARGET};
use crate::ShardOptions;

pub(super) fn crisis(options: &ShardOptions) -> Option<Arc<CrisisTables>> {
    let v1 = config_section(&options.content_configs, "crisis/");
    let v2 = config_section(&options.content_configs, "crisisV2/");
    if v1.is_empty() && v2.is_empty() {
        return None;
    }
    let tables = CrisisTables::from_source(
        &v1,
        &v2,
        &options.crisis_v1_season,
        &options.crisis_v2_season,
    )
    .with_v2_start(options.crisis_v2_start_ts)
    .with_package(options.package.as_deref());
    tracing::info!(
        target: LOG_TARGET,
        v1_loaded = tables.v1_data().is_some(),
        v2_loaded = tables.v2_info().is_some(),
        v1_season = %tables.v1_season,
        v2_season = %tables.v2_season,
        "crisis static tables loaded"
    );
    Some(Arc::new(tables))
}

pub(super) fn rune_archive(options: &ShardOptions) -> Result<Option<Arc<rune::Tables>>> {
    let Some(path) = &options.custom_rune_catalog_path else {
        return rune::Tables::load(options.package.as_deref(), options.rune_archive_day)
            .map(|tables| tables.map(Arc::new));
    };
    let bytes = std::fs::read(path)
        .with_context(|| format!("读取自定义初代合约目录 {}", path.display()))?;
    Ok(Some(Arc::new(rune::Tables::from_custom(
        &bytes,
        options.rune_archive_day,
    )?)))
}

pub(super) fn recal_rune(package: Option<&Package>) -> Result<Arc<RecalRuneTables>> {
    let tables = package
        .map(RecalRuneTables::load)
        .transpose()?
        .unwrap_or_default();
    if tables.season_count() > 0 {
        tracing::info!(
            target: LOG_TARGET,
            seasons = tables.season_count(),
            "recalRune static tables loaded"
        );
    }
    Ok(Arc::new(tables))
}

pub(super) fn training_ground(package: Option<&Package>) -> Result<Arc<TrainingGroundTables>> {
    let tables = package
        .map(TrainingGroundTables::load)
        .transpose()?
        .unwrap_or_default();
    if tables.stage_count() > 0 {
        tracing::info!(
            target: LOG_TARGET,
            stages = tables.stage_count(),
            reward = tables.reward().map(|item| item.id.as_str()).unwrap_or(""),
            "trainingGround static tables loaded"
        );
    }
    Ok(Arc::new(tables))
}

pub(super) fn team_quests(package: Option<&Package>) -> BTreeMap<String, team_quest::Content> {
    let mut contents = BTreeMap::new();
    let Some(package) = package else {
        return contents;
    };
    for id in team_quest::activity_ids(package) {
        match team_quest::load(package, &id) {
            Ok(content) => {
                contents.insert(id, content);
            }
            Err(error) => {
                tracing::warn!(target: LOG_TARGET, activity_id = %id, %error, "共竞目标内容不可用")
            }
        }
    }
    contents
}
