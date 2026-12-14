//! Historical roams consume the archived CDN index, not Git file paths.
use super::{Distribution, index};
use anyhow::{Context, Result, ensure};
use dtnext_config::{AssetPlatform, AssetRegion};
use sha2::{Digest, Sha256};
use std::{path::Path, time::Duration};

const LOOKBACK: i64 = 7 * 86_400;

pub struct Selection<'a> {
    pub root: &'a Path,
    pub platform: AssetPlatform,
    pub activity: &'a str,
    pub start: i64,
    pub through: i64,
    pub exact: Option<&'a str>,
}

struct Entry {
    version: String,
    client: String,
    manifest_version: String,
    bytes: u64,
    hash: String,
    timestamp: i64,
}

fn csv_rows(text: &str) -> impl Iterator<Item = Vec<String>> + '_ {
    let mut chars = text.chars().peekable();
    std::iter::from_fn(move || {
        chars.peek()?;
        let mut columns = Vec::new();
        let mut current = String::new();
        let mut quoted = false;
        while let Some(ch) = chars.next() {
            match ch {
                '"' if quoted && chars.next_if_eq(&'"').is_some() => current.push('"'),
                '"' if quoted || current.is_empty() => quoted = !quoted,
                ',' if !quoted => columns.push(std::mem::take(&mut current)),
                '\r' | '\n' if !quoted => {
                    if ch == '\r' {
                        chars.next_if_eq(&'\n');
                    }
                    break;
                }
                _ => current.push(ch),
            }
        }
        columns.push(current);
        (!quoted).then_some(columns)
    })
}

fn leap(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn build_time(version: &str) -> Option<i64> {
    let (date, hash) = version.rsplit_once(['-', '_'])?;
    let fields: Vec<_> = date.split('-').collect();
    if fields.len() != 6
        || fields
            .iter()
            .any(|n| n.len() != 2 || !n.bytes().all(|c| c.is_ascii_digit()))
        || !(6..=8).contains(&hash.len())
        || !hash.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    let nums: Vec<i64> = fields
        .iter()
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    let (year, month, day, hour, minute, second) =
        (2000 + nums[0], nums[1], nums[2], nums[3], nums[4], nums[5]);
    if !(1..=12).contains(&month)
        || !(0..24).contains(&hour)
        || !(0..60).contains(&minute)
        || !(0..60).contains(&second)
    {
        return None;
    }
    let month_days = [
        31,
        if leap(year) { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let index = (month - 1) as usize;
    if !(1..=month_days[index]).contains(&day) {
        return None;
    }
    let days: i64 = (1970..year).map(|y| if leap(y) { 366 } else { 365 }).sum();
    Some(
        (days + month_days[..index].iter().sum::<i64>() + day - 1) * 86_400
            + (hour - 8) * 3600
            + minute * 60
            + second,
    )
}

fn entries(selection: &Selection<'_>, platform_root: &Path) -> Result<Vec<Entry>> {
    let file = platform_root.join("index.csv");
    let bytes = index::read_small(&file).with_context(|| {
        format!(
            "缺少 {} 历史资源索引；请放入本平台的 CDN 归档 index.csv，不能使用其他平台代替",
            selection.platform.as_str()
        )
    })?;
    let text = std::str::from_utf8(&bytes)?.trim_start_matches('\u{feff}');
    let mut rows = csv_rows(text);
    let header = rows.next().context("invalid history CSV header")?;
    let locate = |name: &str| {
        header
            .iter()
            .position(|x| x == name)
            .with_context(|| format!("missing history CSV column {name}"))
    };
    let (region, platform, version, clients, manifest, bytes, sha) = (
        locate("region")?,
        locate("platform")?,
        locate("version")?,
        locate("client_versions")?,
        locate("manifest_version")?,
        locate("bytes")?,
        locate("sha256")?,
    );
    let mut out = Vec::new();
    for values in rows {
        let get = |i| values.get(i).map(String::as_str).unwrap_or_default();
        if get(region) != "CN" || get(platform) != selection.platform.as_str() {
            continue;
        }
        let key = get(version);
        let Some(timestamp) = build_time(key) else {
            continue;
        };
        if timestamp > selection.through
            || selection.exact.map_or(
                timestamp < selection.start.saturating_sub(LOOKBACK),
                |exact| key != exact,
            )
        {
            continue;
        }
        let client = get(clients);
        let hash = get(sha);
        let id = get(manifest);
        let size: u64 = get(bytes).parse().unwrap_or_default();
        if !(1..=index::MANIFEST_LIMIT).contains(&size)
            || id.is_empty()
            || id.len() > 80
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            || !index::valid_client_version(client)
            || !client.contains('.')
            || hash.len() != 64
            || !hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            continue;
        }
        out.push(Entry {
            version: key.into(),
            client: client.into(),
            manifest_version: id.into(),
            bytes: size,
            hash: hash.into(),
            timestamp,
        });
    }
    out.sort_by(|a, b| {
        b.timestamp
            .cmp(&a.timestamp)
            .then_with(|| a.version.cmp(&b.version))
    });
    Ok(out)
}

impl Entry {
    fn verify(&self, raw: &[u8]) -> Result<()> {
        ensure!(
            raw.len() as u64 == self.bytes,
            "size differs from archived manifest"
        );
        ensure!(
            format!("{:x}", Sha256::digest(raw)).eq_ignore_ascii_case(&self.hash),
            "SHA-256 differs from archived manifest"
        );
        Ok(())
    }
}

fn activity_present(name: &str, activity: &str) -> bool {
    name.match_indices(activity).any(|(pos, _)| {
        let bytes = name.as_bytes();
        let end = pos + activity.len();
        (pos == 0 || !bytes[pos - 1].is_ascii_alphanumeric())
            && (end == bytes.len() || !bytes[end].is_ascii_alphanumeric())
    })
}

// Git dates can lag a publish; the dated CDN key supplies the build-time bound.
// Even within that bound, only a manifest naming the requested event is usable.
pub async fn load(selection: Selection<'_>) -> Result<Distribution> {
    select(selection, true, false).await
}

/// 验证并缓存缺失清单，但不打开对象缓存或创建服务实例。
pub async fn check(selection: Selection<'_>, cache_only: bool) -> Result<serde_json::Value> {
    select(selection, false, cache_only)
        .await?
        .preparation_report()
}

#[derive(Debug)]
struct ArchiveIssue {
    status: &'static str,
    error: anyhow::Error,
}

impl std::fmt::Display for ArchiveIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:#}", self.error)
    }
}
impl std::error::Error for ArchiveIssue {}

