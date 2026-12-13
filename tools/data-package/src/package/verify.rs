use std::fs;
use std::path::Path;

use anyhow::{bail, Result};
use dtnext_data::manifest::PackageManifest;
use sha2::{Digest, Sha256};

use super::validate_fbo;
use crate::hex;

pub(crate) fn verify(package: &Path) -> Result<()> {
    let manifest = PackageManifest::load(package)?;
    let expected = manifest.expected_tables.unwrap_or(0);
    let mut ok = 0usize;
    let mut bad = 0usize;
    let mut index_ok = 0usize;
    for table in &manifest.tables {
        let name = &table.name;
        let rel = &table.file;
        if rel.is_empty() {
            dtnext_log::diagnostic!("{name}: missing file field");
            bad += 1;
            continue;
        }
        let want_sha = table.payload_sha256.as_deref().unwrap_or("");
        let decode = table.encoding();
        let path = package.join(rel);
        let bytes = match fs::read(&path) {
            Ok(b) => b,
            Err(err) => {
                dtnext_log::diagnostic!("{name}: read {rel} failed: {err}");
                bad += 1;
                continue;
            }
        };
        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        let actual = hex::encode(&hasher.finalize());
        if actual != want_sha {
            dtnext_log::diagnostic!("{name}: sha256 mismatch");
            bad += 1;
            continue;
        }
        if decode == "fbo" {
            if let Err(err) = validate_fbo(&bytes) {
                dtnext_log::diagnostic!("{name}: fbo invalid: {err:#}");
                bad += 1;
                continue;
            }
        } else if dtnext_json::from_slice::<serde_json::Value>(&bytes).is_err() {
            dtnext_log::diagnostic!("{name}: aes-json invalid");
            bad += 1;
            continue;
        }
        drop(bytes);
        if let Some(indexes) = &table.indexes {
            let mut index_failed = false;
            for idx in indexes {
                let rel = &idx.file;
                let want_count = idx.count.unwrap_or(0);
                match fs::read(package.join(rel)) {
                    Ok(index_bytes) => match dtnext_data::index::validate_index(&index_bytes) {
                        Ok((count, _kind)) => {
                            if count != want_count {
                                dtnext_log::diagnostic!("{name}: index {rel} count {count} != {want_count}");
                                index_failed = true;
                            } else {
                                index_ok += 1;
                            }
                        }
                        Err(err) => {
                            dtnext_log::diagnostic!("{name}: index {rel} invalid: {err:#}");
                            index_failed = true;
                        }
                    },
                    Err(err) => {
                        dtnext_log::diagnostic!("{name}: index {rel} read failed: {err}");
                        index_failed = true;
                    }
                }
            }
            if index_failed {
                bad += 1;
                continue;
            }
        }
        ok += 1;
    }

    let missing = expected.saturating_sub(manifest.tables.len());
    let summary = format!(
        "verify: tables_ok={} tables_bad={} tables_present={} expected={} missing={} indexes_ok={}",
        ok,
        bad,
        manifest.tables.len(),
        expected,
        missing,
        index_ok
    );
    if bad > 0 {
        dtnext_log::error!("{summary}");
    } else if missing > 0 {
        dtnext_log::warn!("{summary}");
    } else {
        dtnext_log::info!("{summary}");
    }
    if bad > 0 {
        bail!("package verification failed: {bad} table(s) invalid");
    }
    Ok(())
}
