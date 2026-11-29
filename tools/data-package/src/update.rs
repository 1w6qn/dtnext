//! 下载到缓存 -> 构建暂存发布 -> 全量校验 -> 原子切 current；任何中途失败均不动 current。
mod official;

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
const GACHA_DETAIL_KEY: &str = "gacha/gacha_detail_table.json";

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
    preserve_gacha_history: Option<bool>,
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
            preserve_gacha_history: None,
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
    #[serde(default)]
    merge_missing: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DirectorySource {
    prefix: String,
    source: PathBuf,
}

fn relative(base: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_owned()
    } else {
        base.join(path)
    }
}

fn merge_gacha_details(
    configs: &mut BTreeMap<String, Value>,
    mut incoming: Value,
    overwrite: bool,
) -> Result<()> {
    use std::collections::btree_map::Entry;
    match configs.entry(GACHA_DETAIL_KEY.to_owned()) {
        Entry::Vacant(entry) => {
            entry.insert(incoming);
        }
        Entry::Occupied(mut entry) => {
            let old = entry
                .get_mut()
                .get_mut("details")
                .and_then(Value::as_object_mut)
                .context("gacha baseline details must be an object")?;
            let new = incoming
                .as_object_mut()
                .and_then(|obj| obj.remove("details"))
                .and_then(|value| match value {
                    Value::Object(details) => Some(details),
                    _ => None,
                })
                .context("incoming gacha details must be an object")?;
            for (pool, detail) in new {
                if overwrite || !old.contains_key(&pool) {
                    old.insert(pool, detail);
                }
            }
        }
    }
    Ok(())
}

pub fn run(path: &Path, watch: Option<u64>) -> Result<()> {
    loop {
        let result = update_once(path, Mode::Publish);
        match (result, watch) {
            (Err(err), None) => return Err(err),
            (Err(err), Some(_)) => eprintln!("resource update failed; current unchanged: {err:#}"),
            (Ok(_), _) => {}
        }
        match watch {
            Some(seconds) => std::thread::sleep(Duration::from_secs(seconds)),
            None => return Ok(()),
        }
    }
}

pub fn prepare(path: &Path, expected_res: Option<&str>, expected_root: Option<&Path>) -> Result<()> {
    update_once(path, Mode::Prepare { expected_res, expected_root })
}

#[derive(Clone, Copy)]
enum Mode<'a> {
    Publish,
    Prepare {
        expected_res: Option<&'a str>,
        expected_root: Option<&'a Path>,
    },
}

fn release_summary(release: &resources::Release) -> Value {
    serde_json::json!({
        "release": release.id,
        "clientVersion": release.manifest.client_version,
        "resVersion": release.manifest.res_version,
        "contentHash": release.manifest.package.as_deref().and_then(|path| path.strip_prefix("pkg/")),
        "configCount": release.manifest.config_keys.len(),
    })
}

fn load_config(path: &Path) -> Result<Config> {
    let cfg: Config = toml::from_str(&fs::read_to_string(path)?)?;
    if cfg.timeout_sec == 0 || cfg.retries > 5 {
        bail!("timeout_sec must be positive; retries must be <= 5");
    }
    Ok(cfg)
}

pub fn check_config(path: &Path) -> Result<()> {
    load_config(path).context("校验资源更新器配置")?;
    println!("资源更新器配置校验通过（未下载或写入）");
    Ok(())
}

