use anyhow::{bail, ensure, Context, Result};
use bytes::Bytes;
pub use dtnext_config::{
    AssetConflictPolicy, AssetDistributionConfig, AssetMode, AssetPlatform, AssetRegion,
    AssetPatch, AssetSnapshot,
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
    client_version: String,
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

    pub(super) fn manifest_version(&self) -> Result<Option<&str>> {
        // 旧原生清单可以不声明 manifestVersion，但声明的值必须合法。
        self.json.get("manifestVersion")
            .map(|value| value.as_str().filter(|id| valid_version(id)).context("invalid manifestVersion"))
            .transpose()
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

pub(super) fn valid_version(s: &str) -> bool {
    (1..=80).contains(&s.len())
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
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
    ensure!(valid_version(version), "invalid resource version {version:?}");
    let file = match &spec.manifest {
        Some(path) => Path::new(path).to_owned(),
        None => Path::new(&cfg.history_root)
            .join(cfg.platform.as_str())
            .join(cfg.region.as_str())
            .join(version)
            .join("hot_update_list.json"),
    };
    let bytes = read_small(&file)?;
    Manifest::parse(version, bytes)
        .and_then(|manifest| decode_snapshot(version, manifest, spec))
        .with_context(|| format!("parse {}", file.display()))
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
        by_name.insert(name, index);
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
        source: Option<&str>,
        action: &'static str,
        reason: &'static str,
    ) -> Self {
        Self {
            layer: layer.to_owned(),
            bundle: bundle.map(str::to_owned),
            source: source.map(str::to_owned),
            action,
            reason,
            previous_source: None,
        }
    }

    fn previous(mut self, version: String) -> Self {
        self.previous_source = Some(version);
        self
    }
}

fn overlay(
    base_id: &str,
    layers: &[AssetPatch],
    versions: &BTreeMap<String, Snapshot>,
    policy: AssetConflictPolicy,
) -> Result<(String, Release, usize, Vec<PatchDecision>)> {
    let base = &versions[base_id];
    let mut patch = base.json.clone();
    let mut files = base.original.files.clone();
    let mut changed = HashSet::new();
    let mut decisions = Vec::new();
    for layer in layers {
        let ver = &layer.version;
        let source = &versions[ver];
        if source.json["manifestVersion"] != base.json["manifestVersion"] {
            if policy == AssetConflictPolicy::Strict {
                bail!("{ver} uses a different manifest format");
            }
            decisions.push(PatchDecision::new(
                ver,
                None,
                Some(base_id),
                "skipped",
                "manifest_format",
            ));
            continue;
        }
        let automatic = layer.bundles.is_empty();
        let names: &mut dyn Iterator<Item = &String> = if automatic {
            &mut source.by_name.keys()
        } else {
            &mut layer.bundles.iter()
        };
        let mut seen = HashSet::new();
        let mut matched = false;
        for name in names {
            let pair = match (base.by_name.get(name), source.by_name.get(name)) {
                _ if !automatic && !seen.insert(name) => Err(("deduplicated", "repeated_selector")),
                (None, _) => Err(("kept", "not_in_current_graph")),
                (_, None) => Err(("kept", "not_in_source")),
                (Some(&i), Some(&j)) => {
                    let original = &base.json["abInfos"][i];
                    let entry = &source.json["abInfos"][j];
                    if automatic && same_payload(original, entry) {
                        continue;
                    }
                    if patchable(name, entry, original) {
                        Ok((i, original, entry))
                    } else {
                        Err(("kept", "incompatible_bundle"))
                    }
                }
            };
            let (i, original, entry) = match pair {
                Ok(pair) => pair,
                Err(_) if automatic => continue,
                Err((_, reason)) if policy == AssetConflictPolicy::Strict => bail!("{ver}: {name}: {reason}"),
                Err((action, reason)) => {
                    let winner = if base.by_name.contains_key(name) {
                        Some(files[&download_name(name, false)?].upstream.as_ref())
                    } else {
                        None
                    };
                    decisions.push(PatchDecision::new(ver, Some(name), winner, action, reason));
                    continue;
                }
            };
            matched = true;
            let dst = &mut patch["abInfos"][i];
            let key = download_name(name, false)?;
            let before = files[&key].upstream.to_string();
            if same_payload(dst, entry) {
                decisions.push(PatchDecision::new(
                    ver,
                    Some(name),
                    Some(&before),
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
                    PatchDecision::new(ver, Some(name), Some(base_id), "reverted", "matches_current")
                        .previous(before),
                );
            } else {
                if changed.contains(&key) {
                    decisions.push(
                        PatchDecision::new(
                            ver,
                            Some(name),
                            Some(ver),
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
        if automatic && !matched {
            if policy == AssetConflictPolicy::Strict {
                bail!("patch {ver} has no compatible changed bundles");
            }
            decisions.push(PatchDecision::new(
                ver, None, Some(base_id), "skipped", "no_compatible_changes",
            ));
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
        let selected = match (cfg.mode, cfg.current_version.as_deref()) {
            (AssetMode::Historical, _) => cfg.historical_version.as_deref()
                .context("historical_version required")?,
            (_, Some(current)) => current,
            (_, None) => {
                ensure!(
                    cfg.platform == AssetPlatform::Windows && cfg.region == AssetRegion::Cn,
                    "only Windows/CN can infer current_version from a content release"
                );
                let (version, client, path) = published
                    .context("set current_version or select a verified resource_update release")?;
                let entry = versions.entry(version.to_owned()).or_default();
                entry.manifest.get_or_insert_with(|| path.to_string_lossy().into_owned());
                entry.client_version.get_or_insert_with(|| client.to_owned());
                version
            }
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
        for layer in &cfg.patches {
            ensure!(layer.version != selected, "patch source is the selected base version");
            versions.entry(layer.version.clone()).or_default();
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
        let (active, derived, patched, decisions) = if cfg.mode == AssetMode::Patch {
            let (id, release, count, decisions) =
                overlay(selected, &cfg.patches, &index, cfg.conflict_policy)?;
            (id, Some(release), count, decisions)
        } else {
            (selected.to_owned(), None, 0, Vec::new())
        };
        let mut releases: BTreeMap<_, _> =
            index.into_iter().map(|(k, v)| (k, v.original)).collect();
        if let Some(release) = derived {
            releases.insert(active.clone(), release);
        }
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
            version: version_response(client_version, &active)?,
            client_version: client_version.to_owned(),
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
        let manifest = &self.releases.get(&self.active).context("active asset manifest missing")?.bytes;
        Ok(json!({
            "clientVersion": self.client_version,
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

fn version_response(client: &str, version: &str) -> Result<Bytes> {
    Ok(Bytes::from(serde_json::to_vec(&json!({
        "clientVersion": client, "resVersion": version,
    }))?))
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
    let snapshot = decode_snapshot(version, manifest, &AssetSnapshot::default())?;
    Ok(Distribution {
        platform: platform.as_str(),
        releases: BTreeMap::from([(version.to_owned(), snapshot.original)]),
        version: version_response(client_version, version)?,
        client_version: client_version.to_owned(),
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
