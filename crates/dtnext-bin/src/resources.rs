//! 启动前资源更新与不可变发布选择；运行期不启动后台更新任务。
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{bail, Context, Result};
use dtnext_core::config::{AssetDistributionConfig, AssetMode, AssetPlatform, AssetRegion, ResourceUpdateConfig};
use dtnext_data::resources::{self, Release};
use dtnext_net::assets::Distribution;
use serde_json::{json, Value};

/// 校验磁盘/更新器工作会读取与哈希大量文件，不占用异步 reactor 线程。
pub async fn prepare(config: Option<&ResourceUpdateConfig>, pinned: Option<&str>) -> Result<Option<Release>> {
    if let Some(id) = pinned {
        let config = config.context("--resource-release requires [resource_update]")?;
        let root = PathBuf::from(&config.root);
        let id = id.to_owned();
        return tokio::task::spawn_blocking(move || {
            let release = resources::load_release(&root, &id).context("verify pinned resource release")?;
            tracing::info!(release = %id, "pinned resource release verified; startup updater skipped");
            Ok(Some(release))
        }).await.context("join pinned resource startup worker")?;
    }
    let Some(config) = config else {
        return Ok(None);
    };
    let config = config.clone();
    tokio::task::spawn_blocking(move || prepare_blocking(&config))
        .await
        .context("join resource startup worker")?
}

fn prepare_blocking(config: &ResourceUpdateConfig) -> Result<Option<Release>> {
    let root = Path::new(&config.root);
    // 更新失败只能使用调用更新器之前已验证的版本，不能信任失败进程留下的新指针。
    let previous = load_if_present(root)?;
    let release = if config.on_start {
        match run_updater(config) {
            Ok(()) => load_if_present(root)?,
            Err(error) if config.required => {
                return Err(error).context("required resource update failed");
            }
            Err(error) => {
                tracing::warn!(
                    error = %error,
                    release = previous.as_ref().map(|release| release.id.as_str()),
                    "resource update failed; keeping previously verified resources"
                );
                previous
            }
        }
    } else {
        previous
    };
    if config.required && release.is_none() {
        bail!(
            "required resource release is missing: {}/current.json (resource_update.root must match the updater output root)",
            root.display()
        );
    }
    if let Some(release) = &release {
        tracing::info!(release = %release.id, root = %root.display(), "resource release verified");
    } else {
        tracing::info!(root = %root.display(), "no resource release; using legacy package and config sources");
    }
    Ok(release)
}

