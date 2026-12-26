//! 下载到缓存 -> 构建暂存发布 -> 全量校验 -> 原子切 current；任何中途失败均不动 current。
mod candidate;
mod native_schema;
pub(crate) use native_schema::reindex;
include!("update/local_installation.rs");
mod transfer;
mod trust;

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use dtnext_data::resources::{self, Current, Manifest};
use fs2::FileExt;
use md5::{Digest, Md5};
use reqwest::blocking::Client;
use serde::Deserialize;
use serde_json::Value;

const MAX_JSON: u64 = 64 * 1024 * 1024;
const MAX_BUNDLE: u64 = 256 * 1024 * 1024;
const SCHEMA_RESOLUTION: &str = "fbo_index_v2";

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Config {
    root: PathBuf,
    cache: PathBuf,
    schemas: PathBuf,
    excel: bool,
    version_url: String,
    assets_url: String,
    client_version: Option<String>,
    timeout_sec: u64,
    retries: u32,
    /// 可选已存在的包（excel=false 时也可发布该包并为卡池同步提供表）。
    package: Option<PathBuf>,
    official_session: Option<PathBuf>,
    trust: Option<trust::Trust>,
    json: Vec<JsonSource>,
    directory: Vec<DirectorySource>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            root: "../data/resources".into(),
            cache: "../data/resource-cache".into(),
            schemas: "../data/schemas".into(),
            excel: true,
            version_url: "https://ak-conf.hypergryph.com/config/prod/official/Windows/version"
                .into(),
            assets_url: "https://ak.hycdn.cn/assetbundle/official/Windows/assets/{resVersion}"
                .into(),
            client_version: None,
            timeout_sec: 120,
            retries: 2,
            package: None,
            official_session: None,
            trust: None,
            json: Vec::new(),
            directory: Vec::new(),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct JsonSource {
    key: String,
    /// HTTPS URL 或相对配置文件的本地快照路径。URL 失败时不悄悄回退旧数据。
    source: String,
    sha256: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DirectorySource {
    prefix: String,
    source: PathBuf,
    #[serde(default)]
    optional: bool,
}

fn relative(base: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_owned()
    } else {
        base.join(path)
    }
}

pub fn run(path: &Path, watch: Option<u64>) -> Result<()> {
    loop {
        let result = update_once(path, Mode::Publish);
        match (result, watch) {
            (Err(err), None) => return Err(err),
            (Err(err), Some(_)) => {
                dtnext_log::diagnostic!("resource update failed; current unchanged: {err:#}")
            }
            (Ok(_), _) => {}
        }
        match watch {
            Some(seconds) => std::thread::sleep(Duration::from_secs(seconds)),
            None => return Ok(()),
        }
    }
}

pub fn inspect_installed(game: &Path) -> Result<()> {
    println!(
        "{}",
        serde_json::json!({"resVersion": installed::resource_version(game)?})
    );
    Ok(())
}

pub fn inspect_release(root: &Path, id: Option<&str>) -> Result<()> {
    let opened = match id {
        Some(id) => Some(resources::OpenedRelease::open(root, id)?),
        None => resources::OpenedRelease::current_if_present(root)?,
    };
    let summary = if let Some(opened) = opened {
        let release = &opened.release;
        let mut summary = release_summary(release);
        summary["packagePath"] = serde_json::to_value(
            release
                .package_path()
                .map(std::path::absolute)
                .transpose()?,
        )?;
        summary
    } else {
        Value::Null
    };
    println!("{summary}");
    Ok(())
}
pub fn prepare(
    path: &Path,
    expected_res: Option<&str>,
    expected_root: Option<&Path>,
    library_root: Option<&Path>,
    game: Option<(&Path, &str)>,
    archive: Option<(&str, Option<&Path>)>,
) -> Result<()> {
    update_once(
        path,
        Mode::Prepare {
            expected_res,
            expected_root,
            library_root,
            game,
            archive,
        },
    )
}

#[derive(Clone, Copy)]
enum Mode<'a> {
    Publish,
    Prepare {
        expected_res: Option<&'a str>,
        expected_root: Option<&'a Path>,
        library_root: Option<&'a Path>,
        game: Option<(&'a Path, &'a str)>,
        archive: Option<(&'a str, Option<&'a Path>)>,
    },
}

