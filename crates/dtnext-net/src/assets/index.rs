//! Maps each advertised file to an immutable source version. Never fall back by file name.
use anyhow::{bail, ensure, Context, Result};
use bytes::Bytes;
pub use dtnext_core::config::{
    AssetConflictPolicy, AssetDistributionConfig, AssetMode, AssetPlatform, AssetRegion,
    AssetSnapshot,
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

pub(super) const MANIFEST_LIMIT: u64 = 32 * 1024 * 1024;

pub struct Distribution {
    pub(super) platform: &'static str,
    pub(super) releases: BTreeMap<String, Release>,
    pub(super) version: Bytes,
    pub(super) network_config: Option<Bytes>,
    pub(super) client: reqwest::Client,
    pub(super) cdn: &'static str,
    pub active: String,
    pub patched: usize,
    pub(super) history_cache: Option<super::cache::Cache>,
    decisions: Vec<PatchDecision>,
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

pub(super) struct Manifest {
    bytes: Bytes,
    json: Value,
}

impl Manifest {
    pub(super) fn parse(version: &str, bytes: Vec<u8>) -> Result<Self> {
        let json: Value =
            dtnext_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))?;
        ensure!(
            json["versionId"].as_str() == Some(version),
            "manifest versionId differs from {version}"
        );
        ensure!(
            json["abInfos"].as_array().is_some_and(|rows| !rows.is_empty()),
            "empty or missing abInfos"
        );
        Ok(Self { bytes: Bytes::from(bytes), json })
    }

    pub(super) fn manifest_version(&self) -> Option<&str> {
        self.json["manifestVersion"].as_str()
    }

    pub(super) fn bytes(&self) -> &Bytes {
        &self.bytes
    }

    pub(super) fn bundles(&self) -> &[Value] {
        self.json["abInfos"].as_array().expect("validated manifest bundles")
    }
}

pub(super) fn read_small(path: &Path) -> Result<Vec<u8>> {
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
    Manifest::parse(version, bytes)
        .and_then(|manifest| decode_snapshot(version, manifest, spec))
        .with_context(|| format!("parse {file}"))
}

