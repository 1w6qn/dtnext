use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use dtnext_data::resources;
use serde::{Deserialize, Serialize};

use super::{Catalog, Library, Release};
use crate::backend;

const REGISTRY: Catalog = Catalog {
    name: "resource-library.json",
    limit: 1024 * 1024,
};

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Registry {
    root: Option<PathBuf>,
    libraries: BTreeMap<PathBuf, Preferences>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Preferences {
    selected: Option<String>,
    names: BTreeMap<String, String>,
    deleted: BTreeSet<String>,
}

impl Registry {
    fn root(&self, repo: &Path) -> Result<PathBuf> {
        let path = self
            .root
            .clone()
            .unwrap_or_else(|| repo.join("data/resources"));
        ensure!(backend::safe_path(&path), "资源库必须位于本机磁盘");
        if path.try_exists()? {
            ensure!(
                path.is_dir() && path.canonicalize()? == path,
                "资源库目录异常"
            );
        }
        Ok(path)
    }
}

pub(super) fn scan(repo: &Path, library: &mut Library) -> Result<()> {
    let registry: Registry = REGISTRY.read(repo)?;
    library.root = registry.root(repo)?;
    let folder = library.root.join("releases");
    if !folder.try_exists()? {
        return Ok(());
    }
    ensure!(folder.canonicalize()? == folder, "资源目录指向其他位置");
    let prefs = registry.libraries.get(&library.root);
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let id = entry.file_name().to_string_lossy().into_owned();
        if !backend::hex64(&id) || prefs.is_some_and(|p| p.deleted.contains(&id)) {
            continue;
        }
        if let Ok(release) = describe(&entry.path(), &id) {
            library.releases.push(release);
        }
    }
    library
        .releases
        .sort_by(|a, b| b.version.cmp(&a.version).then(a.id.cmp(&b.id)));
    let find = |id: &str| library.releases.iter().find(|r| r.id == id);
    // 手动固定的发布缺失时保留未选状态，避免切换到不同版本。
    let selected = match prefs.and_then(|p| p.selected.as_deref()) {
        Some(id) => find(id),
        None => resources::current_id_if_present(&library.root)?
            .as_deref()
            .and_then(find)
            .or_else(|| library.releases.first()),
    };
    library.selected_release = selected.map(|r| r.id.clone());
    Ok(())
}

fn describe(dir: &Path, id: &str) -> Result<Release> {
    let path = dir.join("release.json");
    ensure!(path.canonicalize()? == path, "资源清单指向其他位置");
    let manifest = resources::read_release_manifest(dir, id)?;
    let package = manifest.package.as_deref().context("发布缺少内容包")?;
    let hash = package
        .strip_prefix("pkg/")
        .filter(|id| backend::hex64(id))
        .context("内容包指纹无效")?;
    ensure!(
        manifest.files.contains_key("hot_update_list.json")
            && manifest.files.keys().all(|file| dir.join(file).is_file()),
        "发布不包含完整内容包"
    );
    let descriptor = dir.join(package).join("manifest.json");
    ensure!(
        descriptor.canonicalize()? == descriptor,
        "内容包清单指向其他位置"
    );
    let pkg: dtnext_data::manifest::PackageManifest =
        serde_json::from_slice(&backend::read_limit(&descriptor, 2 * 1024 * 1024)?)?;
    ensure!(pkg.content_hash == hash, "内容包指纹不符");
    for table in pkg.tables {
        let expected = table.payload_sha256.context("表缺少摘要")?;
        ensure!(
            manifest.files.get(&format!("{package}/{}", table.file)) == Some(&expected),
            "表摘要与发布不符"
        );
    }
    let version = manifest
        .res_version
        .filter(|v| crate::history_key(v))
        .context("资源版本无效")?;
    let client = manifest
        .client_version
        .filter(|v| {
            v.contains('.')
                && v.split('.')
                    .all(|part| !part.is_empty() && part.bytes().all(|c| c.is_ascii_digit()))
        })
        .context("客户端版本无效")?;
    Ok(Release {
        id: id.into(),
        version,
        client,
        package: hash.into(),
    })
}

