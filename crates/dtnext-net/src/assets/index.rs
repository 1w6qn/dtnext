//! Maps each advertised file to an immutable source version. Never fall back by file name.
use anyhow::{ensure, Context, Result};
use bytes::Bytes;
pub use dtnext_core::config::{
    AssetDistributionConfig, AssetMode, AssetPlatform, AssetRegion, AssetSnapshot,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::Read,
    path::Path,
    sync::Arc,
};

const MANIFEST_LIMIT: u64 = 32 * 1024 * 1024;

pub struct Distribution {
    pub(super) platform: &'static str,
    pub(super) releases: BTreeMap<String, Release>,
    pub(super) version: Bytes,
    pub(super) network_config: Option<Bytes>,
    pub(super) client: reqwest::Client,
    pub(super) cdn: &'static str,
    pub active: String,
    pub patched: usize,
}

pub(super) struct Release {
    pub bytes: Bytes,
    pub files: BTreeMap<String, Object>,
}

#[derive(Clone)]
pub(super) struct Object {
    pub upstream: Arc<str>,
    pub local: Option<Arc<Path>>,
    pub bytes: u64,
}

struct Snapshot {
    original: Release,
    json: Value,
    by_name: BTreeMap<String, usize>,
}

fn read_small(path: &Path) -> Result<Vec<u8>> {
    let mut output = Vec::new();
    fs::File::open(path)
        .with_context(|| format!("open {}", path.display()))?
        .take(MANIFEST_LIMIT + 1)
        .read_to_end(&mut output)?;
    ensure!(
        (output.len() as u64) <= MANIFEST_LIMIT,
        "file too large: {}",
        path.display()
    );
    Ok(output)
}

fn validate_version(s: &str) -> Result<()> {
    ensure!(
        !s.is_empty()
            && s.len() <= 80
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
        "invalid resource version {s:?}"
    );
    Ok(())
}

fn download_name(name: &str, pack: bool) -> Result<String> {
    ensure!(
        !name.is_empty() && name.len() <= 240 && name.is_ascii(),
        "invalid asset name {name:?}"
    );
    ensure!(
        name.split('/')
            .all(|n| !n.is_empty() && n != "." && n != ".."),
        "invalid asset path {name:?}"
    );
    let flat = name.replace('/', "_").replace('#', "__");
    let stem = if pack || flat.ends_with(".dat") {
        flat.trim_end_matches(".dat")
    } else {
        flat.rsplit_once('.').map_or(flat.as_str(), |(a, _)| a)
    };
    ensure!(
        !stem.is_empty()
            && stem
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-.[+]()@ '".contains(&b)),
        "invalid download name for {name:?}"
    );
    Ok(format!("{stem}.dat"))
}

fn add_file(
    map: &mut BTreeMap<String, Object>,
    entry: &Value,
    version: &Arc<str>,
    local: &Option<Arc<Path>>,
    pack: bool,
    fallback_name: Option<&str>,
) -> Result<String> {
    let name = entry["name"]
        .as_str()
        .or(fallback_name)
        .context("asset without a name")?;
    let key = download_name(name, pack)?;
    let bytes = entry["totalSize"]
        .as_u64()
        .filter(|n| *n > 0)
        .context("invalid totalSize")?;
    ensure!(
        map.insert(
            key,
            Object {
                upstream: version.clone(),
                local: local.clone(),
                bytes
            }
        )
        .is_none(),
        "download name collision at {name}"
    );
    Ok(name.to_owned())
}

fn snapshot(
    cfg: &AssetDistributionConfig,
    version: &str,
    spec: &AssetSnapshot,
) -> Result<Snapshot> {
    validate_version(version)?;
    let file = spec.manifest.clone().unwrap_or_else(|| {
        Path::new(&cfg.history_root)
            .join(cfg.platform.as_str())
            .join(cfg.region.as_str())
            .join(version)
            .join("hot_update_list.json")
            .to_string_lossy()
            .into_owned()
    });
    let bytes = read_small(Path::new(&file))?;
    let json: Value = serde_json::from_slice(&bytes).with_context(|| format!("parse {file}"))?;
    ensure!(
        json["versionId"].as_str() == Some(version),
        "versionId does not match {version}: {file}"
    );
    let upstream: Arc<str> = Arc::from(version);
    let local: Option<Arc<Path>> = spec
        .asset_dir
        .as_ref()
        .map(|dir| {
            fs::canonicalize(dir)
                .with_context(|| format!("open asset directory {dir}"))
                .and_then(|p| {
                    ensure!(p.is_dir(), "asset directory is not a directory: {dir}");
                    Ok(Arc::from(p))
                })
        })
        .transpose()?;
    let mut files = BTreeMap::new();
    let entries = json["abInfos"]
        .as_array()
        .filter(|a| !a.is_empty())
        .context("empty or missing abInfos")?;
    let mut by_name = BTreeMap::new();
    for (index, entry) in entries.iter().enumerate() {
        let name = add_file(&mut files, entry, &upstream, &local, false, None)
            .with_context(|| format!("{version}: abInfos[{index}] {:?}", entry["name"]))?;
        ensure!(
            by_name.insert(name, index).is_none(),
            "duplicate bundle name in {version}"
        );
    }
    if let Some(entries) = json.get("packInfos").filter(|v| !v.is_null()) {
        for entry in entries.as_array().context("invalid packInfos")? {
            add_file(&mut files, entry, &upstream, &local, true, None)
                .with_context(|| format!("{version}: packInfos"))?;
        }
    }
    if json["fullPack"]["totalSize"]
        .as_u64()
        .is_some_and(|n| n != 0)
    {
        add_file(
            &mut files,
            &json["fullPack"],
            &upstream,
            &local,
            true,
            Some("fullpack"),
        )?;
    }
    Ok(Snapshot {
        original: Release {
            bytes: Bytes::from(bytes),
            files,
        },
        json,
        by_name,
    })
}

