//! 启动前资源更新与不可变发布选择；运行期不启动后台更新任务。
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context, Result};
use dtnext_core::config::ResourceUpdateConfig;
use dtnext_data::resources::Release;

/// 校验磁盘/更新器工作会读取与哈希大量文件，不占用异步 reactor 线程。
pub async fn prepare(config: Option<&ResourceUpdateConfig>) -> Result<Option<Release>> {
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

fn run_updater(config: &ResourceUpdateConfig) -> Result<()> {
    let updater = match &config.updater {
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
    };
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
