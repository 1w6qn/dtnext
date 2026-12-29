use std::path::Path;

use anyhow::{bail, Result};

use super::{collect_dat_files, kind_of, load_hot_update, read_dat_entry, unityfs};
use crate::{hex, tables::canonical_table};

struct ScanRecord {
    table: &'static str,
    raw_name: String,
    len: usize,
    dat: String,
    cid: Option<u64>,
    head16: String,
    payload_head16: String,
}

pub(crate) fn scan(
    input: &Path,
    hot_update: Option<&Path>,
    limit_bundles: Option<usize>,
) -> Result<()> {
    let dats = collect_dat_files(input)?;
    if dats.is_empty() {
        bail!("no .dat files under {}", input.display());
    }
    let hot = match hot_update {
        Some(path) => Some(load_hot_update(path)?),
        None => None,
    };
    let take = limit_bundles.unwrap_or(dats.len());
    let mut records: Vec<ScanRecord> = Vec::new();
    let mut bundles_with_hits = 0usize;
    let mut bundles_ok = 0usize;
    let mut total_assets = 0usize;
    let mut failures = 0usize;

    for dat in dats.iter().take(take) {
        let dat_name = dat
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let bundle_bytes = match read_dat_entry(dat) {
            Ok(b) => b,
            Err(err) => {
                failures += 1;
                dtnext_log::diagnostic!("{dat_name}: read error: {err:#}");
                continue;
            }
        };
        let assets = match unityfs::extract_text_assets(&bundle_bytes) {
            Ok(a) => a,
            Err(err) => {
                failures += 1;
                dtnext_log::diagnostic!("{dat_name}: parse error: {err:#}");
                continue;
            }
        };
        bundles_ok += 1;
        let mut hits = 0usize;
        for asset in assets {
            total_assets += 1;
            if let Some(table) = canonical_table(&asset.name) {
                hits += 1;
                let payload_head16 = if asset.script.len() > 136 {
                    hex::prefix(&asset.script[128..], 16)
                } else {
                    String::new()
                };
                let md5 = dat.file_stem().map(|s| s.to_string_lossy().to_string());
                let cid = hot.as_ref().and_then(|m| {
                    md5.as_deref()
                        .and_then(|s| s.strip_prefix("anon_"))
                        .and_then(|md5| m.get(md5).copied())
                });
                records.push(ScanRecord {
                    table,
                    raw_name: asset.name.clone(),
                    len: asset.script.len(),
                    dat: dat_name.clone(),
                    cid,
                    head16: hex::prefix(&asset.script, 16),
                    payload_head16,
                });
            }
        }
        if hits > 0 {
            bundles_with_hits += 1;
        }
    }

    records.sort_by(|a, b| {
        a.table
            .cmp(b.table)
            .then(a.cid.cmp(&b.cid))
            .then(a.len.cmp(&b.len))
    });
    for record in &records {
        println!(
            "{:<26} raw={:<34} len={:>9} cid={:<6} dat={} head={} payload={}",
            record.table,
            record.raw_name,
            record.len,
            record
                .cid
                .map(|c| c.to_string())
                .unwrap_or_else(|| "-".into()),
            record.dat,
            record.head16,
            record.payload_head16
        );
    }
    println!(
        "summary: bundles_scanned={} bundles_ok={} bundles_with_table={} assets={} table_hits={} failures={}",
        dats.len().min(take),
        bundles_ok,
        bundles_with_hits,
        total_assets,
        records.len(),
        failures
    );
    Ok(())
}

pub(crate) fn list(input: &Path, limit_bundles: usize) -> Result<()> {
    let dats = collect_dat_files(input)?;
    if dats.is_empty() {
        bail!("no .dat files under {}", input.display());
    }
    let mut total_assets = 0usize;
    let mut failures = 0usize;
    for dat in dats.iter().take(limit_bundles) {
        match read_dat_entry(dat).and_then(|b| unityfs::extract_text_assets(&b)) {
            Ok(assets) => {
                total_assets += assets.len();
                println!(
                    "{}: {} textasset(s)",
                    dat.file_name().unwrap().to_string_lossy(),
                    assets.len()
                );
                for a in &assets {
                    println!(
                        "  - {:<40} {:>9} B  {}  head={}",
                        a.name,
                        a.script.len(),
                        kind_of(&a.script),
                        hex::prefix(&a.script, 8)
                    );
                }
            }
            Err(err) => {
                failures += 1;
                println!(
                    "{}: ERROR {err:#}",
                    dat.file_name().unwrap().to_string_lossy()
                );
            }
        }
    }
    println!(
        "summary: bundles={} assets={} failures={}",
        dats.len().min(limit_bundles),
        total_assets,
        failures
    );
    Ok(())
}
