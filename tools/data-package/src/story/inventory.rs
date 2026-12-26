use crate::update::installed::{ManifestSource, ResourcePaths};
use anyhow::{ensure, Context, Result};
use dtnext_data::resources::sha256;
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

const MAX_MANIFEST: u64 = 16 * 1024 * 1024;
const MAX_BUNDLE: u64 = 64 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    version_id: String,
    ab_infos: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    name: String,
    ab_size: u64,
    #[serde(default)]
    md5: String,
}

pub(super) struct Bundle {
    path: PathBuf,
    length: u64,
    hot: bool,
}

pub(super) struct Inventory {
    paths: ResourcePaths,
    manifest: ManifestSource,
    manifest_bytes: Vec<u8>,
    pub(super) version_id: String,
    pub(super) bundles: BTreeMap<String, Bundle>,
    pub(super) missing_bundles: usize,
}

fn read_local(root: &Path, path: &Path, limit: u64) -> Result<Vec<u8>> {
    let path = path.canonicalize()?;
    ensure!(path.starts_with(root), "资源文件越过游戏安装目录");
    let file = File::open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && meta.len() <= limit,
        "资源文件不是普通文件或超过大小限制"
    );
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= limit, "资源超过大小限制");
    Ok(bytes)
}

fn anonymous(name: &str) -> Option<&str> {
    let file = name.strip_prefix("anon/")?;
    let stem = file.strip_suffix(".bin")?;
    (stem.len() == 32 && stem.bytes().all(|byte| byte.is_ascii_hexdigit())).then_some(file)
}

impl Inventory {
    pub(super) fn open(game: &Path) -> Result<Self> {
        let paths = ResourcePaths::open(game)?;
        let root = &paths.root;
        let base = &paths.factory;
        let hot = &paths.hot;
        let base_path = base.join("hot_update_list.json");
        let base_bytes =
            read_local(root, &base_path, MAX_MANIFEST).context("无法读取游戏安装资源清单")?;
        let factory: Manifest =
            dtnext_json::from_slice(&base_bytes).context("游戏安装资源清单格式无效")?;
        let manifest = paths.active_manifest()?;
        let prefer_hot = manifest.hot;
        let (manifest_bytes, hot_manifest) = if prefer_hot {
            let bytes =
                read_local(root, &manifest.path, MAX_MANIFEST).context("无法读取热更新资源清单")?;
            let list: Manifest =
                dtnext_json::from_slice(&bytes).context("热更新资源清单格式无效")?;
            (bytes, Some(list))
        } else {
            (base_bytes, None)
        };
        let active = hot_manifest.as_ref().unwrap_or(&factory);
        let factory: BTreeMap<_, _> = factory
            .ab_infos
            .iter()
            .filter_map(|entry| Some((anonymous(&entry.name)?, entry)))
            .collect();
        let mut bundles = BTreeMap::new();
        let mut seen = BTreeSet::new();
        let mut missing_bundles = 0;
        for entry in &active.ab_infos {
            let Some(name) = anonymous(&entry.name) else {
                continue;
            };
            ensure!(seen.insert(name), "资源清单中存在重复的匿名资源包");
            ensure!(seen.len() <= 4096, "匿名资源包数量超过限制");
            let locate = |dir: &Path| {
                let file = dir.join("anon").join(name).canonicalize().ok()?;
                let meta = file.metadata().ok()?;
                (file.starts_with(root)
                    && meta.is_file()
                    && meta.len() == entry.ab_size
                    && (1..=MAX_BUNDLE).contains(&entry.ab_size))
                .then_some(file)
            };
            let local = prefer_hot
                .then(|| locate(&hot))
                .flatten()
                .map(|p| (p, true))
                .or_else(|| {
                    let old = factory.get(name)?;
                    if !prefer_hot
                        || (!entry.md5.is_empty()
                            && old.md5 == entry.md5
                            && old.ab_size == entry.ab_size)
                    {
                        locate(&base).map(|p| (p, false))
                    } else {
                        None
                    }
                });
            if let Some((path, hot)) = local {
                bundles.insert(
                    name.to_owned(),
                    Bundle {
                        path,
                        length: entry.ab_size,
                        hot,
                    },
                );
            } else {
                missing_bundles += 1;
            }
        }
        ensure!(
            !bundles.is_empty(),
            "没有可读取的本机资源包，请先完成游戏资源更新"
        );
        Ok(Self {
            paths,
            manifest,
            manifest_bytes,
            version_id: active.version_id.clone(),
            bundles,
            missing_bundles,
        })
    }

    pub(super) fn source_id(&self) -> String {
        format!("{}:{}", self.manifest.hot, sha256(&self.manifest_bytes))
    }

    pub(super) fn verify_manifest(&self) -> Result<()> {
        ensure!(
            self.paths.active_manifest()? == self.manifest
                && read_local(&self.paths.root, &self.manifest.path, MAX_MANIFEST)?
                    == self.manifest_bytes,
            "游戏资源正在更新，更新结束后请重试"
        );
        Ok(())
    }

    pub(super) fn assets(&self, bundle: &Bundle) -> Result<Vec<dtnext_unityfs::TextAsset>> {
        let bytes = read_local(&self.paths.root, &bundle.path, MAX_BUNDLE)
            .with_context(|| format!("无法读取本机资源包 {}", bundle.path.display()))?;
        ensure!(
            bytes.len() as u64 == bundle.length,
            "资源文件大小已变化，请重新载入目录"
        );
        dtnext_unityfs::extract_text_assets(&bytes)
    }

    pub(super) fn ordered(&self) -> Vec<(&String, &Bundle)> {
        let mut entries: Vec<_> = self.bundles.iter().collect();
        entries
            .sort_by_key(|(name, bundle)| (!bundle.hot, std::cmp::Reverse(bundle.length), *name));
        entries
    }
}