fn update_once(path: &Path, mode: Mode<'_>) -> Result<()> {
    let path = path
        .canonicalize()
        .context("locate resource update config")?;
    let base = path.parent().context("resource config parent")?;
    let cfg = load_config(&path)?;
    let preparing = matches!(mode, Mode::Prepare { .. });
    if preparing {
        if !cfg.excel || cfg.client_version.as_deref().is_none_or(str::is_empty) {
            bail!("prepare requires Excel and an explicit client_version matching the verified schemas");
        }
        if cfg.official_session.is_some() {
            bail!("prepare does not consume an official session; use a preparation config with trusted JSON snapshots");
        }
    }
    let root = relative(base, &cfg.root);
    let cache = relative(base, &cfg.cache);
    fs::create_dir_all(&root)?;
    if let Mode::Prepare { expected_root: Some(expected), .. } = mode {
        let expected = expected.canonicalize().context("resource_update.root must match the updater's root")?;
        if root.canonicalize()? != expected {
            bail!("resource_update.root does not match the updater's root");
        }
    }
    fs::create_dir_all(&cache)?;
    // 系统文件锁随进程退出释放；不能仅靠 lock 文件存在判定，避免崩溃后永久阻塞。
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(root.join("update.lock"))?;
    lock.try_lock_exclusive()
        .context("another resource update is running")?;
    let cache_lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(cache.join("update.lock"))?;
    cache_lock
        .try_lock_exclusive()
        .context("resource cache is in use")?;
    let baseline = if preparing {
        current_if_present(&root).context("verify resource baseline")?
    } else {
        None
    };
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("BestHTTP")
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(cfg.timeout_sec))
        .build()?;

    // 每次使用新 staging 目录。失败留下证据，下次不重放半成品。
    let stage = root.join(format!(".staging-{}", std::process::id()));
    if stage.exists() {
        fs::remove_dir_all(&stage)?;
    }
    fs::create_dir_all(&stage)?;
    let mut manifest = Manifest {
        format_version: 1,
        res_version: None,
        client_version: None,
        package: None,
        config_keys: Vec::new(),
        files: BTreeMap::new(),
    };
    if cfg.excel {
        let schemas = relative(base, &cfg.schemas);
        if !schemas.join("gacha_table.json").is_file() {
            bail!(
                "missing FBS schemas at {}; configure schemas before updating Excel",
                schemas.display()
            );
        }
        let version: Value =
            serde_json::from_slice(&get(&client, &cfg.version_url, MAX_JSON, cfg.retries)?)?;
        let observed = version["clientVersion"].as_str();
        if let Some(expected) = &cfg.client_version {
            if observed != Some(expected) {
                bail!("upstream clientVersion {observed:?} differs from configured {expected:?}; verify schemas and client compatibility before changing the pin");
            }
        }
        let res = version["resVersion"]
            .as_str()
            .context("version has no resVersion")?;
        if res.is_empty()
            || !res
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            bail!("invalid resVersion");
        }
        if let Mode::Prepare { expected_res: Some(expected), .. } = mode {
            if res != expected {
                bail!("upstream resVersion {res:?} differs from requested {expected:?}");
            }
        }
        let assets = cfg.assets_url.replace("{resVersion}", res);
        let hot_bytes = get(
            &client,
            &format!("{}/hot_update_list.json", assets.trim_end_matches('/')),
            MAX_JSON,
            cfg.retries,
        )?;
        let hot: Value = serde_json::from_slice(&hot_bytes)?;
        if let Some(v) = hot["versionId"].as_str() {
            if v != res {
                bail!("hot_update_list version does not match resVersion");
            }
        }
        let mut schema_hashes = BTreeMap::new();
        hash_tree(&schemas, &schemas, &mut schema_hashes)?;
        let inputs = serde_json::to_vec(&serde_json::json!({
            "hot_update_sha256": resources::sha256(&hot_bytes), "schemas": schema_hashes
        }))?;
        let hot_path = stage.join("hot_update_list.json");
        fs::write(&hot_path, &hot_bytes)?;
        let previous;
        let source = if preparing {
            baseline.as_ref()
        } else {
            previous = current_if_present(&root).context("verify previous resources before reuse")?;
            previous.as_ref()
        };
        let reused = reuse_excel(source, &stage, &inputs, &mut manifest)?;
        if !reused {
            let bundles = hot["abInfos"]
                .as_array()
                .context("hot update list has no abInfos")?;
            let bundle_dir = cache.join("bundles");
            fs::create_dir_all(&bundle_dir)?;
            let mut count = 0;
            let mut names = BTreeSet::new();
            for bundle in bundles {
                let name = bundle["name"].as_str().context("bundle has no name")?;
                if !name.starts_with("anon/") {
                    continue;
                }
                let stem = name
                    .strip_prefix("anon/")
                    .and_then(|s| s.strip_suffix(".bin"))
                    .context("unexpected anon bundle name")?;
                if stem.len() != 32 || !stem.bytes().all(|b| b.is_ascii_hexdigit()) {
                    bail!("invalid anon bundle name");
                }
                let file = format!("anon_{stem}.dat");
                if !names.insert(file.clone()) {
                    bail!("duplicate bundle name");
                }
                let size = bundle["totalSize"]
                    .as_u64()
                    .context("bundle has no totalSize")?;
                if size == 0 || size > MAX_BUNDLE {
                    bail!("bundle size exceeds limit");
                }
                let dest = bundle_dir.join(&file);
                let stamp = resources::sha256(&serde_json::to_vec(bundle)?);
                if !valid_bundle(&dest, size, &stamp)? {
                    let bytes = get(
                        &client,
                        &format!("{}/{file}", assets.trim_end_matches('/')),
                        MAX_BUNDLE,
                        cfg.retries,
                    )?;
                    validate_bundle_bytes(&bytes, bundle)?;
                    write_atomic(&dest, &bytes)?;
                    write_atomic(
                        &dest.with_extension("json"),
                        &serde_json::to_vec(&serde_json::json!({
                            "metadata": stamp, "sha256": resources::sha256(&bytes)
                        }))?,
                    )?;
                    count += 1;
                }
            }
            if names.is_empty() {
                bail!("hot update list has no anon bundles");
            }
            super::build(&bundle_dir, &hot_path, &stage)?;
            let mut packages: Vec<_> =
                fs::read_dir(stage.join("pkg"))?.collect::<std::io::Result<Vec<_>>>()?;
            if packages.len() != 1 {
                bail!("expected one generated content package");
            }
            let package = packages.remove(0).path();
            check_complete_package(&package)?;
            super::index_package(&package, &schemas)?;
            check_indexes(&package, &schemas)?;
            super::verify(&package)?;
            dtnext_data::Package::open(&package)?;
            manifest.package = Some(format!(
                "pkg/{}",
                package.file_name().unwrap().to_string_lossy()
            ));
            eprintln!(
                "excel: downloaded={count} cached={} res_version={res}",
                names.len() - count
            );
        } else {
            eprintln!("excel: unchanged res_version={res}; reused verified package");
        }
        manifest.res_version = Some(res.into());
        manifest.client_version = version["clientVersion"].as_str().map(str::to_owned);
        fs::write(
            stage.join("version.json"),
            serde_json::to_vec_pretty(&version)?,
        )?;
        fs::write(stage.join("excel-input.json"), inputs)?;
    } else if let Some(package) = &cfg.package {
        let source = relative(base, package).canonicalize()?;
        super::verify(&source)?;
        check_complete_package(&source)?;
        let pkg = dtnext_data::Package::open(&source)?;
        let rel = format!("pkg/{}", pkg.content_hash);
        copy_tree(&source, &stage.join(&rel))?;
        manifest.package = Some(rel);
    }

    let mut configs = BTreeMap::new();
    for source in &cfg.directory {
        let dir = relative(base, &source.source);
        let mut count = 0;
        for entry in fs::read_dir(&dir)
            .with_context(|| format!("read resource source directory {}", dir.display()))?
        {
            let entry = entry?;
            let path = entry.path();
            if !entry.file_type()?.is_file()
                || path.extension().and_then(|s| s.to_str()) != Some("json")
            {
                continue;
            }
            if entry.metadata()?.len() > MAX_JSON {
                bail!("JSON source too large");
            }
            let key = format!("{}/{}", source.prefix, entry.file_name().to_string_lossy());
            resources::validate_key(&key)?;
            let value = serde_json::from_slice::<Value>(&fs::read(&path)?)
                .with_context(|| format!("invalid resource source {}", path.display()))?;
            if configs.insert(key, value).is_some() {
                bail!("duplicate directory resource key");
            }
            count += 1;
        }
        if count == 0 {
            bail!("empty resource source directory: {}", dir.display());
        }
    }
    // 已结束的池不再出现在官服同步结果里；以此前校验发布继承它们。
    let preserve_gacha_history = cfg.preserve_gacha_history.unwrap_or_else(|| {
        cfg.official_session.is_some() || cfg.json.iter().any(|source| source.merge_missing)
    });
    if preserve_gacha_history {
        let loaded;
        let previous = if preparing {
            baseline.as_ref()
        } else {
            loaded = current_if_present(&root).context("verify previous resources for gacha history")?;
            loaded.as_ref()
        };
        if let Some(bytes) = previous.and_then(|release| release.configs.get(GACHA_DETAIL_KEY)) {
            merge_gacha_details(&mut configs, serde_json::from_slice(bytes)?, true)?;
        }
    }

    if let Some(session) = &cfg.official_session {
        let package = manifest
            .package
            .as_ref()
            .map(|p| dtnext_data::Package::open(stage.join(p)))
            .transpose()?;
        for (key, value) in official::fetch(&client, &relative(base, session), package.as_ref())? {
            if key == GACHA_DETAIL_KEY {
                merge_gacha_details(&mut configs, value, true)?;
            } else {
                configs.insert(key, value);
            }
        }
    }
    let mut keys = BTreeSet::new();
    for source in &cfg.json {
        resources::validate_key(&source.key)?;
        if !keys.insert(&source.key) {
            bail!("duplicate JSON source: {}", source.key);
        }
        if source.merge_missing && (source.key != GACHA_DETAIL_KEY || source.sha256.is_none()) {
            bail!("merge_missing requires the gacha detail key and a pinned sha256");
        }
        let bytes = if source.source.starts_with("https://") || source.source.starts_with("http://")
        {
            get(&client, &source.source, MAX_JSON, cfg.retries)?
        } else {
            let path = relative(base, Path::new(&source.source));
            if fs::metadata(&path)?.len() > MAX_JSON {
                bail!("JSON source too large");
            }
            fs::read(path)?
        };
        if let Some(want) = &source.sha256 {
            if resources::sha256(&bytes) != want.to_ascii_lowercase() {
                bail!("JSON source hash mismatch: {}", source.key);
            }
        }
        let value: Value = serde_json::from_slice(&bytes)
            .with_context(|| format!("invalid JSON source: {}", source.key))?;
        if source.merge_missing {
            resources::validate_config(GACHA_DETAIL_KEY, &value)?;
            merge_gacha_details(&mut configs, value, false)?;
        } else {
            configs.insert(source.key.clone(), value);
        }
    }
    for (key, mut value) in configs {
        resources::validate_key(&key)?;
        // 官服响应信封中的玩家 delta 不能成为资源库的一部分。
        if let Some(obj) = value.as_object_mut() {
            obj.remove("playerDataDelta");
        }
        resources::validate_config(&key, &value)?;
        let path = stage.join("configs").join(&key);
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(path, serde_json::to_vec(&value)?)?;
        manifest.config_keys.push(key);
    }
    if manifest.package.is_none() && manifest.config_keys.is_empty() {
        bail!("no resources configured; enable Excel or configure JSON/official sources");
    }
    hash_tree(&stage, &stage, &mut manifest.files)?;
    let bytes = serde_json::to_vec_pretty(&manifest)?;
    let id = resources::sha256(&bytes);
    fs::write(stage.join("release.json"), bytes)?;
    let releases = root.join("releases");
    fs::create_dir_all(&releases)?;
    let dest = releases.join(&id);
    let release = if dest.exists() {
        let release = resources::load_release(&root, &id)
            .context("existing immutable release is corrupt")?;
        fs::remove_dir_all(&stage)?;
        release
    } else {
        // 先验证 staging，再将其移入不可变发布库；失败不能留下占用 release ID 的目录。
        let release = resources::verify_release_dir(stage.clone(), &id)?;
        fs::rename(&stage, &dest)?;
        release
    };
    if preparing {
        let old = baseline.as_ref();
        let client_changed = old.and_then(|old| old.manifest.client_version.as_ref())
            .map(|old| Some(old) != release.manifest.client_version.as_ref());
        let resource_changed = old.and_then(|old| old.manifest.res_version.as_ref())
            .map(|old| Some(old) != release.manifest.res_version.as_ref());
        println!("{}", serde_json::to_string(&serde_json::json!({
            "baseline": old.map(release_summary),
            "candidate": release_summary(&release),
            "clientVersionChanged": client_changed,
            "resVersionChanged": resource_changed,
            "releaseChanged": old.is_none_or(|old| old.id != id),
        }))?);
        return Ok(());
    }
    write_atomic(
        &root.join("current.json"),
        &serde_json::to_vec_pretty(&Current {
            release: id.clone(),
        })?,
    )?;
    println!(
        "resources published: release={id} configs={} (effective on server restart)",
        manifest.config_keys.len()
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
    match fs::metadata(path) {
        Ok(meta) if meta.len() == size => {
            let sidecar = path.with_extension("json");
            let saved: Value = match fs::read(sidecar)
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
            {
                Some(saved) => saved,
                None => return Ok(false),
            };
            Ok(saved["metadata"].as_str() == Some(stamp)
                && saved["sha256"].as_str() == Some(resources::sha256(&fs::read(path)?).as_str()))
        }
        Ok(_) => Ok(false),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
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
    let manifest: Value = serde_json::from_slice(&fs::read(package.join("manifest.json"))?)?;
    let names: BTreeSet<_> = manifest["tables"]
        .as_array()
        .context("package tables")?
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    let missing: Vec<_> = super::TABLE_NAMES
        .iter()
        .filter(|n| !names.contains(**n))
        .collect();
    if !missing.is_empty() {
        bail!("incomplete Excel package; missing {missing:?}");
    }
    Ok(())
}

fn current_if_present(root: &Path) -> Result<Option<resources::Release>> {
    match fs::symlink_metadata(root.join("current.json")) {
        Ok(_) => resources::load_current(root).map(Some),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).context("inspect resource current pointer"),
    }
}

