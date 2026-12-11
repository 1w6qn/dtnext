use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use anyhow::{ensure, Context, Result};

// Bound an explicitly configured directory before loading any rule projection.
const MAX_FILE_BYTES: u64 = 1 << 20;
const MAX_TOTAL_BYTES: usize = 8 << 20;

pub(super) type RuleData = BTreeMap<String, Vec<u8>>;

pub(super) fn load(dir: &Path) -> Result<RuleData> {
    let mut entries = RuleData::new();
    let mut total_bytes = 0;
    for item in fs::read_dir(dir).with_context(|| format!("open rule data directory {}", dir.display()))? {
        let item = item?;
        let path = item.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        ensure!(item.file_type()?.is_file(), "rule data must be a regular file: {}", path.display());
        let name = path.file_stem().and_then(|name| name.to_str()).filter(|name| {
            !name.is_empty()
                && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        }).with_context(|| format!("invalid rule data file name: {}", path.display()))?;
        let mut bytes = Vec::new();
        File::open(&path)?.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 <= MAX_FILE_BYTES, "rule data file exceeds size limit: {}", path.display());
        total_bytes += bytes.len();
        ensure!(total_bytes <= MAX_TOTAL_BYTES, "rule data directory exceeds size limit");
        let _: serde_json::Value = dtnext_json::from_slice(&bytes)
            .with_context(|| format!("parse rule data {}", path.display()))?;
        entries.insert(name.to_owned(), bytes);
    }
    Ok(entries)
}
