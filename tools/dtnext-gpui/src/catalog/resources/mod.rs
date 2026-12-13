pub(crate) mod registry;

use anyhow::{Context, Result, ensure};
use dtnext_data::resources::{self, Manifest};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{fs, io::Read, path::{Path, PathBuf}, time::{SystemTime, UNIX_EPOCH}};
use crate::backend::{hex64, read_json, read_limit};
#[derive(Clone, Debug)]
pub struct Release {
    pub id: String,
    pub client: String,
    pub assets: String,
    pub package: PathBuf,
    pub group: String,
    pub directory: PathBuf,
}
pub struct Releases {
    pub all: Vec<Release>,
    pub selected: usize,
    pub rejected: usize,
}

pub fn releases(root: &Path) -> Result<Releases> {
    let current = read_json(&root.join("current.json"), 4096)
        .ok()
        .and_then(|v| v["release"].as_str().map(str::to_owned));
    ensure!(root.is_dir(), "资源根路径必须是目录");
    let releases_dir = root.join("releases");
    let folder = match releases_dir.symlink_metadata() {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Releases {
                all: Vec::new(),
                selected: 0,
                rejected: 0,
            });
        }
        metadata => {
            ensure!(metadata?.is_dir(), "releases 必须是普通目录");
            let folder = releases_dir.canonicalize()?;
            ensure!(folder == releases_dir, "releases 目录不能指向其他位置");
            folder
        }
    };
    let mut all = Vec::new();
    let mut rejected = 0;
    for entry in fs::read_dir(&folder)? {
        let Ok(entry) = entry else {
            rejected += 1;
            continue;
        };
        let id = entry.file_name().to_string_lossy().into_owned();
        if !hex64(&id) {
            continue;
        }
        let entry = entry.path();
        let result = read_release(&entry, &id);
        match result {
            Ok(r) => all.push(r),
            Err(_) => rejected += 1,
        }
    }
    all.sort_by(|(a, _), (b, _)| b.assets.cmp(&a.assets).then(a.id.cmp(&b.id)));
    // Compare only same-version candidates with the same indexed content package.
    let mut buckets = std::collections::BTreeMap::<_, Vec<usize>>::new();
    for i in 0..all.len() {
        let (release, manifest) = &all[i];
        let key = (release.client.clone(), release.assets.clone(), release.package.file_name().map(ToOwned::to_owned));
        let prior = buckets.entry(key).or_default();
        if let Some(j) = prior
            .iter()
            .copied()
            .find(|&j| {
                let (other, other_manifest) = &all[j];
                equivalent_release(release, manifest, other, other_manifest).unwrap_or(false)
            })
        {
            all[i].0.group = all[j].0.id.clone();
        } else {
            prior.push(i);
        }
    }
    let selected = all
        .iter()
        .position(|(r, _)| Some(&r.id) == current.as_ref())
        .unwrap_or(0);
    Ok(Releases {
        all: all.into_iter().map(|(release, _)| release).collect(),
        selected,
        rejected,
    })
}

