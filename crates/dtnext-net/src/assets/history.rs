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
    manifest_version: Option<String>,
    bytes: u64,
    hash: String,
    timestamp: i64,
}

fn csv_rows(text: &str) -> impl Iterator<Item = Result<Vec<String>>> + '_ {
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
        Some((!quoted).then_some(columns).context("历史索引 CSV 存在未闭合的引号"))
    })
}

fn build_time(version: &str) -> Option<i64> {
    use dtnext_rules::calendar::{civil_from_days, days_from_civil};

    let (date, hash) = version.rsplit_once(['-', '_'])?;
    if !(6..=8).contains(&hash.len()) || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut parts = date.split('-');
    let mut fields = [0_i64; 6];
    for field in &mut fields {
        let pair = parts.next()?.as_bytes();
        let [tens @ b'0'..=b'9', units @ b'0'..=b'9'] = *pair else { return None };
        *field = i64::from((tens - b'0') * 10 + units - b'0');
    }
    let [yy, month, day, hour, minute, second] = fields;
    if parts.next().is_some() || hour >= 24 || minute >= 60 || second >= 60 {
        return None;
    }
    let year = 2000 + yy;
    let days = days_from_civil(year, month, day);
    // 转回公历以排除会被归一化到下个月的无效日期。
    (civil_from_days(days) == (year, month, day))
        .then_some(days * 86_400 + (hour - 8) * 3600 + minute * 60 + second)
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
    let header = rows.next().context("历史资源索引缺少表头")??;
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
        let values = values?;
        if values.len() == 1 && values[0].is_empty() {
            continue;
        }
        ensure!(values.len() == header.len(), "历史资源索引记录列数与表头不符");
        if values[region] != "CN" || values[platform] != selection.platform.as_str() {
            continue;
        }
        let key = values[version].as_str();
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
        // 归档索引也有 CDN 未找到清单的记录，没有可用的大小和摘要。
        let Ok(size) = values[bytes].parse::<u64>() else { continue };
        let client = values[clients].as_str();
        let hash = values[sha].as_str();
        let id = values[manifest].as_str();
        let manifest_version = (!id.is_empty()).then_some(id);
        if !(1..=index::MANIFEST_LIMIT).contains(&size)
            || manifest_version.is_some_and(|id| !index::valid_version(id))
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
            manifest_version: manifest_version.map(str::to_owned),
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
    async fn download(&self, client: &reqwest::Client, platform: &str) -> Result<Vec<u8>> {
        let url = index::asset_url(
            index::cdn_host(AssetRegion::Cn), platform, &self.version, "hot_update_list.json",
        );
        let mut response = client.get(url)
            .header(http::header::ACCEPT_ENCODING, "identity")
            .timeout(Duration::from_secs(35))
            .send().await?
            .error_for_status()?;
        let mut raw = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            ensure!(raw.len() as u64 + chunk.len() as u64 <= self.bytes, "manifest oversized");
            raw.extend_from_slice(&chunk);
        }
        self.verify(&raw)?;
        Ok(raw)
    }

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Serve,
    Prepare,
    Cached,
}

pub async fn load(selection: Selection<'_>) -> Result<Distribution> {
    select(selection, Mode::Serve).await
}

/// 验证并缓存缺失清单，但不打开对象缓存或创建服务实例。
pub async fn check(selection: Selection<'_>, cache_only: bool) -> Result<serde_json::Value> {
    let mode = if cache_only { Mode::Cached } else { Mode::Prepare };
    select(selection, mode).await?.preparation_report()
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
    let distribution = match select(selection, Mode::Cached).await {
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

async fn select(selection: Selection<'_>, mode: Mode) -> Result<Distribution> {
    let platform_root = selection.root.join(selection.platform.as_str());
    let versions = entries(&selection, &platform_root).map_err(|error| {
        let status = if not_found(&error) {
            "missing"
        } else {
            "invalid"
        };
        ArchiveIssue { status, error }
    })?;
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
        let result = match cached {
            Err(_) if mode != Mode::Cached => entry.download(&client, selection.platform.as_str()).await,
            cached => cached,
        };
        let raw = match result {
            Ok(raw) => raw,
            Err(error) => {
                malformed |= mode == Mode::Cached && !not_found(&error);
                mismatches.push(format!("{}: {error:#}", entry.version));
                continue;
            }
        };
        let manifest = index::Manifest::parse(&entry.version, raw)
            .with_context(|| format!("解析历史清单 {}", entry.version))?;
        ensure!(
            manifest.manifest_version()? == entry.manifest_version.as_deref(),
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
        let download = (!local).then(|| manifest.bytes().clone());
        let distribution = index::indexed_history(
            selection.platform,
            &entry.version,
            &entry.client,
            manifest,
            &dir,
            client,
            mode == Mode::Serve,
        )?;
        if let Some(raw) = download {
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