fn release_summary(release: &resources::Release) -> Value {
    serde_json::json!({
        "release": release.id,
        "clientVersion": release.manifest.client_version,
        "resVersion": release.manifest.res_version,
        "contentHash": release.manifest.package.as_deref().and_then(|path| path.strip_prefix("pkg/")),
        "configCount": release.manifest.config_keys.iter().filter(|key| !resources::archived_rule_key(key)).count(),
        "configRole": "archivedAuxiliaryFiles",
    })
}

fn load_config(path: &Path) -> Result<Config> {
    let cfg: Config = toml::from_str(&fs::read_to_string(path)?)?;
    if cfg.timeout_sec == 0 || cfg.retries > 5 {
        bail!("timeout_sec must be positive; retries must be <= 5");
    }
    if cfg.root.as_os_str().is_empty() || cfg.cache.as_os_str().is_empty() || cfg.root == cfg.cache
    {
        bail!("resource root and cache must be nonempty, distinct directories");
    }
    for source in &cfg.directory {
        resources::validate_key(&format!("{}/directory.json", source.prefix))?;
    }
    // 先拒绝静态配置错误，避免在下载和同步结束后才发现本批无法发布。
    let mut keys = BTreeSet::new();
    for source in &cfg.json {
        resources::validate_key(&source.key)?;
        if !keys.insert(&source.key) {
            bail!("duplicate JSON source: {}", source.key);
        }
        if source.source.trim().is_empty() {
            bail!("empty JSON source: {}", source.key);
        }
        if let Some(hash) = &source.sha256 {
            if hash.len() != 64 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                bail!("invalid JSON source sha256: {}", source.key);
            }
        }
    }
    if let Some(trust) = &cfg.trust {
        trust.check()?;
    }
    Ok(cfg)
}

pub fn check_config(path: &Path) -> Result<()> {
    load_config(path).context("校验资源更新器配置")?;
    println!("资源更新器配置校验通过（未下载或写入）");
    Ok(())
}

struct Update {
    config: Config,
    base: PathBuf,
    root: PathBuf,
    cache: PathBuf,
    client: Client,
    baseline: Option<resources::Release>,
    _release_lock: File,
    _cache_lock: File,
}

fn update_once(path: &Path, mode: Mode<'_>) -> Result<()> {
    let update = open_update(path, mode)?;
    let expected_res = match mode {
        Mode::Prepare { expected_res, .. } => expected_res,
        Mode::Publish => None,
    };
    let installed = if let Mode::Prepare {
        game: Some((dir, version)),
        ..
    } = mode
    {
        anyhow::ensure!(
            update.config.client_version.as_deref() == Some(version),
            "本机 PC {version} 尚不在本版本 DTNext 支持的表结构范围内"
        );
        anyhow::ensure!(
            !update
                .config
                .json
                .iter()
                .any(|src| src.source.starts_with("https://") || src.source.starts_with("http://")),
            "从安装目录准备资源需要使用本地配置源"
        );
        eprintln!("DTNEXT-PHASE 正在核对已安装的游戏资源。");
        Some(installed::Installed::open(dir, version, expected_res, &update.cache)
            .with_context(|| format!("PC {version} · 资源 {}。本机文件缺失或发生变化时，可在「本机资源」导入对应版本的完整发布。",
                expected_res.unwrap_or("本机当前版本")))?)
    } else {
        None
    };
    let archive = if let Mode::Prepare {
        archive: Some((id, source_root)),
        ..
    } = mode
    {
        let root = source_root.unwrap_or(&update.root);
        Some(
            resources::load_release(root, id)
                .with_context(|| format!("verify source release {id}"))?,
        )
    } else {
        None
    };
    let archive_id = archive.as_ref().map(|release| release.id.clone());
    let candidate = candidate::build(&update, expected_res, installed.as_ref(), archive).with_context(|| {
        if let Some(game) = &installed {
            format!("PC {} · 资源 {} 准备失败。请补齐下列文件，或在「本机资源」导入同版本完整发布。",
                game.version["clientVersion"].as_str().unwrap_or("?"),
                game.version["resVersion"].as_str().unwrap_or("?"))
        } else { "资源准备失败，原版本未改变".to_owned() }
    })?;
    if let Some(trust) = &update.config.trust {
        trust.verify(
            &update,
            &candidate,
            installed.is_some() || archive_id.is_some(),
        )?;
    }
    // 持有更新锁期间，当前不可变发布已在 open_update 完整校验。
    let release = match update.baseline.as_ref() {
        Some(baseline) if baseline.id == candidate.id && baseline.root.is_dir() => {
            candidate
                .stage
                .close()
                .context("remove redundant resource staging directory")?;
            baseline
        }
        _ => &install_candidate(&update.root, candidate)?,
    };
    match mode {
        Mode::Prepare { .. } => {
            report_candidate(update.baseline.as_ref(), release, archive_id.as_deref())
        }
        Mode::Publish => activate_release(&update.root, release),
    }
}

