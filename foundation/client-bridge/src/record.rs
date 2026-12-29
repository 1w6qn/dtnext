use super::{files::clean_path, plain_metadata, source_metadata, Outcome};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

const STATE_LIMIT: u64 = 64 * 1024;

pub(super) struct Record {
    fields: Map<String, Value>,
    pub sha256: String,
}

impl Record {
    pub fn read(path: &Path) -> Result<Self> {
        let meta = plain_metadata(path, false)?;
        ensure!(meta.len() <= STATE_LIMIT, "安装记录超过 64 KiB");
        let mut data = Vec::new();
        File::open(path)?
            .take(STATE_LIMIT + 1)
            .read_to_end(&mut data)?;
        ensure!(data.len() as u64 <= STATE_LIMIT, "安装记录超过 64 KiB");
        let bytes = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&data);
        let Value::Object(fields) = serde_json::from_slice(bytes).context("安装记录无法读取")?
        else {
            anyhow::bail!("安装记录必须是对象");
        };
        Ok(Self {
            fields,
            sha256: format!("{:x}", Sha256::digest(&data)),
        })
    }

    pub fn game_dir(&self) -> Option<&Path> {
        self.fields
            .get("gameDir")
            .and_then(Value::as_str)
            .map(Path::new)
    }

    pub fn proxy_sha(&self) -> Result<String> {
        self.hash("proxySha256")
    }

    pub fn original_sha(&self) -> Result<String> {
        self.hash("originalSha256")
    }

    pub fn bridge_sha(&self) -> Result<String> {
        self.hash("bridgeSha256")
    }

    fn hash(&self, key: &str) -> Result<String> {
        let value = self
            .fields
            .get(key)
            .and_then(Value::as_str)
            .with_context(|| format!("安装记录缺少 {key}"))?;
        ensure!(
            value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit()),
            "安装记录中的 {key} 不是完整 SHA-256"
        );
        Ok(value.to_ascii_lowercase())
    }
}

#[derive(PartialEq)]
pub(super) struct Hashes {
    pub proxy: String,
    pub original: String,
    pub bridge: String,
}

pub(super) enum Action {
    Install,
    Update,
}

pub(super) struct Registration<'a> {
    game: &'a Path,
    path: &'a Path,
    fields: Map<String, Value>,
    pub previous: Option<Hashes>,
}

impl<'a> Registration<'a> {
    pub fn open(game: &'a Path, path: &'a Path) -> Result<Self> {
        let (fields, previous) = if path.try_exists()? {
            let record = Record::read(path)?;
            let registered = record.game_dir().context("安装记录缺少 gameDir")?;
            let hashes = Hashes {
                proxy: record.proxy_sha()?,
                original: record.original_sha()?,
                bridge: record.bridge_sha()?,
            };
            ensure!(
                registered.canonicalize().ok() == game.canonicalize().ok(),
                "客户端目录与安装记录不一致"
            );
            (record.fields, Some(hashes))
        } else {
            (Map::new(), None)
        };
        Ok(Self {
            game,
            path,
            fields,
            previous,
        })
    }

    pub fn commit(
        mut self,
        action: Action,
        hashes: Hashes,
        files_changed: bool,
        backup: Option<String>,
        facts: Facts,
    ) -> Result<Outcome> {
        let now = now_rfc3339();
        let installed_at = self
            .fields
            .get("installedAt")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| now.clone());
        let game_dir = clean_path(self.game);
        let facts = [
            ("clientVersion", json!(facts.client_version)),
            (
                "safeObservationCapability",
                json!(facts.safe_observation_capability),
            ),
        ];
        let changed = files_changed
            || self.previous.as_ref() != Some(&hashes)
            || facts
                .iter()
                .any(|(key, value)| self.fields.get(*key) != Some(value));