fn patchable(name: &str, source: &Value, base: &Value) -> bool {
    // Do not rewrite the signed graph, packed objects or encoded table/index bundles.
    const PREFIXES: &[&str] = &[
        "arts/",
        "audio/",
        "ui/",
        "activity/",
        "spritepack/",
        "voice/",
        "pkgrps/",
        "battle/",
        "scenes/",
        "avg/",
        "building/",
        "skinpack/",
        "chararts/",
        "arkvent/",
    ];
    PREFIXES.iter().any(|prefix| name.starts_with(prefix))
        && name.ends_with(".ab")
        && [source, base]
            .iter()
            .all(|e| e["pid"].is_null() || e["pid"].as_str() == Some(""))
        && ["cat", "meta", "type"]
            .iter()
            .all(|field| source[*field] == base[*field])
        && source["md5"]
            .as_str()
            .is_some_and(|m| m.len() == 32 && m.bytes().all(|b| b.is_ascii_hexdigit()))
        && source["abSize"].as_u64().is_some_and(|n| n > 0)
}

fn overlay(
    base: &Snapshot,
    layers: &[(String, Vec<String>)],
    versions: &BTreeMap<String, Snapshot>,
) -> Result<(String, Release, usize)> {
    let mut patch = base.json.clone();
    let mut files = base.original.files.clone();
    let mut changed = HashSet::new();
    for (ver, names) in layers {
        let source = &versions[ver];
        ensure!(source.json["manifestVersion"] == base.json["manifestVersion"],
            "{ver} uses a different manifest format; use historical mode or build a compatible graph");
        let automatic;
        let names = if names.is_empty() {
            let source_entries = &source.json["abInfos"];
            let base_entries = &base.json["abInfos"];
            automatic = source
                .by_name
                .iter()
                .filter_map(|(name, j)| {
                    let i = *base.by_name.get(name)?;
                    let old = &source_entries[*j];
                    let current = &base_entries[i];
                    (old["md5"] != current["md5"] && patchable(name, old, current))
                        .then(|| name.clone())
                })
                .collect::<Vec<_>>();
            ensure!(
                !automatic.is_empty(),
                "patch {ver} has no compatible changed bundles"
            );
            &automatic
        } else {
            names
        };
        let mut seen = HashSet::new();
        for name in names {
            ensure!(seen.insert(name), "duplicate bundle {name} in patch {ver}");
            let i = *base
                .by_name
                .get(name)
                .with_context(|| format!("{name} is absent from the current client graph"))?;
            let j = *source
                .by_name
                .get(name)
                .with_context(|| format!("{name} is absent from {ver}"))?;
            let entry = &source.json["abInfos"][j];
            ensure!(
                patchable(name, entry, &base.json["abInfos"][i]),
                "{ver}: {name} is packed, structural, or has incompatible metadata"
            );
            let dst = &mut patch["abInfos"][i];
            for key in ["md5", "totalSize", "abSize"] {
                dst[key] = entry[key].clone();
            }
            let key = download_name(name, false)?;
            files.insert(key.clone(), source.original.files[&key].clone());
            changed.insert(key);
        }
    }

    // Keep the client's separator and suffix length. Include the routing version
    // (and patch format) even when two downloads share the same inner MD5.
    let base_id = base.json["versionId"]
        .as_str()
        .context("missing base versionId")?;
    let split = base_id.rfind(['-', '_']).context("no version suffix")?;
    let suffix = &base_id[split + 1..];
    ensure!(
        matches!(suffix.len(), 6 | 8) && suffix.bytes().all(|b| b.is_ascii_hexdigit()),
        "cannot form a client-compatible versionId from {base_id}"
    );
    let mut sha = Sha256::new();
    sha.update(b"dtnext-asset-overlay-v1\0");
    sha.update(serde_json::to_vec(&patch)?);
    for (k, v) in &files {
        sha.update(k.as_bytes());
        sha.update([0]);
        sha.update(v.upstream.as_bytes());
        sha.update([0]);
    }
    let digest = format!("{:x}", sha.finalize());
    let id = format!("{}{}", &base_id[..=split], &digest[..suffix.len()]);
    ensure!(
        !versions.contains_key(&id),
        "derived resource version collides with an official version"
    );
    patch["versionId"] = json!(id);
    Ok((
        id,
        Release {
            bytes: Bytes::from(serde_json::to_vec(&patch)?),
            files,
        },
        changed.len(),
    ))
}

