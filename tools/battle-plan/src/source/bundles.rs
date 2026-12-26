use super::{Inventory, Settings, read_file};
use anyhow::{Context, Result, ensure};
use dtnext_data::resources::{self, sha256};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::OnceLock,
};

const BUNDLE_LIMIT: u64 = 64 * 1024 * 1024;
const LIST_LIMIT: u64 = 32 * 1024 * 1024;
const MAX_BUNDLES: usize = 4096;

pub(super) struct Bundles<'a> {
    pub(super) entries: BTreeMap<String, Value>,
    install: Option<Installed>,
    cache: Option<PathBuf>,
    resources: &'a Path,
    release_id: &'a str,
    active_hash: &'a str,
    history: OnceLock<BTreeMap<String, BTreeSet<String>>>,
}

impl<'a> Bundles<'a> {
    pub(super) fn open(settings: &Settings<'a>, release: &'a resources::Release) -> Result<Self> {
        let active_hash = release
            .manifest
            .files
            .get("hot_update_list.json")
            .context("资源清单未绑定发布")?;
        let manifest = read_file(&release.root.join("hot_update_list.json"), LIST_LIMIT)?;
        ensure!(sha256(&manifest) == *active_hash, "资源清单未绑定发布");
        let active = entries(&manifest)?;
        drop(manifest);
        let install = settings.game.map(Installed::open).transpose()?;
        let cache = settings.cache.canonicalize().ok();
        ensure!(
            install.is_some() || cache.is_some(),
            "未找到本地资源缓存，请设置 --game 或 --cache"
        );
        Ok(Self {
            entries: active,
            install,
            cache,
            resources: settings.resources,
            release_id: &release.id,
            active_hash,
            history: OnceLock::new(),
        })
    }

    fn matches_history(&self, stem: &str, stamp: &str) -> bool {
        self.history
            .get_or_init(|| {
                verified_history(
                    self.resources,
                    self.release_id,
                    self.active_hash,
                    &self.entries,
                )
            })
            .get(stem)
            .is_some_and(|known| known.contains(stamp))
    }

    pub(super) fn read(
        &self,
        stem: &str,
        meta: &Value,
        inventory: &mut Inventory,
    ) -> Result<Option<Vec<u8>>> {
        if let Some(install) = &self.install
            && let Some(bytes) = install.get(stem, meta)?
        {
            inventory.from_install += 1;
            return Ok(Some(bytes));
        }
        if let Some(cache) = &self.cache {
            if let Some(bytes) =
                cached(cache, stem, meta, |stamp| self.matches_history(stem, stamp))?
            {
                inventory.from_cache += 1;
                return Ok(Some(bytes));
            }
            if cache.join(format!("anon_{stem}.dat")).is_file() {
                inventory.stale += 1;
            }
        }
        inventory.missing += 1;
        Ok(None)
    }
}

fn local(root: &Path, path: &Path, limit: u64) -> Result<Vec<u8>> {
    let file = path.canonicalize()?;
    ensure!(file.starts_with(root), "资源路径越界");
    read_file(&file, limit)
}

fn entries(bytes: &[u8]) -> Result<BTreeMap<String, Value>> {
    let mut value: Value = dtnext_json::from_slice(bytes)?;
    let mut entries = BTreeMap::new();
    let rows = value
        .get_mut("abInfos")
        .and_then(Value::as_array_mut)
        .context("热更新清单缺少 abInfos")?;
    for meta in std::mem::take(rows) {
        let Some(stem) = meta["name"].as_str().and_then(|s| s.strip_prefix("anon/")) else {
            continue;
        };
        let stem = stem.strip_suffix(".bin").context("匿名资源扩展名错误")?;
        ensure!(
            stem.len() == 32 && stem.bytes().all(|b| b.is_ascii_hexdigit()),
            "匿名资源名错误"
        );
        ensure!(
            entries.len() < MAX_BUNDLES && entries.insert(stem.to_owned(), meta).is_none(),
            "匿名资源过多或重复"
        );
    }
    ensure!(!entries.is_empty(), "没有匿名资源清单");
    Ok(entries)
}

// 重发时下载顺序 cid 可能变化，只有比对两份实际清单时才忽略该字段。
fn same_bundle(left: &Value, right: &Value) -> bool {
    let (Some(a), Some(b)) = (left.as_object(), right.as_object()) else {
        return left == right;
    };
    a.len() - usize::from(a.contains_key("cid")) == b.len() - usize::from(b.contains_key("cid"))
        && a.iter()
            .all(|(key, value)| key == "cid" || b.get(key) == Some(value))
}