        if changed {
            let fields = &mut self.fields;
            if matches!(action, Action::Install) {
                fields.insert("gameDir".into(), json!(game_dir));
                fields.insert(
                    "exe".into(),
                    json!(clean_path(&self.game.join("Arknights.exe"))),
                );
                fields.insert("installedAt".into(), json!(installed_at));
                fields.insert("proxySha256".into(), json!(hashes.proxy));
                fields.insert("originalSha256".into(), json!(hashes.original));
            }
            fields.insert("bridgeSha256".into(), json!(hashes.bridge));
            fields.insert("updatedAt".into(), json!(now));
            for (key, value) in facts {
                fields.insert(key.into(), value);
            }
            if let Some(path) = &backup {
                fields.insert("previousBridge".into(), json!(path));
            }
            persist_temp(self.path, &serde_json::to_vec_pretty(fields)?)?;
        }
        Ok(Outcome {
            action: match action {
                Action::Install => "install",
                Action::Update => "update",
            },
            game_dir,
            state_path: clean_path(self.path),
            proxy_sha256: hashes.proxy,
            original_sha256: hashes.original,
            bridge_sha256: hashes.bridge,
            changed,
            backup,
            installed_at,
            updated_at: now,
        })
    }
}

fn persist_temp(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("目标缺少上级目录")?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|e| e.error)?;
    Ok(())
}

pub(super) struct Facts {
    client_version: Option<String>,
    safe_observation_capability: Option<u64>,
}

pub(super) fn inspect_facts(game: &Path, bridge: &Path) -> Facts {
    Facts {
        client_version: client_version(game).ok(),
        safe_observation_capability: observation_capability(bridge).ok(),
    }
}

fn client_version(game: &Path) -> Result<String> {
    let file = game.join("Arknights_Data/globalgamemanagers");
    let meta = plain_metadata(&file, false)?;
    ensure!(meta.len() <= 16 << 20, "client version metadata too large");
    let bytes = fs::read(file)?;
    let prefix = b"\x01\x00\x01\x01\x01\x00\x00\x00";
    let mut versions = std::collections::BTreeSet::new();
    for (offset, window) in bytes.windows(prefix.len()).enumerate() {
        if window != prefix {
            continue;
        }
        let at = offset + prefix.len();
        let Some(header) = bytes.get(at..at + 4) else {
            continue;
        };
        let n = usize::from(header[0]);
        if !(5..=16).contains(&n) || header[1..] != [0, 0, 0] {
            continue;
        }
        let Some(value) = bytes.get(at + 4..at + 4 + n) else {
            continue;
        };
        let Ok(value) = std::str::from_utf8(value) else {
            continue;
        };
        let parts: Vec<_> = value.split('.').collect();
        if parts.len() != 3
            || parts.iter().zip([3, 3, 5]).any(|(part, max)| {
                part.is_empty() || part.len() > max || !part.bytes().all(|b| b.is_ascii_digit())
            })
        {
            continue;
        }
        let mut end = at + 4 + n;
        while bytes.get(end) == Some(&0) {
            end += 1;
        }
        if bytes.get(end..end + 4) == Some(&[1, 0, 0, 0]) {
            versions.insert(value.to_owned());
        }
    }
    let version = versions.pop_first().context("client version is missing")?;
    ensure!(
        versions.is_empty(),
        "client version is not uniquely verified"
    );
    Ok(version)
}

fn observation_capability(bridge: &Path) -> Result<u64> {
    let path = std::path::absolute(bridge)?;
    source_metadata(&path)?;
    let bytes = fs::read(path)?;
    let marker = b"DTNEXT_SAFE_OBSERVATION_V1";
    ensure!(
        bytes.windows(marker.len()).any(|row| row == marker),
        "bridge has no safe observation capability marker"
    );
    Ok(1)
}

fn now_rfc3339() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0) as i64;
    let days = seconds.div_euclid(86_400);
    let secs = seconds.rem_euclid(86_400);
    // Howard Hinnant civil_from_days
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + i64::from(m <= 2);
    let (h, min, s) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    format!("{y:04}-{m:02}-{d:02}T{h:02}:{min:02}:{s:02}Z")
}