impl Distribution {
    /// The optional pair is the currently verified Windows/CN content release;
    /// Android and other regions must specify their own current snapshot.
    pub fn load(
        cfg: &AssetDistributionConfig,
        published: Option<(&str, &str, &Path)>,
    ) -> Result<Self> {
        let mut versions = cfg.snapshots.clone();
        let historical_or_current =
            cfg.mode != AssetMode::Historical || cfg.current_version.is_some();
        let current = if !historical_or_current {
            None
        } else if let Some(v) = &cfg.current_version {
            Some(v.clone())
        } else {
            ensure!(
                cfg.platform == AssetPlatform::Windows && cfg.region == AssetRegion::Cn,
                "only Windows/CN can infer current_version from a content release"
            );
            let (v, client, path) = published
                .context("set current_version or select a verified resource_update release")?;
            let entry = versions.entry(v.to_owned()).or_default();
            if entry.manifest.is_none() {
                entry.manifest = Some(path.to_string_lossy().into_owned());
            }
            if entry.client_version.is_none() {
                entry.client_version = Some(client.to_owned());
            }
            Some(v.to_owned())
        };

        let selected = match cfg.mode {
            AssetMode::Historical => cfg
                .historical_version
                .as_deref()
                .context("historical_version required")?,
            _ => current.as_deref().context("current_version required")?,
        };
        ensure!(
            cfg.mode == AssetMode::Historical || cfg.historical_version.is_none(),
            "historical_version only belongs to historical mode"
        );
        ensure!(
            (cfg.mode == AssetMode::Patch) != cfg.patches.is_empty(),
            "patch mode requires patches; other modes forbid them"
        );
        versions.entry(selected.to_owned()).or_default();
        let layers: Vec<_> = cfg
            .patches
            .iter()
            .map(|layer| (layer.version.clone(), layer.bundles.clone()))
            .collect();
        for (v, _) in &layers {
            ensure!(v != selected, "patch source is the selected base version");
            versions.entry(v.clone()).or_default();
        }
        let client_version = versions[selected]
            .client_version
            .as_deref()
            .filter(|s| {
                !s.is_empty()
                    && s.len() <= 64
                    && s.split('.')
                        .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
            })
            .context("selected snapshot requires a numeric dotted client_version")?;

        let index: BTreeMap<_, _> = versions
            .iter()
            .map(|(v, s)| {
                Ok((
                    v.clone(),
                    snapshot(cfg, v, s).with_context(|| format!("load asset version {v}"))?,
                ))
            })
            .collect::<Result<_>>()?;
        let derived = if cfg.mode == AssetMode::Patch {
            Some(overlay(&index[selected], &layers, &index)?)
        } else {
            None
        };
        let (active, patched) = derived
            .as_ref()
            .map_or((selected.to_owned(), 0), |(v, _, n)| (v.clone(), *n));
        let version = Bytes::from(serde_json::to_vec(
            &json!({"clientVersion":client_version,"resVersion":active}),
        )?);
        let mut releases: BTreeMap<_, _> =
            index.into_iter().map(|(k, v)| (k, v.original)).collect();
        if let Some((id, release, _)) = derived {
            releases.insert(id, release);
        }
        let network_config = cfg
            .network_config
            .as_deref()
            .map(Path::new)
            .map(read_small)
            .transpose()?
            .map(|data| -> Result<Bytes> {
                let envelope: Value = serde_json::from_slice(&data)?;
                ensure!(
                    envelope["sign"].as_str().is_some_and(|s| !s.is_empty())
                        && envelope["content"]
                            .as_str()
                            .is_some_and(|s| serde_json::from_str::<Value>(s).is_ok()),
                    "network_config must be an existing signed client network configuration"
                );
                Ok(Bytes::from(data))
            })
            .transpose()?;
        ensure!(
            cfg.platform != AssetPlatform::Windows || cfg.region == AssetRegion::Cn,
            "Windows distribution is supported only for CN"
        );
        let cdn = match cfg.region {
            AssetRegion::Cn => "ak.hycdn.cn",
            AssetRegion::En => "ark-us-static-online.yo-star.com",
            AssetRegion::Jp => "ark-jp-static-online.yo-star.com",
            AssetRegion::Kr => "ark-kr-static-online-1300509597.yo-star.com",
            AssetRegion::Tc => "ak-tw.hg-cdn.com",
        };
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(std::time::Duration::from_secs(10))
            .read_timeout(std::time::Duration::from_secs(30))
            .build()?;
        Ok(Self {
            platform: cfg.platform.as_str(),
            releases,
            version,
            network_config,
            client,
            cdn,
            active,
            patched,
        })
    }
}