fn load_if_present(root: &Path) -> Result<Option<Release>> {
    let current = root.join("current.json");
    match std::fs::symlink_metadata(&current) {
        Ok(_) => dtnext_data::resources::load_current(root)
            .map(Some)
            .with_context(|| format!("verify resource release from {}", current.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error)
            .with_context(|| format!("inspect resource current pointer {}", current.display())),
    }
}

fn updater_path(config: &ResourceUpdateConfig) -> Result<PathBuf> {
    Ok(match &config.updater {
        Some(path) => PathBuf::from(path),
        None => std::env::current_exe()
            .context("locate server executable for resource updater")?
            .parent()
            .context("server executable has no parent directory")?
            .join(if cfg!(windows) {
                "data-package.exe"
            } else {
                "data-package"
            }),
    })
}

fn run_updater(config: &ResourceUpdateConfig) -> Result<()> {
    let updater = updater_path(config)?;
    // 子进程自行控制输出脱敏；此处不打印配置内容或凭据，也不通过 shell 拼接参数。
    let status = Command::new(&updater)
        .arg("update")
        .arg("--config")
        .arg(&config.config)
        .status()
        .with_context(|| format!("run resource updater {}", updater.display()))?;
    if !status.success() {
        bail!("resource updater exited with {status}");
    }
    Ok(())
}

pub fn distribution(config: &AssetDistributionConfig, release: Option<&Release>) -> Result<Distribution> {
    let manifest_path = release
        .filter(|r| r.manifest.files.contains_key("hot_update_list.json"))
        .map(|r| r.root.join("hot_update_list.json"));
    let published = release.and_then(|r| Some((
        r.manifest.res_version.as_deref()?,
        r.manifest.client_version.as_deref()?,
        manifest_path.as_deref()?,
    )));
    Distribution::load(config, published).context("load asset_distribution profile")
}

pub async fn prepare_candidate(
    config: &ResourceUpdateConfig,
    expected_res: Option<&str>,
    cli_package: Option<&str>,
    configured_package: Option<&str>,
    assets: Option<&AssetDistributionConfig>,
) -> Result<()> {
    let updater = updater_path(config)?;
    let mut command = Command::new(&updater);
    command
        .arg("prepare")
        .arg("--config")
        .arg(&config.config)
        .arg("--expect-root")
        .arg(&config.root)
        .stderr(Stdio::inherit());
    if let Some(expected) = expected_res {
        command.arg("--expect-res-version").arg(expected);
    }

    let root = PathBuf::from(&config.root);
    let (mut report, candidate) = tokio::task::spawn_blocking(move || {
        let output = command.output().with_context(|| format!("run {}", updater.display()))?;
        anyhow::ensure!(output.status.success(), "resource preparation failed ({})", output.status);
        let report: Value = serde_json::from_slice(&output.stdout).context("parse updater preparation report")?;
        let id = report["candidate"]["release"].as_str().context("updater did not report a candidate release")?;
        let candidate = resources::load_release(&root, id)
            .context("verify candidate in resource_update.root (must match the updater's root)")?;
        Ok::<_, anyhow::Error>((report, candidate))
    }).await.context("join resource preparation worker")??;

    package_path(cli_package, configured_package, Some(&candidate))?;
    report["assetDistribution"] = if let Some(config) = assets {
        let assets = distribution(config, Some(&candidate))?;
        let mut summary = assets.preparation_report()?;
        let same_channel = config.platform == AssetPlatform::Windows && config.region == AssetRegion::Cn;
        let matches_release = same_channel
            && summary["resVersion"].as_str() == candidate.manifest.res_version.as_deref()
            && summary["clientVersion"].as_str() == candidate.manifest.client_version.as_deref()
            && summary["manifestSha256"].as_str() == candidate.manifest.files.get("hot_update_list.json").map(String::as_str);
        if same_channel && config.mode == AssetMode::Current {
            anyhow::ensure!(matches_release, "current Windows/CN asset profile does not match candidate clientVersion/resVersion/manifest");
        }
        summary["platform"] = json!(config.platform.as_str());
        summary["region"] = json!(config.region.as_str());
        summary["matchesContentRelease"] = if same_channel { json!(matches_release) } else { Value::Null };
        summary
    } else {
        Value::Null
    };
    report["runtimeValidated"] = json!(false);
    report["activated"] = json!(false);
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

/// 显式 CLI > 当前发布 > 旧配置；CLI 与发布内容包不一致时拒绝混用发布配置。
pub fn package_path(
    cli: Option<&str>,
    configured: Option<&str>,
    release: Option<&Release>,
) -> Result<Option<PathBuf>> {
    let released = release.and_then(Release::package_path);
    if let Some(cli) = cli {
        if let Some(released) = &released {
            let selected = std::fs::canonicalize(cli)
                .with_context(|| format!("resolve explicit --package {cli}"))?;
            let expected = std::fs::canonicalize(released)
                .with_context(|| format!("resolve resource package {}", released.display()))?;
            if selected != expected {
                bail!(
                    "explicit --package {cli} differs from resource release package {}; refusing to apply release configs with another package",
                    released.display()
                );
            }
        }
        return Ok(Some(PathBuf::from(cli)));
    }
    Ok(released.or_else(|| configured.map(PathBuf::from)))
}
