use super::{Component, archive, components, provenance};
use anyhow::{Context, Result, ensure};
use chrono::Utc;
use regex::Regex;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    env, fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

mod compiler;

struct Build<'a> {
    platform: &'a str,
    toolchain: &'a str,
    version: &'a str,
    target: &'static str,
    manifest: &'static str,
    profile: &'static str,
    gpui: bool,
    installed: bool,
    offline: bool,
    ci: bool,
    repo: PathBuf,
    dir: PathBuf,
    scratch: tempfile::TempDir,
    matrix: Vec<Component>,
}

struct Artifact<'a> {
    rule: &'a Component,
    source: PathBuf,
    version: &'a str,
}

pub(super) fn build(
    platform: &str,
    toolchain: &str,
    check: bool,
    installed: bool,
    offline: bool,
) -> Result<()> {
    let build = Build::prepare(platform, toolchain, installed, offline)?;
    let rustc = build.compiler_version()?;
    let mut cargo = build.cargo(check)?;
    if build.gpui {
        build.launcher(check)?;
    }
    if check {
        crate::execute(&mut cargo, false)?;
        if build.needs_proxy() {
            dtnext_client_bridge::build_proxy(&build.repo)?;
        }
        return Ok(());
    }

    let (label, commit, dirty) = provenance()?;
    ensure!(!build.ci || !dirty, "CI 发布需要干净的工作区");
    let metadata = build.metadata()?;
    let packages = metadata["packages"]
        .as_array()
        .context("Cargo 元数据缺少 packages")?;
    crate::execute(cargo.args(["--profile", build.profile]), false)?;
    let artifacts = build.artifacts(packages)?;
    let (_, current, changed) = provenance()?;
    ensure!(
        commit == current && (dirty || !changed),
        "构建期间工作区发生变更，请重新构建"
    );

    let mut manifest = json!({
        "schema":1, "release":label, "commit":commit, "dirty":dirty, "platform":build.platform,
        "target":build.target, "profile":build.profile, "rustc":rustc, "builtAt":Utc::now().to_rfc3339(), "components":[],
        "thirdPartyLicenses": third_party_licenses(packages)?
    });

    build.write_archive(&mut manifest, artifacts)
}

impl<'a> Build<'a> {
    fn prepare(
        platform: &'a str,
        toolchain: &'a str,
        installed: bool,
        offline: bool,
    ) -> Result<Self> {
        let target = match platform {
            "windows-x64-core" | "windows-x64-service" => "x86_64-pc-windows-gnu",
            "windows-x64-gpui" => "x86_64-pc-windows-msvc",
            "linux-x64" => "x86_64-unknown-linux-gnu",
            _ => anyhow::bail!("未知发布平台 {platform}"),
        };
        let (version, host) = toolchain
            .split_once('-')
            .context("请提供包含版本和宿主的完整工具链名")?;
        ensure!(
            Regex::new(r"^[0-9]+\.[0-9]+\.[0-9]+$")?.is_match(version)
                && host == target
                && platform.starts_with(env::consts::OS),
            "工具链 {toolchain} 或当前系统与发布平台 {platform} 不匹配"
        );
        let ci = env::var("GITHUB_ACTIONS").as_deref() == Ok("true");
        ensure!(!(installed && ci), "CI 必须使用固定版本的 rustup 工具链");
        let repo = env::current_dir()?;
        if cfg!(windows) {
            ensure!(
                matches!(
                    repo.to_string_lossy().as_bytes(),
                    [b'D'..=b'Z' | b'd'..=b'z', b':', b'\\' | b'/', ..]
                ),
                "Windows 发布构建需要非 C 盘工作区"
            );
        }
        let gpui = platform == "windows-x64-gpui";
        let (manifest, profile) = if gpui {
            ("tools/gpui/Cargo.toml", "release")
        } else {
            ("Cargo.toml", "production")
        };
        ensure!(
            Path::new(manifest).with_extension("lock").is_file(),
            "{manifest} 缺少 Cargo.lock"
        );
        let matrix = components(platform)?;
        let cache = if platform == "windows-x64-service" {
            "windows-x64-core"
        } else {
            platform
        };
        let dir = repo.join("target/release-ci").join(cache);
        let scratch = crate::scratch_dir("release-build-")?;

        Ok(Self {
            platform,
            toolchain,
            version,
            installed,
            offline,
            target,
            manifest,
            profile,
            ci,
            gpui,
            repo,
            dir,
            scratch,
            matrix,
        })
    }

    fn needs_proxy(&self) -> bool {
        self.matrix.iter().any(|rule| rule.id == "loader-dll")
    }

