//! 启动前资源更新与不可变发布选择；运行期不启动后台更新任务。
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

use anyhow::{bail, Context, Result};
use dtnext_config::{AssetDistributionConfig, AssetMode, AssetPlatform, AssetRegion, ResourceUpdateConfig};
use dtnext_data::{resources::{self, OpenedRelease, Release}, Package};
use dtnext_net::assets::Distribution;
use serde_json::{json, Value};

/// 打开内容包和运行更新器均不占用异步 reactor 线程。
pub async fn prepare(config: Option<&ResourceUpdateConfig>, pinned: Option<&str>) -> Result<Option<OpenedRelease>> {
    if let Some(id) = pinned {
        let config = config.context("--resource-release requires [resource_update]")?;
        let root = PathBuf::from(&config.root);
        let id = id.to_owned();
        return tokio::task::spawn_blocking(move || {
            let release = OpenedRelease::open_local(&root, &id, None).context("load pinned resource release")?;
            tracing::info!(release = %id, "pinned resource release loaded; startup updater skipped");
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

fn prepare_blocking(config: &ResourceUpdateConfig) -> Result<Option<OpenedRelease>> {
    let root = Path::new(&config.root);
    // 更新失败只能使用调用更新器之前已打开的版本，不能信任失败进程留下的新指针。
    let previous = resources::current_id_if_present(root)?;
    let open = |id: &str| OpenedRelease::open_local(root, id, None);
    let mut release = previous.as_deref().map(open).transpose()?;
    if config.on_start {
        match run_updater(config) {
            Ok(()) => {
                let current = resources::current_id_if_present(root)?;
                if current != previous {
                    release = current.as_deref().map(open).transpose()?;
                }
            }
            Err(error) if config.required => {
                return Err(error).context("required resource update failed");
            }
            Err(error) => {
                tracing::warn!(
                    error = %error,
                    release = previous.as_deref(),
                    "resource update failed; keeping previously loaded resources"
                );
            }
        }
    }
    if config.required && release.is_none() {
        bail!(
            "required resource release is missing: {}/current.json (resource_update.root must match the updater output root)",
            root.display()
        );
    }
    if let Some(release) = &release {
        tracing::info!(release = %release.release.id, root = %root.display(), "resource release loaded");
    } else {
        tracing::info!(root = %root.display(), "no resource release; using legacy package and config sources");
    }
    Ok(release)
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
    installed: Option<(&Path, &str)>,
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
    if let Some((dir, version)) = installed {
        command.arg("--game-dir").arg(dir).arg("--installed-client-version").arg(version);
    }

    let root = PathBuf::from(&config.root);
    let (mut report, candidate) = tokio::task::spawn_blocking(move || {
        let output = command.output().with_context(|| format!("run {}", updater.display()))?;
        anyhow::ensure!(output.status.success(), "resource preparation failed ({})", output.status);
        let report: Value = dtnext_json::from_slice(&output.stdout).context("parse updater preparation report")?;
        let id = report["candidate"]["release"].as_str().context("updater did not report a candidate release")?;
        // prepare 已完整校验候选发布。这里只确认服务端能从配置的资源库加载同一版本。
        let candidate = OpenedRelease::open_local(&root, id, None)
            .context("load candidate in resource_update.root (must match the updater's root)")?;
        Ok::<_, anyhow::Error>((report, candidate.release))
    }).await.context("join resource preparation worker")??;

    PackageSource::select(cli_package, configured_package, Some(&candidate))?;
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

enum PackageSource {
    Released,
    Standalone(PathBuf),
}

impl PackageSource {
    /// Explicit CLI input wins over config but must resolve to the same package
    /// when the selected release also contributes configs or assets.
    fn select(
        cli: Option<&str>,
        configured: Option<&str>,
        release: Option<&Release>,
    ) -> Result<Option<Self>> {
        if let Some(released) = release.and_then(Release::package_path) {
            if let Some(cli) = cli {
                let selected = std::fs::canonicalize(cli)
                    .with_context(|| format!("resolve explicit --package {cli}"))?;
                let expected = std::fs::canonicalize(&released)
                    .with_context(|| format!("resolve resource package {}", released.display()))?;
                if selected != expected {
                    bail!(
                        "explicit --package {cli} differs from resource release package {}; refusing to apply release configs with another package",
                        released.display()
                    );
                }
            }
            // Keep the package already opened by the release verifier; do not
            // reopen a path supplied through an alias after it was checked.
            return Ok(Some(Self::Released));
        }
        Ok(cli.or(configured).map(|path| Self::Standalone(PathBuf::from(path))))
    }
}

pub fn open_package(path: impl AsRef<Path>) -> Result<Package> {
    let path = path.as_ref();
    Package::open(path).with_context(|| format!("open package: {}", path.display()))
}

pub fn with_custom_content(package: Package, custom_content_path: Option<&Path>) -> Result<Package> {
    match custom_content_path {
        Some(path) => package.with_custom_content(path)
            .with_context(|| format!("load custom content: {}", path.display())),
        None => Ok(package),
    }
}

pub fn with_rule_data(package: Package, rule_data_dir: Option<&Path>) -> Result<Package> {
    let package = match rule_data_dir {
        Some(dir) => package.with_rule_data_dir(dir)?,
        None => package,
    };
    dtnext_rules::construction::validate_first_base_rule(&package)
        .context("validate startup rule data: building-first-unlock")?;
    Ok(package)
}

pub fn load_runtime_package(
    cli: Option<&str>,
    configured: Option<&str>,
    opened: &mut Option<OpenedRelease>,
    custom_content_path: Option<&Path>,
    rule_data_dir: Option<&Path>,
) -> Result<Option<Arc<Package>>> {
    let source = PackageSource::select(cli, configured, opened.as_ref().map(|value| &value.release))?;
    let base = match source {
        Some(PackageSource::Released) => opened.as_mut().and_then(|value| value.package.take())
            .context("resource release package is missing")?,
        Some(PackageSource::Standalone(path)) => open_package(path)?,
        None => {
            anyhow::ensure!(custom_content_path.is_none(),
                "自定义内容需要基础内容包，请指定 --package、配置 package 或使用含内容包的资源发布");
            anyhow::ensure!(rule_data_dir.is_none(), "历史玩法数据需要基础内容包");
            return Ok(None);
        }
    };
    let package = with_rule_data(with_custom_content(base, custom_content_path)?, rule_data_dir)?;
    let (classes, enums) = package.schema_stats();
    tracing::info!(
        tables = package.table_count(),
        classes,
        enums,
        content_hash = %package.content_hash,
        "package loaded"
    );
    if let Some((hash, rows)) = package.custom_content_summary() {
        tracing::info!(custom_content_hash = %hash, rows, "custom content loaded");
    }
    Ok(Some(Arc::new(package)))
}