// 工作区和独立构建的 JSON 键顺序可能不同，接受原序和规范排序两种来源戳。
fn metadata_stamps(meta: &Value) -> impl Iterator<Item = String> {
    let bytes = serde_json::to_vec(meta).expect("JSON value");
    let canonical = std::iter::once_with(move || {
        let mut sorted = meta.clone();
        sorted.sort_all_objects();
        serde_json::to_vec(&sorted).expect("JSON value")
    });
    std::iter::once(sha256(&bytes))
        .chain(canonical.filter(move |b| *b != bytes).map(|b| sha256(&b)))
}

fn verified_history(
    root: &Path,
    active_id: &str,
    active_hash: &str,
    active: &BTreeMap<String, Value>,
) -> BTreeMap<String, BTreeSet<String>> {
    let mut stamps = BTreeMap::<String, BTreeSet<String>>::new();
    let mut seen = BTreeSet::from([active_hash.to_owned()]);
    let Ok(dirs) = fs::read_dir(root.join("releases")) else {
        return stamps;
    };
    for dir in dirs.flatten() {
        let Some(id) = dir.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if id == active_id || id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let Ok(m) = resources::read_release_manifest(&dir.path(), &id) else {
            continue;
        };
        let Some(hash) = m.files.get("hot_update_list.json") else {
            continue;
        };
        if seen.contains(hash) {
            continue;
        }
        let Ok(bytes) = read_file(&dir.path().join("hot_update_list.json"), LIST_LIMIT) else {
            continue;
        };
        if sha256(&bytes) != *hash {
            continue;
        }
        seen.insert(hash.clone());
        let Ok(old) = entries(&bytes) else { continue };
        for (stem, meta) in old {
            if active.get(&stem).is_some_and(|now| same_bundle(&meta, now)) {
                stamps
                    .entry(stem)
                    .or_default()
                    .extend(metadata_stamps(&meta));
            }
        }
    }
    stamps
}

struct Installed {
    root: PathBuf,
    // 安装目录下的基础包和热更包必须分别用各自的清单核对。
    sources: Vec<(PathBuf, BTreeMap<String, Value>)>,
}

impl Installed {
    fn open(game: &Path) -> Result<Self> {
        let root = game.canonicalize().context("无法访问游戏目录")?;
        let data = root.join("Arknights_Data");
        let mut sources = vec![];
        for dir in [
            data.join("PersistentData/Bundles"),
            data.join("StreamingAssets/AB/Windows"),
        ] {
            let path = dir.join("hot_update_list.json");
            if !path.try_exists()? {
                continue;
            }
            let manifest = local(&root, &path, LIST_LIMIT)?;
            sources.push((dir, entries(&manifest)?));
        }
        ensure!(!sources.is_empty(), "游戏目录内缺少资源清单");
        Ok(Self { root, sources })
    }
    fn get(&self, stem: &str, meta: &Value) -> Result<Option<Vec<u8>>> {
        for (dir, items) in &self.sources {
            if !items.get(stem).is_some_and(|old| same_bundle(old, meta)) {
                continue;
            }
            let path = dir.join("anon").join(format!("{stem}.bin"));
            if !path.try_exists()? {
                continue;
            }
            let bytes = local(&self.root, &path, BUNDLE_LIMIT)?;
            ensure!(
                Some(bytes.len() as u64) == meta["abSize"].as_u64(),
                "游戏资源大小不符: {stem}"
            );
            return Ok(Some(bytes));
        }
        Ok(None)
    }
}

fn cached(
    root: &Path,
    stem: &str,
    meta: &Value,
    known: impl FnOnce(&str) -> bool,
) -> Result<Option<Vec<u8>>> {
    let p = root.join(format!("anon_{stem}.dat"));
    let mark = p.with_extension("json");
    if !p.try_exists()? || !mark.try_exists()? {
        return Ok(None);
    }
    let saved: Value = dtnext_json::from_slice(&local(root, &mark, 4096)?)?;
    let stamp = saved["metadata"].as_str().context("缓存缺少来源戳")?;
    if !metadata_stamps(meta).any(|s| s == stamp) && !known(stamp) {
        return Ok(None);
    }
    let bytes = local(root, &p, BUNDLE_LIMIT)?;
    ensure!(
        Some(bytes.len() as u64) == meta["totalSize"].as_u64() && saved["sha256"] == sha256(&bytes),
        "资源缓存哈希或长度不符: {stem}"
    );
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))?;
    ensure!(zip.len() == 1, "资源缓存条目数量错误");
    let entry = zip.by_index(0)?;
    ensure!(
        Some(entry.size()) == meta["abSize"].as_u64() && entry.size() <= BUNDLE_LIMIT,
        "资源包展开长度不符"
    );
    let mut b = Vec::with_capacity(entry.size() as usize);
    entry.take(BUNDLE_LIMIT + 1).read_to_end(&mut b)?;
    ensure!(
        Some(b.len() as u64) == meta["abSize"].as_u64(),
        "资源展开不完整"
    );
    Ok(Some(b))
}