pub fn select_release(repo: &Path, id: &str) -> Result<()> {
    resources::validate_release_id(id)?;
    REGISTRY.update(repo, |registry: &mut Registry| {
        let root = registry.root(repo)?;
        describe(&root.join("releases").join(id), id)?;
        registry.root = Some(root.clone());
        let prefs = registry.libraries.entry(root).or_default();
        ensure!(!prefs.deleted.contains(id), "该资源已移入回收区");
        prefs.selected = Some(id.into());
        Ok(())
    })
}

fn verify_dir(dir: &Path, id: &str) -> Result<()> {
    let release = describe(dir, id)?;
    let verified = resources::verify_release_dir(dir.to_owned(), id)?;
    #[derive(Deserialize)]
    struct HotList {
        #[serde(rename = "versionId")]
        version: String,
    }
    let hot: HotList = serde_json::from_slice(&backend::read_limit(
        &dir.join("hot_update_list.json"),
        64 * 1024 * 1024,
    )?)?;
    ensure!(hot.version == release.version, "热更清单与资源版本不符");
    if verified.manifest.files.contains_key("version.json") {
        let version = backend::read_json(&dir.join("version.json"), 1024 * 1024)?;
        ensure!(
            version["clientVersion"] == release.client && version["resVersion"] == release.version,
            "客户端或资源版本与发布不符"
        );
    }
    Ok(())
}

pub fn verify(repo: &Path, id: &str) -> Result<()> {
    resources::validate_release_id(id)?;
    let root = REGISTRY.read::<Registry>(repo)?.root(repo)?;
    verify_dir(&root.join("releases").join(id), id)
}

pub fn import(repo: &Path, path: &Path) -> Result<()> {
    let source = backend::local(path.to_str().context("资源目录名称无效")?)?;
    let id = source
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| backend::hex64(s))
        .context("请选择以 64 位 SHA-256 命名、包含 release.json 的完整发布目录")?;
    let descriptor = source.join("release.json");
    ensure!(
        descriptor.canonicalize()? == descriptor,
        "资源清单指向其他位置"
    );
    let bytes = backend::read_limit(&descriptor, 2 * 1024 * 1024)?;
    let manifest = resources::parse_release_manifest(&bytes, id)?;
    ensure!(manifest.files.len() <= 20_000, "发布文件过多");
    let root = REGISTRY.read::<Registry>(repo)?.root(repo)?;
    if root == repo.join("data/resources") && !root.try_exists()? {
        backend::subdirs(repo, &["data", "resources"])?;
    }
    ensure!(
        root.is_dir() && root.canonicalize()? == root,
        "资源库目录不存在或指向其他位置"
    );
    ensure!(
        !root
            .ancestors()
            .any(|p| p.join("Arknights.exe").is_file() && p.join("Arknights_Data").is_dir()),
        "不能将资源库导入游戏安装目录"
    );
    let folder = backend::subdirs(&root, &["releases"])?;
    ensure!(folder == root.join("releases"), "资源目录指向其他位置");
    let target = folder.join(id);
    if target.try_exists()? {
        verify_dir(&target, id)?;
    } else {
        let stage = tempfile::Builder::new()
            .prefix(".desktop-import-")
            .tempdir_in(&folder)?;
        fs::write(stage.path().join("release.json"), bytes)?;
        let mut budget = 4 * 1024 * 1024 * 1024_u64;
        for name in manifest.files.keys() {
            let from = source.join(name);
            ensure!(
                from.canonicalize()? == from && from.is_file(),
                "发布文件路径异常：{name}"
            );
            let file = fs::File::open(&from)?;
            let size = file.metadata()?.len();
            ensure!(
                size <= budget.min(512 * 1024 * 1024),
                "发布文件超过导入限制：{name}"
            );
            let dest = stage.path().join(name);
            fs::create_dir_all(dest.parent().context("发布文件目录无效")?)?;
            let mut out = fs::File::create_new(dest)?;
            ensure!(
                io::copy(&mut file.take(size + 1), &mut out)? == size,
                "发布文件已变化：{name}"
            );
            budget -= size;
        }
        resources::share_candidate_files(&root, stage.path(), &manifest)?;
        verify_dir(stage.path(), id)?;
        fs::rename(stage.path(), target)?;
    }
    REGISTRY.update(repo, |registry: &mut Registry| {
        ensure!(registry.root(repo)? == root, "资源库位置已变化，请重新选择");
        registry.root = Some(root.clone());
        let prefs = registry.libraries.entry(root).or_default();
        prefs.deleted.remove(id);
        prefs.selected = Some(id.into());
        Ok(())
    })
}