fn reuse_excel(
    previous: Option<&resources::Release>,
    stage: &Path,
    inputs: &[u8],
    manifest: &mut Manifest,
) -> Result<bool> {
    let Some(previous) = previous else {
        return Ok(false);
    };
    if previous.manifest.files.contains_key("excel-input.json")
        && fs::read(previous.root.join("excel-input.json"))? == inputs
    {
        if let Some(package) = &previous.manifest.package {
            copy_tree(&previous.root.join(package), &stage.join(package))?;
            manifest.package = Some(package.clone());
            return Ok(true);
        }
    }
    Ok(false)
}

fn check_indexes(package: &Path, schemas: &Path) -> Result<()> {
    let schemas = super::indexer::load_schemas(schemas)?;
    let manifest: Value = serde_json::from_slice(&fs::read(package.join("manifest.json"))?)?;
    for table in manifest["tables"].as_array().context("package tables")? {
        if table["decode"] != "fbo" {
            continue;
        }
        let name = table["name"].as_str().context("table name")?;
        let schema = schemas
            .get(name)
            .with_context(|| format!("missing schema for {name}"))?;
        let bytes = fs::read(package.join(table["file"].as_str().context("table file")?))?;
        super::indexer::build_containers(&bytes, schema)
            .with_context(|| format!("invalid indexes for {name}"))?;
    }
    if manifest["index_container_count"].as_u64().unwrap_or(0) == 0 {
        bail!("no package indexes generated");
    }
    Ok(())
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

fn hash_tree(root: &Path, dir: &Path, files: &mut BTreeMap<String, String>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            hash_tree(root, &entry.path(), files)?;
        } else {
            let name = entry
                .path()
                .strip_prefix(root)?
                .to_string_lossy()
                .replace('\\', "/");
            files.insert(name, resources::sha256(&fs::read(entry.path())?));
        }
    }
    Ok(())
}

/// std::fs::rename 在 Windows 也支持同卷替换现存文件；不先删除目标，避免 current 缺口。
pub(super) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = File::create(&temp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temp, path).context("atomic resource file replacement")?;
    Ok(())
}