fn not_found(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<std::io::Error>()
        .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

/// 桌面诊断：一份报告同时保留期次和可用性。只读完整清单及同版可寻址对象的存在/大小。
pub async fn cached_report(selection: Selection<'_>) -> Result<serde_json::Value> {
    use serde_json::json;
    let root = selection.root;
    let platform = selection.platform.as_str();
    let exact = selection.exact;
    let distribution = match select(selection, false, true).await {
        Ok(distribution) => distribution,
        Err(error) => {
            let status = error
                .downcast_ref::<ArchiveIssue>()
                .map_or("invalid", |e| e.status);
            return Ok(json!({
                "availability": {"status":status,"manifestVerified":false,"detail":format!("{error:#}"), "requestedVersion":exact}
            }));
        }
    };
    let release = distribution
        .releases
        .get(&distribution.active)
        .context("active historical release missing")?;
    let total = release.files.len();
    let mut missing = 0;
    let mut invalid = 0;
    let mut examples = Vec::new();
    let objects = root
        .join(platform)
        .join("CN")
        .join(&distribution.active)
        .join("objects");
    let safe = root.canonicalize().and_then(|base| {
        let expected = base
            .join(platform)
            .join("CN")
            .join(&distribution.active)
            .join("objects");
        objects.canonicalize().map(|actual| actual == expected)
    });
    match safe {
        Err(ref e) if e.kind() == std::io::ErrorKind::NotFound => missing = total,
        Ok(true) => {
            for (name, object) in &release.files {
                let issue = match objects.join(name).symlink_metadata() {
                    Ok(m) if m.file_type().is_file() && m.len() == object.bytes => continue,
                    Err(ref e) if e.kind() == std::io::ErrorKind::NotFound => {
                        missing += 1;
                        "missing"
                    }
                    _ => {
                        invalid += 1;
                        "invalid"
                    }
                };
                if examples.len() < 8 {
                    examples.push(json!({"object":name,"status":issue}));
                }
            }
        }
        _ => invalid = total,
    }
    let mut report = distribution.preparation_report()?;
    report["availability"] = json!({
        "status":if invalid > 0 {"invalidObjects"} else if missing > 0 {"partial"} else {"complete"},
        "manifestVerified":true,"objects":total,"sizeMatched":total - missing - invalid,
        "missingObjects":missing,"invalidObjects":invalid,"examples":examples,"check":"sizeOnly",
    });
    Ok(report)
}

async fn select(selection: Selection<'_>, serve: bool, cache_only: bool) -> Result<Distribution> {
    let platform_root = selection.root.join(selection.platform.as_str());
    let versions = entries(&selection, &platform_root).map_err(|error| {
        let status = if not_found(&error) {
            "missing"
        } else {
            "invalid"
        };
        ArchiveIssue { status, error }
    })?;
    let cdn = index::cdn_host(AssetRegion::Cn);
    let client = index::cdn_client()?;
    let mut mismatches = Vec::new();
    let mut malformed = false;
    for entry in versions {
        let dir = platform_root.join("CN").join(&entry.version);
        let path = dir.join("hot_update_list.json");
        let cached = index::read_small(&path).and_then(|raw| {
            entry.verify(&raw)?;
            Ok(raw)
        });
        let local = cached.is_ok();
        let raw = if cache_only {
            match cached {
                Ok(raw) => raw,
                Err(error) => {
                    if !not_found(&error) {
                        malformed = true;
                    }
                    mismatches.push(format!("{}: {error:#}", entry.version));
                    continue;
                }
            }
        } else if let Ok(raw) = cached {
            raw
        } else {
            let root = index::asset_url(
                cdn,
                selection.platform.as_str(),
                &entry.version,
                "hot_update_list.json",
            );
            let result = async {
                let mut response = client
                    .get(root)
                    .header(http::header::ACCEPT_ENCODING, "identity")
                    .timeout(Duration::from_secs(35))
                    .send()
                    .await?
                    .error_for_status()?;
                let mut raw = Vec::new();
                while let Some(chunk) = response.chunk().await? {
                    ensure!(
                        raw.len() as u64 + chunk.len() as u64 <= entry.bytes,
                        "manifest oversized"
                    );
                    raw.extend_from_slice(&chunk);
                }
                entry.verify(&raw)?;
                Ok::<_, anyhow::Error>(raw)
            }
            .await;
            match result {
                Ok(raw) => raw,
                Err(error) => {
                    mismatches.push(format!("{}: {error}", entry.version));
                    continue;
                }
            }
        };
        let manifest = index::Manifest::parse(&entry.version, raw)
            .with_context(|| format!("解析历史清单 {}", entry.version))?;
        ensure!(
            manifest.manifest_version() == Some(entry.manifest_version.as_str()),
            "{}: manifestVersion differs from the archive",
            entry.version
        );
        if !manifest.bundles().iter().any(|asset| {
            asset["name"]
                .as_str()
                .is_some_and(|name| activity_present(name, selection.activity))
        }) {
            mismatches.push(format!("{}: 清单中没有活动资源标识", entry.version));
            continue;
        }
        let raw = manifest.bytes().clone();
        let distribution = index::indexed_history(
            selection.platform,
            &entry.version,
            &entry.client,
            manifest,
            &dir,
            client,
            serve,
        )?;
        if !local {
            index::publish_manifest(&path, &raw).await?;
        }
        return Ok(distribution);
    }
    let error = anyhow::anyhow!(
        "{} / CN 没有可验证的 {} 历史资源清单（{}）。未回退其他版本；请补充本平台归档或明确指定已索引版本。",
        selection.platform.as_str(),
        selection.activity,
        if mismatches.is_empty() {
            "活动日期附近无匹配索引".into()
        } else {
            mismatches.join("; ")
        }
    );
    Err(ArchiveIssue {
        status: if malformed { "invalid" } else { "missing" },
        error,
    }
    .into())
}