fn decode_snapshot(version: &str, manifest: Manifest, spec: &AssetSnapshot) -> Result<Snapshot> {
    let json = &manifest.json;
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
    let mut by_name = BTreeMap::new();
    for (index, entry) in manifest.bundles().iter().enumerate() {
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
            bytes: manifest.bytes,
            files,
        },
        json: manifest.json,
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

const PAYLOAD_FIELDS: [&str; 3] = ["md5", "totalSize", "abSize"];

fn same_payload(a: &Value, b: &Value) -> bool {
    PAYLOAD_FIELDS.iter().all(|f| a[*f] == b[*f])
}

#[derive(serde::Serialize)]
struct PatchDecision {
    layer: String,
    bundle: Option<String>,
    source: Option<String>,
    action: &'static str,
    reason: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    previous_source: Option<String>,
}

impl PatchDecision {
    fn new(
        layer: &str,
        bundle: Option<&str>,
        source: &str,
        action: &'static str,
        reason: &'static str,
    ) -> Self {
        Self {
            layer: layer.to_owned(),
            bundle: bundle.map(str::to_owned),
            source: Some(source.to_owned()),
            action,
            reason,
            previous_source: None,
        }
    }

    fn without_source(mut self) -> Self {
        self.source = None;
        self
    }

    fn previous(mut self, version: String) -> Self {
        self.previous_source = Some(version);
        self
    }
}

fn overlay(
    base: &Snapshot,
    layers: &[(String, Vec<String>)],
    versions: &BTreeMap<String, Snapshot>,
    policy: AssetConflictPolicy,
) -> Result<(String, Release, usize, Vec<PatchDecision>)> {
    let mut patch = base.json.clone();
    let mut files = base.original.files.clone();
    let mut changed = HashSet::new();
    let mut decisions = Vec::new();
    let base_id = base.json["versionId"]
        .as_str()
        .context("missing base versionId")?;
    for (ver, names) in layers {
        let source = &versions[ver];
        if source.json["manifestVersion"] != base.json["manifestVersion"] {
            if policy == AssetConflictPolicy::Strict {
                bail!("{ver} uses a different manifest format");
            }
            decisions.push(PatchDecision::new(
                ver,
                None,
                base_id,
                "skipped",
                "manifest_format",
            ));
            continue;
        }
        let automatic;
        let names = if names.is_empty() {
            automatic = source
                .by_name
                .iter()
                .filter_map(|(name, j)| {
                    let i = *base.by_name.get(name)?;
                    let old = &source.json["abInfos"][*j];
                    let current = &base.json["abInfos"][i];
                    (!same_payload(old, current) && patchable(name, old, current))
                        .then(|| name.clone())
                })
                .collect::<Vec<_>>();
            if automatic.is_empty() {
                if policy == AssetConflictPolicy::Strict {
                    bail!("patch {ver} has no compatible changed bundles");
                }
                decisions.push(PatchDecision::new(
                    ver,
                    None,
                    base_id,
                    "skipped",
                    "no_compatible_changes",
                ));
            }
            &automatic
        } else {
            names
        };
        let mut seen = HashSet::new();
        for name in names {
            if !seen.insert(name) {
                if policy == AssetConflictPolicy::Strict {
                    bail!("duplicate bundle {name} in patch {ver}");
                }
                let winner = download_name(name, false)
                    .ok()
                    .and_then(|k| files.get(&k))
                    .map_or(base_id, |x| &x.upstream);
                decisions.push(PatchDecision::new(
                    ver,
                    Some(name),
                    winner,
                    "deduplicated",
                    "repeated_selector",
                ));
                continue;
            }
            let found = base.by_name.get(name).zip(source.by_name.get(name));
            let reason = match found {
                None if !base.by_name.contains_key(name) => Some("not_in_current_graph"),
                None => Some("not_in_source"),
                Some((&i, &j))
                    if !patchable(name, &source.json["abInfos"][j], &base.json["abInfos"][i]) =>
                {
                    Some("incompatible_bundle")
                }
                _ => None,
            };
            if let Some(reason) = reason {
                if policy == AssetConflictPolicy::Strict {
                    bail!("{ver}: {name}: {reason}");
                }
                let winner = download_name(name, false)
                    .ok()
                    .and_then(|k| files.get(&k))
                    .map_or(base_id, |x| &x.upstream);
                let decision = PatchDecision::new(ver, Some(name), winner, "kept", reason);
                decisions.push(if reason == "not_in_current_graph" {
                    decision.without_source()
                } else {
                    decision
                });
                continue;
            }
            let (&i, &j) = found.expect("compatibility checked");
            let entry = &source.json["abInfos"][j];
            let original = &base.json["abInfos"][i];
            let dst = &mut patch["abInfos"][i];
            let key = download_name(name, false)?;
            let before = files[&key].upstream.to_string();
            if same_payload(dst, entry) {
                decisions.push(PatchDecision::new(
                    ver,
                    Some(name),
                    &before,
                    "deduplicated",
                    "same_payload",
                ));
                continue;
            }
            if changed.contains(&key) && policy == AssetConflictPolicy::Strict {
                bail!("{ver}: {name}: conflicting payload from {before}");
            }
            for field in PAYLOAD_FIELDS {
                dst[field] = entry[field].clone();
            }
            if same_payload(original, entry) {
                changed.remove(&key);
                files.insert(key.clone(), base.original.files[&key].clone());
                decisions.push(
                    PatchDecision::new(ver, Some(name), base_id, "reverted", "matches_current")
                        .previous(before),
                );
            } else {
                if changed.contains(&key) {
                    decisions.push(
                        PatchDecision::new(
                            ver,
                            Some(name),
                            ver,
                            "replaced",
                            "later_compatible_layer",
                        )
                        .previous(before),
                    );
                }
                files.insert(key.clone(), source.original.files[&key].clone());
                changed.insert(key);
            }
        }
    }
    if changed.is_empty() {
        return Ok((
            base_id.to_owned(),
            Release {
                bytes: base.original.bytes.clone(),
                files,
            },
            0,
            decisions,
        ));
    }

    // Keep the client's separator and suffix length. Include the routing version
    // (and patch format) even when two downloads share the same inner MD5.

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
        decisions,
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
        let client_version = versions[selected].client_version.as_deref()
            .filter(|s| valid_client_version(s))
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
            Some(overlay(
                &index[selected],
                &layers,
                &index,
                cfg.conflict_policy,
            )?)
        } else {
            None
        };
        let (active, patched) = derived
            .as_ref()
            .map_or((selected.to_owned(), 0), |(v, _, n, _)| (v.clone(), *n));
        let version = Bytes::from(serde_json::to_vec(
            &json!({"clientVersion":client_version,"resVersion":active}),
        )?);
        let mut releases: BTreeMap<_, _> =
            index.into_iter().map(|(k, v)| (k, v.original)).collect();
        let decisions = if let Some((id, release, _, decisions)) = derived {
            releases.insert(id, release);
            decisions
        } else {
            Vec::new()
        };
        let network_config = cfg
            .network_config
            .as_deref()
            .map(Path::new)
            .map(read_small)
            .transpose()?
            .map(|data| -> Result<Bytes> {
                let envelope: Value = dtnext_json::from_slice(&data)?;
                ensure!(
                    envelope["sign"].as_str().is_some_and(|s| !s.is_empty())
                        && envelope["content"]
                            .as_str()
                            .is_some_and(|s| dtnext_json::from_str::<Value>(s).is_ok()),
                    "network_config must be an existing signed client network configuration"
                );
                Ok(Bytes::from(data))
            })
            .transpose()?;
        ensure!(
            cfg.platform != AssetPlatform::Windows || cfg.region == AssetRegion::Cn,
            "Windows distribution is supported only for CN"
        );
        let cdn = cdn_host(cfg.region);
        let client = cdn_client()?;
        Ok(Self {
            platform: cfg.platform.as_str(),
            releases,
            version,
            network_config,
            client,
            cdn,
            active,
            patched,
            decisions,
            history_cache: None,
        })
    }

    pub fn conflict_count(&self) -> usize {
        self.decisions.len()
    }

    pub fn preparation_report(&self) -> Result<Value> {
        let versions: Value = dtnext_json::from_slice(&self.version)?;
        let manifest = &self.releases.get(&self.active).context("active asset manifest missing")?.bytes;
        Ok(json!({
            "clientVersion": versions["clientVersion"],
            "resVersion": self.active,
            "manifestSha256": format!("{:x}", Sha256::digest(manifest)),
            "patched": self.patched,
            "decisions": self.decisions,
        }))
    }

    pub fn conflict_report(&self) -> Result<String> {
        Ok(serde_json::to_string_pretty(&json!({
            "resVersion": self.active,
            "patched": self.patched,
            "decisions": self.decisions,
        }))?)
    }
}