fn read_release(entry: &Path, id: &str) -> Result<(Release, Manifest)> {
    ensure!(entry.symlink_metadata()?.file_type().is_dir());
    let manifest_path = entry.join("release.json");
    ensure!(manifest_path.canonicalize()? == manifest_path);
    let manifest = resources::read_release_manifest(entry, id)?;
    ensure!(manifest.files.contains_key("hot_update_list.json"));
    let package = manifest
        .package
        .as_deref()
        .filter(|path| path.strip_prefix("pkg/").is_some_and(hex64))
        .context("发行不包含完整内容包")?;
    let assets = manifest.res_version.as_deref().context("发行缺少资源版本")?;
    let client = manifest.client_version.as_deref().context("发行缺少客户端版本")?;
    ensure!(
        (1..=96).contains(&assets.len())
            && assets
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    );
    ensure!(
        client.contains('.')
            && client
                .split('.')
                .all(|part| !part.is_empty() && part.bytes().all(|x| x.is_ascii_digit()))
    );
    let expected_package = entry.join(package);
    ensure!(expected_package.canonicalize()? == expected_package);
    // 扫描只核对版本和包身份，不在界面线程逐个重算所有表、索引的摘要。
    let metadata = |name: &str, limit: u64| -> Result<Vec<u8>> {
        let path = entry.join(name);
        ensure!(path.canonicalize()? == path && path.is_file());
        let bytes = read_limit(&path, limit)?;
        ensure!(manifest.files.get(name) == Some(&resources::sha256(&bytes)));
        Ok(bytes)
    };
    #[derive(serde::Deserialize)]
    struct HotList {
        #[serde(rename = "versionId")]
        version: String,
    }
    let hot: HotList = dtnext_json::from_slice(&metadata("hot_update_list.json", 64 * 1024 * 1024)?)?;
    ensure!(hot.version == assets, "热更清单与发布版本不符");
    if manifest.files.contains_key("version.json") {
        let version: Value = dtnext_json::from_slice(&metadata("version.json", 1024 * 1024)?)?;
        ensure!(version["clientVersion"] == client && version["resVersion"] == assets,
            "客户端或资源版本与发布不符");
    }
    let pkg: dtnext_data::manifest::PackageManifest = dtnext_json::from_slice(
        &metadata(&format!("{package}/manifest.json"), 2 * 1024 * 1024)?,
    )?;
    ensure!(package.strip_prefix("pkg/") == Some(pkg.content_hash.as_str()), "内容包指纹不符");
    for table in &pkg.tables {
        let hash = table.payload_sha256.as_deref().filter(|s| hex64(s)).context("表缺少摘要")?;
        ensure!(manifest.files.get(&format!("{package}/{}", table.file)).map(String::as_str) == Some(hash),
            "表摘要与发布不符");
    }
    for file in manifest.files.keys() {
        ensure!(entry.join(file).is_file(), "发布缺少文件：{file}");
    }
    let package = expected_package;
    let release = Release {
        group: id.to_owned(),
        directory: entry.to_owned(),
        id: id.to_owned(),
        client: client.to_owned(),
        assets: assets.to_owned(),
        package,
    };
    Ok((release, manifest))
}

fn same_version(a: &Release, b: &Release) -> bool {
    a.client == b.client && a.assets == b.assets && a.package.file_name() == b.package.file_name()
}

