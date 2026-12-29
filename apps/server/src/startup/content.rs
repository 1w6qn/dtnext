use super::Launch;
use crate::{cli::Args, resources, version_test_account};
use anyhow::{Context, Result};
use dtnext_config::Config;
use dtnext_data::{resources::Release, Package};
use dtnext_net::{assets::Distribution, plugin_delivery::PluginDelivery};
use std::sync::Arc;

pub(super) struct Content {
    pub assets: Option<Arc<Distribution>>,
    pub plugin_delivery: Option<Arc<PluginDelivery>>,
    pub package: Option<Arc<Package>>,
    pub release: Option<Release>,
    pub inputs: ShardInputs,
}

pub(super) struct ShardInputs {
    pub catalogs: dtnext_shard::RuleCatalogs,
    pub configs: dtnext_rules::ConfigBlobs,
}

impl Launch<'_> {
    pub(super) async fn load_content(&mut self) -> Result<Option<Content>> {
        let args = self.args;
        let cfg = &mut self.cfg;
        let release_config = cfg.resource_update.as_ref().cloned().map(|mut config| {
            if args.check_asset_distribution {
                config.on_start = false;
            }
            config
        });
        let mut opened_release =
            resources::prepare(release_config.as_ref(), args.resource_release.as_deref()).await?;
        let assets = cfg
            .asset_distribution
            .as_ref()
            .map(|asset_config| {
                resources::distribution(
                    asset_config,
                    opened_release.as_ref().map(|value| &value.release),
                )
                .map(Arc::new)
            })
            .transpose()?;
        if let Some(distribution) = &assets {
            tracing::info!(target: "dtnext", version = %distribution.active, patched = distribution.patched, decisions = distribution.conflict_count(), "asset distribution ready");
        }
        if args.check_asset_distribution {
            let result = assets
                .as_ref()
                .context("no asset_distribution configured")?;
            if args.asset_conflicts {
                println!("{}", result.conflict_report()?);
            } else {
                println!("resVersion={} patched={}", result.active, result.patched);
            }
            return Ok(None);
        }
        let rule_catalogs = dtnext_shard::RuleCatalogs::load()?;
        let package = match &self.history {
            Some(roam) => Some(Arc::clone(roam.package)),
            None => resources::load_runtime_package(
                args.package.as_deref(),
                cfg.package.as_deref(),
                &mut opened_release,
                self.custom_content_path.as_deref(),
                cfg.custom_gameplay_inputs && rule_catalogs.rlv2.custom_enabled,
            )?,
        };
        if let Some(package) = package.as_deref() {
            rule_catalogs.bind(package)?;
        }

        let release = self
            .history
            .as_mut()
            .and_then(|roam| roam.release.take())
            .or_else(|| opened_release.map(|opened| opened.release));
        configure_release(args, cfg, release.as_ref(), assets.as_deref())?;
        // Historical release auxiliary files have an integrity hash, not evidence that the
        // game supplied their contents for this edition. Custom gameplay has its own input paths.
        let content_configs = if cfg.custom_gameplay_inputs {
            dtnext_shard::load_standalone_content_configs(cfg)?
        } else {
            Default::default()
        };
        tracing::info!(target: "dtnext", release = release.as_ref().map(|r| r.id.as_str()),
        custom = cfg.custom_gameplay_inputs, keys = content_configs.len(), "gameplay inputs ready");
        let plugin_delivery = cfg
            .plugin_delivery
            .as_ref()
            .map(dtnext_net::plugin_delivery::PluginDelivery::load)
            .transpose()?
            .map(Arc::new);

        Ok(Some(Content {
            assets,
            plugin_delivery,
            package,
            release,
            inputs: ShardInputs {
                catalogs: rule_catalogs,
                configs: content_configs,
            },
        }))
    }
}

fn configure_release(
    args: &Args,
    cfg: &mut Config,
    release: Option<&Release>,
    assets: Option<&Distribution>,
) -> Result<()> {
    if args.launcher_template.is_some() || args.launcher_import_parent {
        let release =
            release.context("Missing verified resource release for local template/import")?;
        let resource = release
            .manifest
            .res_version
            .as_deref()
            .filter(|v| !v.is_empty())
            .context("Local template release missing res_version")?;
        anyhow::ensure!(
            release.manifest.package.is_some()
                && assets.is_some_and(|dist| dist.active == resource && dist.patched == 0),
            "Local templates require the matching installed resource distribution and package"
        );
    }
    if let Some(root) = cfg.version_test_account_dir.clone() {
        let release = release.context("版本测试账号需要已验证的完整资源发布")?;
        let res_version = release
            .manifest
            .res_version
            .as_deref()
            .filter(|v| !v.is_empty())
            .context("版本测试账号需要发布记录中的 res_version")?;
        anyhow::ensure!(
            release.manifest.package.is_some(),
            "版本测试账号需要发布自带的内容包"
        );
        if let Some(distribution) = assets {
            anyhow::ensure!(
                distribution.active == res_version && distribution.patched == 0,
                "当前资源分发与测试账号内容包不一致；请选择同版本未叠加的资源"
            );
        }
        version_test_account::configure(cfg, &root, release)?;
        if let Some(root) = cfg.log_dir.as_deref() {
            dtnext_store::validate_player_store_root(std::path::Path::new(root))
                .context("版本测试存档目录格式不兼容，请更换独立测试目录；旧数据未改动")?;
        }
    }

    Ok(())
}