pub(super) fn valid_client_version(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64
        && s.split('.').all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

pub(super) fn cdn_host(region: AssetRegion) -> &'static str {
    match region {
        AssetRegion::Cn => "ak.hycdn.cn",
        AssetRegion::En => "ark-us-static-online.yo-star.com",
        AssetRegion::Jp => "ark-jp-static-online.yo-star.com",
        AssetRegion::Kr => "ark-kr-static-online-1300509597.yo-star.com",
        AssetRegion::Tc => "ak-tw.hg-cdn.com",
    }
}

pub(super) fn cdn_client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(std::time::Duration::from_secs(10))
        .read_timeout(std::time::Duration::from_secs(30))
        .build()?)
}

pub(super) fn asset_url(cdn: &str, platform: &str, version: &str, file: &str) -> reqwest::Url {
    let mut url = reqwest::Url::parse(&format!("https://{cdn}/assetbundle/official/{platform}/assets/"))
        .expect("fixed asset origin");
    url.path_segments_mut().expect("HTTP base").pop_if_empty().push(version).push(file);
    url
}

pub(super) fn indexed_history(
    platform: AssetPlatform, version: &str, client_version: &str,
    manifest: Manifest, dir: &Path, client: reqwest::Client, serve: bool,
) -> Result<Distribution> {
    validate_version(version)?;
    let snapshot = decode_snapshot(version, manifest, &AssetSnapshot::default())?;
    Ok(Distribution {
        platform: platform.as_str(),
        releases: BTreeMap::from([(version.to_owned(), snapshot.original)]),
        version: Bytes::from(serde_json::to_vec(&json!({
            "clientVersion":client_version,"resVersion":version
        }))?),
        network_config: None,
        client,
        cdn: cdn_host(AssetRegion::Cn),
        active: version.into(),
        patched: 0,
        decisions: Vec::new(),
        history_cache: serve.then(|| super::cache::Cache::new(dir.join("objects"))).transpose()?,
    })
}

pub(super) async fn publish_manifest(path: &Path, bytes: &[u8]) -> Result<()> {
    use tokio::io::AsyncWriteExt;
    let (mut file, pending) = super::cache::Pending::new(path).await?;
    file.write_all(bytes).await?;
    file.sync_all().await?;
    drop(file);
    pending.publish(path).await?;
    Ok(())
}