fn lock_directory(dir: &Path, message: &'static str) -> Result<File> {
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join("update.lock"))?;
    file.try_lock_exclusive().context(message)?;
    Ok(file)
}

fn open_update(path: &Path, mode: Mode<'_>) -> Result<Update> {
    let path = path
        .canonicalize()
        .context("locate resource update config")?;
    let base = path.parent().context("resource config parent")?;
    let cfg = load_config(&path)?;
    if matches!(mode, Mode::Publish) && cfg.trust.is_none() {
        bail!(
            "自动切换必须配置 [trust] 中的发布公钥与独立签名。请先使用 prepare 核对候选，不会改变 current.json。"
        );
    }
    if matches!(
        mode,
        Mode::Prepare {
            archive: Some(_),
            ..
        }
    ) {
        anyhow::ensure!(
            cfg.directory.is_empty() && cfg.json.is_empty() && cfg.official_session.is_none(),
            "--from-release preserves the source release's native resources; remove directory, json and official_session settings"
        );
    }
    if matches!(mode, Mode::Prepare { .. }) {
        if !cfg.excel || cfg.client_version.as_deref().is_none_or(str::is_empty) {
            bail!(
                "prepare requires Excel and an explicit client_version matching the verified schemas"
            );
        }
        if cfg.official_session.is_some() {
            bail!(
                "prepare does not consume an official session; use a preparation config with trusted JSON snapshots"
            );
        }
    }
    let (root, cache) = if let Mode::Prepare {
        library_root: Some(selected),
        game: Some(_),
        ..
    } = mode
    {
        let root = selected
            .canonicalize()
            .context("请选择已经保存的本机资源库")?;
        anyhow::ensure!(root.is_dir(), "资源库必须是目录");
        let cache = root.join(".resource-cache");
        if cache.try_exists()? {
            anyhow::ensure!(
                cache.canonicalize()? == cache && cache.is_dir(),
                "缓存目录不能指向其他位置"
            );
        }
        (root, cache)
    } else {
        (relative(base, &cfg.root), relative(base, &cfg.cache))
    };
    if let Mode::Prepare {
        game: Some((dir, _)),
        ..
    } = mode
    {
        let game = dir.canonicalize().context("无法识别游戏安装目录")?;
        installed::ensure_output_outside(&game, &root)?;
        installed::ensure_output_outside(&game, &cache)?;
    }
    fs::create_dir_all(&root)?;
    if let Mode::Prepare {
        expected_root: Some(expected),
        ..
    } = mode
    {
        let expected = expected
            .canonicalize()
            .context("resource_update.root must match the updater's root")?;
        if root.canonicalize()? != expected {
            bail!("resource_update.root does not match the updater's root");
        }
    }
    fs::create_dir_all(&cache)?;
    let release_lock = lock_directory(&root, "another resource update is running")?;
    let cache_lock = lock_directory(&cache, "resource cache is in use")?;
    let baseline = if matches!(
        mode,
        Mode::Prepare {
            archive: Some(_),
            ..
        }
    ) {
        None
    } else if matches!(mode, Mode::Prepare { .. }) || cfg.excel {
        resources::load_current_if_present(&root).context("verify resource baseline")?
    } else {
        None
    };
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("BestHTTP")
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(cfg.timeout_sec))
        .build()?;

    Ok(Update {
        config: cfg,
        base: base.to_owned(),
        root,
        cache,
        client,
        baseline,
        _release_lock: release_lock,
        _cache_lock: cache_lock,
    })
}

struct Candidate {
    stage: tempfile::TempDir,
    id: String,
}

fn install_candidate(root: &Path, candidate: Candidate) -> Result<resources::Release> {
    let Candidate { stage, id } = candidate;
    let releases = root.join("releases");
    fs::create_dir_all(&releases)?;
    let dest = releases.join(&id);
    if dest.exists() {
        let release =
            resources::load_release(root, &id).context("existing immutable release is corrupt")?;
        stage
            .close()
            .context("remove redundant resource staging directory")?;
        Ok(release)
    } else {
        // 先验证 staging，再将其移入不可变发布库；失败不能留下占用 release ID 的目录。
        let manifest = resources::read_release_manifest(stage.path(), &id)?;
        let (files, bytes) = resources::share_candidate_files(root, stage.path(), &manifest)?;
        let mut release = resources::verify_release_dir(stage.path().to_owned(), &id)?;
        dtnext_log::diagnostic!("resources: {files} 文件共享 {bytes} 字节");
        fs::rename(stage.path(), &dest)?;
        let _ = stage.keep();
        release.root = dest;
        Ok(release)
    }
}

