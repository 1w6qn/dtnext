//! Save artwork proven against the selected release, not the installed version label.
use std::{
    collections::{BTreeMap, HashMap},
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use dtnext_data::resources;
use image::RgbaImage;
use md5::{Digest, Md5};
use serde::Deserialize;

use super::source::{Decoded, Kind, LIMIT, decode};

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Source {
    pub(crate) game: PathBuf,
    pub(crate) installation_epoch: u64,
    pub(crate) directory: PathBuf,
    pub(crate) release_id: String,
    pub(crate) package: PathBuf,
    pub(crate) resource_version: String,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Ticket {
    pub(crate) source: Source,
    epoch: u64,
}

pub(crate) struct Requests<T> {
    epoch: u64,
    active: Option<Ticket>,
    result: Option<T>,
}

impl<T> Default for Requests<T> {
    fn default() -> Self {
        Self { epoch: 0, active: None, result: None }
    }
}

impl<T> Requests<T> {
    pub(crate) fn begin(&mut self, source: Option<Source>, refresh: bool) -> Option<Ticket> {
        if !refresh && self.active.as_ref().map(|t| &t.source) == source.as_ref() {
            return None;
        }
        self.epoch = self.epoch.wrapping_add(1);
        self.result = None;
        self.active = source.map(|source| Ticket { source, epoch: self.epoch });
        self.active.clone()
    }

    pub(crate) fn finish(&mut self, ticket: &Ticket, desired: Option<&Source>, result: T) -> bool {
        if self.active.as_ref() != Some(ticket) || desired != Some(&ticket.source) || self.result.is_some() {
            return false;
        }
        self.result = Some(result);
        true
    }

    pub(crate) fn view(&self, source: &Source) -> Option<&T> {
        (self.active.as_ref().is_some_and(|ticket| &ticket.source == source))
            .then(|| self.result.as_ref()).flatten()
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Catalog {
    version_id: String,
    ab_infos: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    name: String,
    #[serde(default)]
    md5: String,
    #[serde(default)]
    ab_size: u64,
    #[serde(default)]
    meta: u64,
}

fn ordinary(path: &Path) -> bool {
    path.canonicalize().ok().as_deref() == Some(path)
        && path.symlink_metadata().is_ok_and(|m| m.file_type().is_file())
}

fn read_bounded(path: &Path, max: u64) -> Result<Vec<u8>> {
    ensure!(ordinary(path), "资源文件缺失或指向其他位置");
    let file = File::open(path)?;
    ensure!(file.metadata()?.len() <= max, "资源文件超过读取上限");
    let mut data = Vec::new();
    file.take(max + 1).read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= max, "资源文件超过读取上限");
    Ok(data)
}

fn catalog(source: &Source) -> Result<Catalog> {
    let dir = &source.directory;
    ensure!(dir.canonicalize()?.as_path() == dir && dir.file_name().and_then(|x| x.to_str()) == Some(source.release_id.as_str()));
    ensure!(ordinary(&dir.join("release.json")));
    let manifest = resources::read_release_manifest(dir, &source.release_id)?;
    ensure!(manifest.res_version.as_deref() == Some(source.resource_version.as_str()));
    let package = manifest.package.as_deref().context("发布不包含内容包")?;
    ensure!(dir.join(resources::safe_relative(package)?) == source.package
        && source.package.canonicalize()? == source.package && source.package.is_dir(),
        "图片来源不属于当前内容包");
    let expected = manifest.files.get("hot_update_list.json").context("发布未登记资源清单")?;
    let bytes = read_bounded(&dir.join("hot_update_list.json"), 64 * 1024 * 1024)?;
    ensure!(resources::sha256(&bytes) == *expected, "发布的资源清单指纹不符");
    let catalog: Catalog = dtnext_json::from_slice(&bytes)?;
    ensure!(catalog.version_id == source.resource_version, "图片清单资源版本不符");
    Ok(catalog)
}

impl Entry {
    fn logical(&self, kind: Kind) -> Option<&str> {
        let (dir, name) = self.name.split_once('/')?;
        if !matches!((kind, dir), (Kind::Items, "arts") | (Kind::Operators, "spritepack")) {
            return None;
        }
        let stem = name.strip_suffix(".ab")?;
        if stem.is_empty() || stem.len() > 96 || !stem.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.') {
            return None;
        }
        let key = stem.split('.').next()?;
        kind.accepts(key).then_some(key)
    }

    fn valid_digest(&self) -> bool {
        self.ab_size > 0 && self.ab_size <= LIMIT
            && self.meta & 1 == 0
            && self.md5.len() == 32 && self.md5.bytes().all(|c| c.is_ascii_hexdigit())
    }

    fn native_bytes(&self, path: &Path) -> Result<Vec<u8>> {
        let bytes = read_bounded(path, self.ab_size)?;
        ensure!(bytes.len() as u64 == self.ab_size, "原生资源字节数不符");
        // Some installed artwork rows describe native bytes with MD5, even when
        // totalSize describes a differently sized transport. Do not assume the
        // reverse: if this digest cannot verify raw bytes, this path is unproven.
        ensure!(format!("{:x}", Md5::digest(&bytes)).eq_ignore_ascii_case(&self.md5), "原生资源摘要不符");
        Ok(bytes)
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Coverage {
    pub(crate) expected: usize,
    pub(crate) verified: usize,
    pub(crate) decoded: usize,
    pub(crate) skipped: usize,
    pub(crate) unavailable: usize,
    pub(crate) rejected: usize,
}

pub(crate) struct Images {
    pub(crate) items: HashMap<String, RgbaImage>,
    pub(crate) operators: HashMap<String, RgbaImage>,
    pub(crate) item_coverage: Coverage,
    pub(crate) operator_coverage: Coverage,
}

#[derive(Clone, Copy)]
pub(crate) enum DecodeTiming {
    Unknown,
    NotRun,
    Pending,
    Measured(u64),
}

pub(crate) fn read(source: &Source, mut decode_time: Option<&mut Option<Duration>>) -> Result<Images> {
    let catalog = catalog(source)?;
    let root = source.game.canonicalize()?;
    let tiers = [
        root.join("Arknights_Data/PersistentData/Bundles"),
        root.join("Arknights_Data/StreamingAssets/AB/Windows"),
    ];
    let (items, item_coverage) = group(&catalog, &tiers, Kind::Items, decode_time.as_deref_mut());
    let (operators, operator_coverage) = group(&catalog, &tiers, Kind::Operators, decode_time);
    Ok(Images { items, operators, item_coverage, operator_coverage })
}

fn group(
    catalog: &Catalog, tiers: &[PathBuf; 2], kind: Kind, mut decode_time: Option<&mut Option<Duration>>,
) -> (HashMap<String, RgbaImage>, Coverage) {
    let mut groups = BTreeMap::new();
    for row in &catalog.ab_infos {
        if let Some(key) = row.logical(kind) {
            groups.entry(key).and_modify(|entry| *entry = None).or_insert(Some(row));
        }
    }
    const GROUP_LIMIT: usize = 64;
    let mut coverage = Coverage {
        expected: groups.len(),
        skipped: groups.len().saturating_sub(GROUP_LIMIT),
        ..Coverage::default()
    };
    let mut images = HashMap::new();
    let mut remaining = 32 * 1024 * 1024;
    // Bounded independently from manifest size and runtime image memory.
    for row in groups.into_values().take(GROUP_LIMIT) {
        let Some(row) = row.filter(|r| r.valid_digest()) else {
            coverage.rejected += 1;
            continue;
        };
        let mut bad = false;
        let mut verified = false;
        for tier in tiers {
            let path = tier.join(&row.name);
            match fs::symlink_metadata(&path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(_) => { bad = true; continue; }
                Ok(_) => {}
            }
            let Ok(bytes) = row.native_bytes(&path) else { bad = true; continue };
            let before = images.len();
            let start = decode_time.as_ref().map(|_| Instant::now());
            let result = decode(kind, &bytes, &mut images, &mut remaining);
            if let (Some(total), Some(start)) = (decode_time.as_deref_mut(), start) {
                *total = Some(total.unwrap_or_default().saturating_add(start.elapsed()));
            }
            if matches!(result, Decoded::Invalid) {
                bad = true;
                continue;
            }
            verified = true;
            if images.len() > before {
                coverage.decoded += 1;
            }
            break;
        }
        if verified {
            coverage.verified += 1;
        } else if bad {
            coverage.rejected += 1;
        }
    }
    coverage.unavailable = coverage.expected - coverage.verified - coverage.rejected - coverage.skipped;
    (images, coverage)
}