fn equivalent_release(ra: &Release, a: &Manifest, rb: &Release, b: &Manifest) -> Result<bool> {
    let keys = |manifest: &Manifest| {
        manifest
            .config_keys
            .iter()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>()
    };
    if a.format_version != b.format_version || keys(a) != keys(b) {
        return Ok(false);
    }
    if a.files.is_empty()
        || a.files.len() != b.files.len()
        || a.files.get("hot_update_list.json").is_none()
        || a.files.get("hot_update_list.json") != b.files.get("hot_update_list.json")
    {
        return Ok(false);
    }
    let mut budget = 16 * 1024 * 1024_u64;
    for (name, hash) in &a.files {
        let Some(other) = b.files.get(name) else {
            return Ok(false);
        };
        if hash == other {
            continue;
        }
        if !name.ends_with(".json") || !hex64(hash) || !hex64(other) {
            return Ok(false);
        }
        let safe = |root: &Path| -> Result<PathBuf> {
            let rel = Path::new(name);
            ensure!(
                rel.components()
                    .all(|p| matches!(p, std::path::Component::Normal(_)))
            );
            let file = root.join(rel).canonicalize()?;
            ensure!(file.starts_with(root) && file.is_file());
            Ok(file)
        };
        let mut values = Vec::new();
        for (root, digest) in [(&ra.directory, hash), (&rb.directory, other)] {
            let bytes = read_limit(&safe(root)?, budget.min(4 * 1024 * 1024))?;
            budget -= bytes.len() as u64;
            if format!("{:x}", Sha256::digest(&bytes)) != *digest {
                return Ok(false);
            }
            // Preserve parsed JSON type and value semantics, not editorial whitespace.
            let raw = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
            values.push(dtnext_json::from_slice::<Value>(raw)?);
        }
        if values[0] != values[1] {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Import only immutable, fully checked releases; a matching alias is not copied.
pub(crate) fn import_release(root: &Path, source: &Path) -> Result<String> {
    let id = source
        .file_name()
        .and_then(|id| id.to_str())
        .filter(|id| hex64(id))
        .context("请选择以 64 位 SHA-256 命名、包含 release.json 的完整发布目录")?;
    let (row, source_manifest) = read_release(source, id)?;
    ensure!(root.is_dir(), "资源根路径必须是目录");
    ensure!(
        !root.ancestors().any(|dir| dir.join("Arknights.exe").is_file() && dir.join("Arknights_Data").is_dir()),
        "不能将资源库导入游戏安装目录"
    );
    let folder = root.join("releases");
    match fs::create_dir(&folder) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error).context("无法新建 releases 目录"),
    }
    let releases_dir = folder.canonicalize()?;
    ensure!(
        releases_dir == root.join("releases"),
        "资源目录指向其他位置"
    );
    let index = releases(root)?;
    for existing in &index.all {
        if existing.id == id {
            resources::verify_release_dir(existing.directory.clone(), id)?;
            resources::verify_release_dir(source.to_owned(), id)?;
            return Ok(existing.id.clone());
        }
        if same_version(existing, &row)
            && resources::read_release_manifest(&existing.directory, &existing.id)
                .and_then(|manifest| equivalent_release(existing, &manifest, &row, &source_manifest))
                .unwrap_or(false)
            && resources::verify_release_dir(existing.directory.clone(), &existing.id).is_ok()
        {
            resources::verify_release_dir(source.to_owned(), id)?;
            return Ok(existing.id.clone());
        }
    }
    let manifest_path = source.join("release.json");
    ensure!(
        manifest_path.canonicalize()? == manifest_path,
        "发布清单不在原目录"
    );
    let bytes = read_limit(&manifest_path, 2 * 1024 * 1024)?;
    let manifest = resources::parse_release_manifest(&bytes, id)?;
    ensure!(
        (1..=20_000).contains(&manifest.files.len()),
        "发布文件数无效"
    );
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let stage = releases_dir.join(format!(".desktop-import-{}-{stamp}", std::process::id()));
    fs::create_dir(&stage)?;
    let result = (|| -> Result<()> {
        let mut remainder = 4 * 1024 * 1024 * 1024_u64;
        for (entry, hash) in manifest.files {
            ensure!(hex64(&hash), "发布文件摘要无效：{entry}");
            let rel = resources::safe_relative(&entry)?;
            ensure!(entry != "release.json", "发布文件不能覆盖清单");
            let from = source.join(rel);
            ensure!(
                from.canonicalize()? == from && from.symlink_metadata()?.is_file(),
                "发布文件指向目录外：{entry}"
            );
            let file = fs::File::open(&from)?;
            let size = file.metadata()?.len();
            ensure!(
                size <= remainder.min(512 * 1024 * 1024),
                "发布文件超过本机导入限制：{entry}"
            );
            let dest = stage.join(rel);
            fs::create_dir_all(dest.parent().context("发布文件目录无效")?)?;
            let mut out = fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(dest)?;
            ensure!(
                std::io::copy(&mut file.take(size + 1), &mut out)? == size,
                "发布文件读取期间发生变化：{entry}"
            );
            remainder -= size;
        }
        fs::write(stage.join("release.json"), &bytes)?;
        resources::verify_release_dir(stage.clone(), id)?;
        let target = releases_dir.join(id);
        ensure!(!target.try_exists()?, "此指纹目录已存在，未覆盖任何文件");
        fs::rename(&stage, target)?;
        Ok(())
    })();
    if result.is_err()
        && stage
            .canonicalize()
            .is_ok_and(|path| path == stage && path.starts_with(&releases_dir))
    {
        let _ = fs::remove_dir_all(&stage);
    }
    result?;
    Ok(id.to_owned())
}