fn report_candidate(
    old: Option<&resources::Release>,
    release: &resources::Release,
    archive_id: Option<&str>,
) -> Result<()> {
    let client_changed = old
        .and_then(|old| old.manifest.client_version.as_ref())
        .map(|old| Some(old) != release.manifest.client_version.as_ref());
    let resource_changed = old
        .and_then(|old| old.manifest.res_version.as_ref())
        .map(|old| Some(old) != release.manifest.res_version.as_ref());
    println!(
        "{}",
        serde_json::to_string(&serde_json::json!({
            "baseline": old.map(release_summary),
            "sourceRelease": archive_id,
            "candidate": release_summary(release),
            "clientVersionChanged": client_changed,
            "resVersionChanged": resource_changed,
            "releaseChanged": old.is_none_or(|old| old.id != release.id),
        }))?
    );
    Ok(())
}

fn activate_release(root: &Path, release: &resources::Release) -> Result<()> {
    write_atomic(
        &root.join("current.json"),
        &serde_json::to_vec_pretty(&Current {
            release: release.id.clone(),
        })?,
    )?;
    println!(
        "resources published: release={} configs={} (effective on server restart)",
        release.id,
        release.manifest.config_keys.len()
    );
    Ok(())
}

fn get(client: &Client, url: &str, limit: u64, retries: u32) -> Result<Vec<u8>> {
    let url = reqwest::Url::parse(url).context("invalid resource URL")?;
    if !matches!(url.scheme(), "https" | "http")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        bail!("resource URL must be HTTP(S) without embedded credentials");
    }
    for attempt in 0..=retries {
        let result = (|| -> Result<Vec<u8>> {
            let response = client
                .get(url.clone())
                .send()
                .map_err(|e| e.without_url())?
                .error_for_status()
                .map_err(|e| e.without_url())?;
            if response.content_length().is_some_and(|n| n > limit) {
                bail!("download too large");
            }
            let mut bytes = Vec::new();
            response.take(limit + 1).read_to_end(&mut bytes)?;
            if bytes.len() as u64 > limit {
                bail!("download exceeds size limit");
            }
            Ok(bytes)
        })();
        match result {
            Ok(bytes) => return Ok(bytes),
            Err(err) if attempt == retries => return Err(err.context("resource download failed")),
            Err(_) => std::thread::sleep(Duration::from_secs(1 << attempt)),
        }
    }
    unreachable!()
}

fn valid_bundle(path: &Path, size: u64, stamp: &str) -> Result<bool> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    let sidecar = path.with_extension("json");
    let Some(mut saved) = installed::read_file(&sidecar, 4096)
        .ok()
        .and_then(|b| dtnext_json::from_slice::<Value>(&b).ok())
    else {
        return Ok(false);
    };
    if file.metadata()?.len() != size || saved["metadata"] != stamp || !saved["sha256"].is_string()
    {
        return Ok(false);
    }
    let identity = installed_index::stamp(&file);
    if identity.is_some() && saved["fileStamp"].as_str() == identity.as_deref() {
        return Ok(true);
    }
    let mut hash = sha2::Sha256::new();
    if std::io::copy(&mut (&file).take(size + 1), &mut hash)? != size
        || saved["sha256"] != format!("{:x}", hash.finalize())
    {
        return Ok(false);
    }
    if let Some(identity) = identity {
        if installed_index::stamp(&file).as_ref() != Some(&identity) {
            return Ok(false);
        }
        saved["fileStamp"] = Value::String(identity);
        write_atomic(&sidecar, &serde_json::to_vec(&saved)?)?;
    }
    Ok(true)
}

