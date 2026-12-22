use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const PREFIX: &str = "rule-data/";
const MANIFEST: &str = "manifest.json";
const MAX_FILE_BYTES: u64 = 1 << 20;
const MAX_TOTAL_BYTES: usize = 8 << 20;
const MAX_FILES: usize = 256;

pub(super) type RuleData = BTreeMap<String, Vec<u8>>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Manifest {
    format_version: u32,
    content_hash: String,
    client_version: Option<String>,
    res_version: Option<String>,
    files: BTreeMap<String, String>,
}

#[derive(Serialize)]
pub struct Summary {
    pub names: Vec<String>,
    pub fingerprint: String,
}

pub struct Bundle {
    manifest: Manifest,
    descriptor: Vec<u8>,
    entries: RuleData,
}

fn valid_hash(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn valid_version(version: &str) -> bool {
    (1..=96).contains(&version.len())
        && version.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

pub(super) fn file_stem(file: &str) -> Option<&str> {
    file.strip_suffix(".json").filter(|name| {
        (1..=96).contains(&name.len())
            && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    })
}

pub(super) fn read_artifact(path: &Path) -> Result<Vec<u8>> {
    ensure!(fs::symlink_metadata(path)?.is_file(), "rule data must be a regular file: {}", path.display());
    let mut bytes = Vec::new();
    File::open(path)?.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= MAX_FILE_BYTES, "rule data file exceeds size limit: {}", path.display());
    Ok(bytes)
}

impl Bundle {
    pub fn open(dir: &Path) -> Result<Self> {
        let entries = fs::read_dir(dir)
            .with_context(|| format!("open rule data directory {}", dir.display()))?;
        Self::from_artifacts(entries.filter_map(|entry| {
            let file = match entry {
                Ok(file) => file,
                Err(error) => return Some(Err(error.into())),
            };
            let path = file.path();
            (path.extension().and_then(|ext| ext.to_str()) == Some("json")).then(|| {
                let name = file.file_name().into_string()
                    .map_err(|_| anyhow::anyhow!("invalid rule data file name: {}", path.display()))?;
                Ok((name, read_artifact(&path).with_context(|| format!("read {}", path.display()))?))
            })
        })).with_context(|| format!("validate rule data directory {}", dir.display()))
    }

    pub(super) fn from_artifacts(
        files: impl IntoIterator<Item = Result<(String, Vec<u8>)>>,
    ) -> Result<Self> {
        let mut artifacts = BTreeMap::new();
        let mut total = 0;
        for file in files {
            let (name, bytes) = file?;
            ensure!(file_stem(&name).is_some(), "invalid rule data file name: {name}");
            total += bytes.len();
            ensure!(total <= MAX_TOTAL_BYTES && artifacts.len() <= MAX_FILES,
                "rule data exceeds directory limits");
            ensure!(artifacts.insert(name, bytes).is_none(), "duplicate rule data file");
        }
        let descriptor = artifacts.remove(MANIFEST).context("rule data requires manifest.json")?;
        let manifest: Manifest = dtnext_json::from_slice(&descriptor).context("parse rule data manifest.json")?;
        ensure!(manifest.format_version == 1 && valid_hash(&manifest.content_hash),
            "invalid rule data manifest version or contentHash");
        ensure!(match (&manifest.client_version, &manifest.res_version) {
            (Some(client), Some(res)) => valid_version(client) && valid_version(res),
            (None, None) => true,
            _ => false,
        }, "rule data manifest must declare both clientVersion and resVersion or neither");
        ensure!(!manifest.files.is_empty() && manifest.files.len() <= MAX_FILES,
            "rule data manifest has no files or exceeds the file limit");
        ensure!(artifacts.keys().eq(manifest.files.keys()),
            "rule data directory files differ from manifest: expected {:?}, found {:?}",
            manifest.files.keys().collect::<Vec<_>>(), artifacts.keys().collect::<Vec<_>>());
        let mut entries = RuleData::new();
        for (file, bytes) in artifacts {
            let expected = &manifest.files[&file];
            ensure!(valid_hash(expected) && crate::resources::sha256(&bytes) == *expected,
                "rule data hash mismatch: {file}");
            let _: serde_json::Value = dtnext_json::from_slice(&bytes)
                .with_context(|| format!("parse rule data {file}"))?;
            entries.insert(file_stem(&file).context("invalid manifest file name")?.to_owned(), bytes);
        }
        Ok(Self { manifest, descriptor, entries })
    }

    pub fn check_release(
        &self,
        hash: &str,
        client: Option<&str>,
        res: Option<&str>,
    ) -> Result<()> {
        ensure!(self.manifest.content_hash == hash, "rule data contentHash does not match the selected content package");
        ensure!(client.is_some() && res.is_some()
            && self.manifest.client_version.as_deref() == client
            && self.manifest.res_version.as_deref() == res,
            "rule data clientVersion/resVersion do not match the selected release ({client:?}, {res:?})");
        Ok(())
    }

    pub(super) fn check_standalone(&self, hash: &str) -> Result<()> {
        ensure!(self.manifest.client_version.is_none(),
            "version-bound rule data must be used through a matching resource release");
        ensure!(self.manifest.content_hash == hash, "rule data contentHash does not match the selected content package");
        Ok(())
    }

    pub fn artifacts(&self) -> impl Iterator<Item = (String, &[u8])> {
        std::iter::once((MANIFEST.to_owned(), self.descriptor.as_slice()))
            .chain(self.entries.iter().map(|(name, bytes)| (format!("{name}.json"), bytes.as_slice())))
    }

    pub(super) fn into_entries(self) -> RuleData {
        self.entries
    }
}

pub(super) fn summary(entries: &RuleData) -> Option<Summary> {
    let (_, fingerprint) = revision(entries)?;
    Some(Summary { names: entries.keys().cloned().collect(), fingerprint })
}

pub(super) fn revision(entries: &RuleData) -> Option<(usize, String)> {
    if entries.is_empty() {
        return None;
    }
    let mut hash = Sha256::new();
    hash.update(b"DTNext loaded rule-data overlay v1\0");
    for (name, bytes) in entries {
        hash.update((name.len() as u64).to_be_bytes());
        hash.update(name.as_bytes());
        hash.update((bytes.len() as u64).to_be_bytes());
        hash.update(bytes);
    }
    Some((entries.len(), format!("{:x}", hash.finalize())))
}