    fn artifacts<'b>(&'b self, packages: &'b [Value]) -> Result<Vec<Artifact<'b>>> {
        let root = self.dir.join(self.target).join(self.profile);
        let valid_version = Regex::new(r"^[0-9]+\.[0-9]+\.[0-9]+([+-][A-Za-z0-9.+-]+)?$")?;
        let proxy = if self.needs_proxy() {
            Some(dtnext_client_bridge::build_proxy(&self.repo)?)
        } else {
            None
        };
        let mut artifacts = Vec::new();
        for rule in &self.matrix {
            let mut matches = packages
                .iter()
                .filter(|p| p["source"].is_null() && p["name"] == rule.package);
            let version = matches
                .next()
                .and_then(|p| p["version"].as_str())
                .filter(|s| valid_version.is_match(s) && matches.next().is_none())
                .with_context(|| format!("无法确定 {} 的唯一版本", rule.package))?;
            let source = if rule.id == "loader-dll" {
                proxy.clone().context("缺少代理加载器构建结果")?
            } else {
                root.join(
                    Path::new(&rule.path)
                        .file_name()
                        .context("无效的发布组件路径")?,
                )
            };
            check_binary(&source, rule.check_help, self.installed)
                .with_context(|| format!("校验失败 {}", source.display()))?;
            artifacts.push(Artifact {
                rule,
                source,
                version,
            });
        }

        Ok(artifacts)
    }

    fn write_archive(&self, manifest: &mut Value, artifacts: Vec<Artifact<'_>>) -> Result<()> {
        archive::write(manifest, |stage, manifest| {
            let mut stamps = Vec::new();
            for Artifact {
                rule,
                source,
                version,
            } in artifacts
            {
                stamps.push(stage_component(stage, manifest, rule, &source, version)?);
            }
            manifest["components"] = Value::Array(stamps);
            let files = crate::tool_catalog::PROJECT_LICENSE_FILES
                .iter()
                .copied()
                .chain(
                    crate::tool_catalog::GAMEPLAY_CATALOGS
                        .iter()
                        .copied()
                        .filter(|_| !self.gpui),
                );
            for file in files {
                let dest = stage.join(file);
                fs::create_dir_all(dest.parent().context("无效发布文件路径")?)?;
                fs::copy(self.repo.join(file), dest)?;
            }
            Ok(())
        })
    }
}

fn third_party_licenses(packages: &[Value]) -> Result<BTreeMap<String, &str>> {
    let mut licenses = BTreeMap::new();
    for pkg in packages {
        let name = pkg["name"].as_str().context("缺少包名")?;
        if pkg["source"].is_null() && name != "proc-macro-error2" {
            continue;
        }
        let version = pkg["version"].as_str().context("缺少包版本")?;
        let license = pkg["license"]
            .as_str()
            .filter(|s| !s.is_empty())
            .with_context(|| format!("缺少许可声明 {name} {version}"))?;
        licenses.insert(format!("{name}/{version}"), license);
    }
    Ok(licenses)
}

fn check_binary(path: &Path, check_help: bool, installed: bool) -> Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    ensure!(metadata.is_file(), "构建产物必须是普通文件");
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        ensure!(
            metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
            "构建产物不能是重解析点"
        );
    }
    let mut header = [0; 4];
    fs::File::open(path)?.read_exact(&mut header)?;
    let magic: &[u8] = if cfg!(windows) { b"MZ" } else { b"\x7fELF" };
    ensure!(header.starts_with(magic), "构建产物格式错误");
    if check_help {
        let mut cmd = Command::new(path);
        if installed {
            crate::Workspace::discover(&env::current_dir()?).configure(&mut cmd)?;
        }
        let status = cmd.arg("--help").stdout(Stdio::null()).status()?;
        ensure!(status.success(), "--help 失败，{status}");
    }
    Ok(())
}

fn stage_component(
    stage: &Path,
    manifest: &Value,
    rule: &Component,
    source: &Path,
    version: &str,
) -> Result<Value> {
    let dest = stage.join(&rule.path);
    fs::create_dir_all(dest.parent().context("缺少发布组件目录")?)?;
    fs::copy(source, &dest)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&dest)?.permissions().mode() | 0o555;
        fs::set_permissions(&dest, fs::Permissions::from_mode(mode))?;
    }
    let (size, hash) = crate::version_stamp::digest(&dest)?;
    let mut stamp = json!({
        "schema":1, "id":rule.id, "sha256":hash, "size":size, "version":version
    });
    for key in ["commit", "dirty", "builtAt", "release", "target", "profile"] {
        stamp[key] = manifest[key].clone();
    }
    fs::write(
        stage.join(format!("{}.version.json", rule.path)),
        serde_json::to_vec_pretty(&stamp)?,
    )?;
    stamp["file"] = json!(rule.path);
    Ok(stamp)
}