fn validate_bundle_bytes(bytes: &[u8], bundle: &Value) -> Result<()> {
    if bytes.len() as u64 != bundle["totalSize"].as_u64().context("bundle totalSize")? {
        bail!("bundle size mismatch");
    }
    // anon 名称是身份键，不是下载内容的 MD5；meta&1 的四位 md5 是短令牌，客户端也跳过它。
    if bundle["meta"].as_u64().unwrap_or(0) & 1 == 0 {
        let md5 = bundle["md5"].as_str().context("bundle md5")?;
        if md5.len() != 32 || format!("{:x}", Md5::digest(bytes)) != md5.to_ascii_lowercase() {
            bail!("bundle MD5 mismatch");
        }
    }
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
    if archive.len() != 1 {
        bail!("bundle ZIP must have one entry");
    }
    let entry = archive.by_index(0)?;
    if entry.size() > MAX_BUNDLE
        || entry.size() != bundle["abSize"].as_u64().context("bundle abSize")?
    {
        bail!("bundle expanded size mismatch");
    }
    let mut expanded = Vec::new();
    entry
        .take(MAX_BUNDLE + 1)
        .read_to_end(&mut expanded)
        .context("bundle ZIP CRC validation")?;
    if expanded.len() as u64 > MAX_BUNDLE || !expanded.starts_with(b"UnityFS\0") {
        bail!("invalid UnityFS bundle");
    }
    Ok(())
}

fn check_complete_package(package: &Path) -> Result<()> {
    let manifest = dtnext_data::manifest::PackageManifest::load(package)?;
    let names: BTreeSet<_> = manifest
        .tables
        .iter()
        .map(|table| table.name.as_str())
        .collect();
    let missing: Vec<_> = crate::tables::TABLE_NAMES
        .iter()
        .filter(|n| !names.contains(**n))
        .collect();
    if !missing.is_empty() {
        bail!("incomplete Excel package; missing {missing:?}");
    }
    Ok(())
}

fn excel_inputs_match(
    root: &Path,
    manifest: &Manifest,
    fingerprint: &str,
    installed: bool,
) -> bool {
    if manifest.files.get("excel-input.json").map(String::as_str) == Some(fingerprint) {
        return true;
    }
    // A verified reindex has the same bundle and generic inputs with one extra
    // native schema fingerprint. It can be reused on installed-client imports.
    if !installed || !manifest.files.contains_key("excel-input.json") {
        return false;
    }
    let Ok(bytes) = fs::read(root.join("excel-input.json")) else {
        return false;
    };
    let Ok(mut value) = dtnext_json::from_slice::<Value>(&bytes) else {
        return false;
    };
    let Some(obj) = value.as_object_mut() else {
        return false;
    };
    obj.remove("native_rules_schema").is_some()
        && serde_json::to_vec(&value).is_ok_and(|bytes| resources::sha256(&bytes) == fingerprint)
}

fn reuse_excel(
    previous: Option<&resources::Release>,
    stage: &Path,
    fingerprint: &str,
    manifest: &mut Manifest,
    installed: bool,
) -> Result<bool> {
    let Some(previous) = previous else {
        return Ok(false);
    };
    if excel_inputs_match(&previous.root, &previous.manifest, fingerprint, installed) {
        if let Some(package) = &previous.manifest.package {
            copy_tree(&previous.root.join(package), &stage.join(package))?;
            fs::copy(
                previous.root.join("excel-input.json"),
                stage.join("excel-input.json"),
            )?;
            let prefix = format!("{package}/");
            manifest.files.extend(
                previous
                    .manifest
                    .files
                    .iter()
                    .filter(|(path, _)| path.starts_with(&prefix))
                    .map(|(path, hash)| (path.clone(), hash.clone())),
            );
            manifest.package = Some(package.clone());
            return Ok(true);
        }
    }
    Ok(false)
}

fn copy_tree(source: &Path, dest: &Path) -> Result<()> {
    fs::create_dir_all(dest)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        if ty.is_symlink() {
            bail!("symlinks are not supported in resource packages");
        }
        if ty.is_dir() {
            copy_tree(&entry.path(), &dest.join(entry.file_name()))?;
        } else if ty.is_file() {
            fs::copy(entry.path(), dest.join(entry.file_name()))?;
        }
    }
    Ok(())
}

fn hash_missing_files(root: &Path, dir: &Path, files: &mut BTreeMap<String, String>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            hash_missing_files(root, &entry.path(), files)?;
        } else {
            let name = entry
                .path()
                .strip_prefix(root)?
                .to_string_lossy()
                .replace('\\', "/");
            if let std::collections::btree_map::Entry::Vacant(slot) = files.entry(name) {
                slot.insert(resources::sha256(&fs::read(entry.path())?));
            }
        }
    }
    Ok(())
}

/// std::fs::rename 在 Windows 也支持同卷替换现存文件；不先删除目标，避免 current 缺口。
pub(super) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("resource file parent")?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path)
        .context("atomic resource file replacement")?;
    Ok(())
}
