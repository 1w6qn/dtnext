use super::{content::ShardInputs, Launch};
use crate::{activity_history::SlotStart, version_test_account};
use anyhow::{Context, Result};
use dtnext_config::{clock::Clock, Config};
use dtnext_data::Package;
use dtnext_net::assets::Distribution;
use dtnext_shard::{PlayerSeed, ShardOptions, ShardRouter};
use dtnext_store::ConfigStore;
use std::{path::PathBuf, sync::Arc};

pub(super) struct Players {
    pub router: Arc<ShardRouter>,
    pub config_store: Arc<ConfigStore>,
    pub history_start: Option<SlotStart>,
}

impl Launch<'_> {
    pub(super) async fn start_players(
        &mut self,
        package: Option<Arc<Package>>,
        inputs: ShardInputs,
        assets: &mut Option<Arc<Distribution>>,
    ) -> Result<Players> {
        let args = self.args;
        let cfg = &self.cfg;
        let seed_save = args.seed_save.as_deref().or(cfg.seed_save.as_deref());
        let mut seed = load_seed(seed_save)?;
        let log_dir = cfg.log_dir.clone().map(std::path::PathBuf::from);
        let shards = ShardRouter::resolve_shards(log_dir.as_deref(), cfg.shards)?;
        let config_path = cfg
            .config_path
            .clone()
            .unwrap_or_else(|| "data/config.redb".to_string());
        let config_store = Arc::new(
            ConfigStore::open(
                std::path::Path::new(&config_path),
                cfg.storage.config_cache_mib * 1024 * 1024,
            )
            .with_context(|| format!("open config store: {config_path}"))?,
        );

        let history_start = if let Some(roam) = &self.history {
            let slot = roam
                .prepare(args, &config_store, &mut seed, seed_save.is_some(), assets)
                .await?;
            self.frozen = Some(slot.time);
            Some(slot)
        } else {
            None
        };
        let imported = dtnext_shard::import_startup_configs(&config_store, cfg)?;
        tracing::info!(target: "dtnext",
            path = %config_path,
            imported,
            keys = config_store.config_keys("")?.len(),
            "config store ready"
        );

        let options = inputs.options(cfg, package, log_dir, &config_store);
        let router =
            Arc::new(ShardRouter::spawn(shards, seed, options).context("spawn shard runtime")?);

        self.initialize_template(&router).await?;
        tracing::info!(target: "dtnext",
            shards,
            max_players_per_shard = cfg.max_players_per_shard,
            auth_mode = ?self.auth_mode,
            "shard runtime ready"
        );

        Ok(Players {
            router,
            config_store,
            history_start,
        })
    }

    async fn initialize_template(&self, router: &ShardRouter) -> Result<()> {
        let args = self.args;
        let cfg = &self.cfg;
        let template = args
            .launcher_template
            .map(dtnext_rules::SaveTemplate::from)
            // Compatibility for explicitly configured dedicated roots. Existing data is immutable
            // during template initialization.
            .or_else(|| {
                cfg.version_test_account_dir
                    .as_ref()
                    .map(|_| dtnext_rules::SaveTemplate::Maxed)
            });
        if args.claim_earned_record_restoration {
            let claimed = version_test_account::claim_earned_record_restoration(
                router,
                &cfg.server_uid,
                Clock::new(self.frozen).server_time_seconds(),
            )
            .await
            .context("Claim earned Record Restoration")?;
            tracing::info!(target: "dtnext", claimed, "Existing local Record Restoration catch-up");
        } else if let Some(template) = template {
            let created = version_test_account::prepare(
                router,
                &cfg.server_uid,
                template,
                Clock::new(self.frozen).server_time_seconds(),
            )
            .await
            .context("Initialize local player template")?;
            tracing::info!(target: "dtnext", created, "Local template initialization checked");
        }

        Ok(())
    }
}

fn load_seed(seed_save: Option<&str>) -> Result<PlayerSeed> {
    match seed_save {
        Some(path) => {
            let bytes = std::fs::read(path).with_context(|| format!("read seed save: {path}"))?;
            let seed = PlayerSeed::from_save_json(&bytes)
                .with_context(|| format!("import seed save: {path}"))?;
            tracing::info!(target: "dtnext", path = %path, bytes = bytes.len(), "player seed loaded");
            Ok(seed)
        }
        None => {
            tracing::info!(target: "dtnext", "no seed_save configured; using minimal player state");
            PlayerSeed::starter()
        }
    }
}

impl ShardInputs {
    fn options(
        self,
        cfg: &Config,
        package: Option<Arc<Package>>,
        log_dir: Option<PathBuf>,
        config_store: &Arc<ConfigStore>,
    ) -> ShardOptions {
        let crisis_v1_season = cfg
            .crisis_v1_season
            .clone()
            .unwrap_or_else(|| "cc1".to_string());
        let crisis_v2_season = cfg
            .crisis_v2_season
            .clone()
            .unwrap_or_else(|| "cc1".to_string());
        ShardOptions {
            log_dir,
            autochess_hidden_boss: cfg.autochess_hidden_boss.clone(),
            autochess_season_path: cfg
                .autochess_season_path
                .as_ref()
                .map(std::path::PathBuf::from),
            autochess_regulation_path: cfg
                .autochess_regulation_path
                .as_ref()
                .map(std::path::PathBuf::from),
            package,
            rule_catalogs: Some(self.catalogs),
            config: Some(config_store.clone()),
            content_configs: self.configs,
            custom_gameplay_inputs: cfg.custom_gameplay_inputs,
            custom_rune_catalog_path: cfg.custom_rune_catalog_path.clone(),
            max_players_per_shard: cfg.max_players_per_shard.max(1),
            max_hot_players_per_shard: cfg.max_hot_players_per_shard,
            snapshot_interval_ms: cfg.snapshot_interval_ms,
            cache_mib: cfg.storage.shard_cache_mib,
            shard_database: cfg.storage.shard_database,
            require_storage_on_start: cfg.storage.require_shard_storage_on_start,
            specialization_time_zero: cfg.specialization_time_zero,
            shop_free_cash: cfg.shop_free_cash_purchase,
            purchase_restrictions: std::sync::Arc::new(cfg.purchase_restrictions.clone()),
            crisis_v1_season,
            crisis_v2_season,
            crisis_v2_start_ts: cfg.crisis_v2_start_ts,
            rune_archive_day: cfg.rune_archive_day,
        }
    }
}
