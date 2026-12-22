mod extract {
    use std::fs;
    use std::path::Path;

    use anyhow::{bail, Result};
    use serde::Serialize;

    use super::{collect_dat_files, kind_of, read_dat_entry, unityfs};
    use crate::hex;

    #[derive(Serialize)]
    struct AssetMeta {
        name: String,
        len: usize,
        kind: &'static str,
        head_hex: String,
        file: String,
    }

    #[derive(Serialize)]
    struct BundleMeta {
        dat: String,
        entry: String,
        assets: Vec<AssetMeta>,
    }

    #[derive(Serialize)]
    struct ManifestMeta {
        tool: String,
        version: String,
        bundles: Vec<BundleMeta>,
    }

    pub(crate) fn extract(input: &Path, output: &Path, limit_bundles: Option<usize>) -> Result<()> {
        let dats = collect_dat_files(input)?;
        if dats.is_empty() {
            bail!("no .dat files under {}", input.display());
        }
        let take = limit_bundles.unwrap_or(dats.len());
        fs::create_dir_all(output.join("raw"))?;

        let mut bundles = Vec::new();
        let mut failures = 0usize;
        for dat in dats.iter().take(take) {
            let stem = dat
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "bundle".to_string());
            let bundle_bytes = match read_dat_entry(dat) {
                Ok(b) => b,
                Err(err) => {
                    failures += 1;
                    dtnext_log::diagnostic!("{}: read error: {err:#}", dat.display());
                    continue;
                }
            };
            let assets = match unityfs::extract_text_assets(&bundle_bytes) {
                Ok(a) => a,
                Err(err) => {
                    failures += 1;
                    dtnext_log::diagnostic!("{}: parse error: {err:#}", dat.display());
                    continue;
                }
            };
            let dir = output.join("raw").join(&stem);
            fs::create_dir_all(&dir)?;
            let mut metas = Vec::with_capacity(assets.len());
            for asset in assets {
                let safe = sanitize(&asset.name);
                let file = dir.join(format!("{safe}.bin"));
                fs::write(&file, &asset.script)?;
                metas.push(AssetMeta {
                    name: asset.name,
                    len: asset.script.len(),
                    kind: kind_of(&asset.script),
                    head_hex: hex::prefix(&asset.script, 16),
                    file: format!("raw/{stem}/{safe}.bin").replace('\\', "/"),
                });
            }
            bundles.push(BundleMeta {
                dat: dat.file_name().unwrap().to_string_lossy().to_string(),
                entry: stem,
                assets: metas,
            });
        }

        let manifest = ManifestMeta {
            tool: "data-package".to_string(),
            version: "0.1.0-m0".to_string(),
            bundles,
        };
        let manifest_path = output.join("manifest-partial.json");
        fs::write(&manifest_path, serde_json::to_vec_pretty(&manifest)?)?;

        let total_assets: usize = manifest.bundles.iter().map(|b| b.assets.len()).sum();
        println!(
            "extracted: bundles={} assets={} failures={} manifest={}",
            manifest.bundles.len(),
            total_assets,
            failures,
            manifest_path.display()
        );
        Ok(())
    }

    fn sanitize(name: &str) -> String {
        let mut out = String::with_capacity(name.len());
        for ch in name.chars() {
            match ch {
                '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => out.push('_'),
                c => out.push(c),
            }
        }
        if out.is_empty() {
            "unnamed".to_string()
        } else {
            out
        }
    }
}
mod inspect {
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
}
pub(crate) use dtnext_unityfs as unityfs;

pub(crate) use extract::extract;
pub(crate) use inspect::{list, scan};

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

pub(crate) fn collect_dat_files(path: &Path) -> Result<Vec<PathBuf>> {
    if path.is_file() {
        return Ok(vec![path.to_path_buf()]);
    }
    if !path.is_dir() {
        bail!("input path does not exist: {}", path.display());
    }
    let mut out = Vec::new();
    for entry in fs::read_dir(path).with_context(|| format!("read dir {}", path.display()))? {
        let entry = entry?;
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) == Some("dat") {
            out.push(p);
        }
    }
    out.sort();
    Ok(out)
}

pub(crate) fn read_dat_entry(path: &Path) -> Result<Vec<u8>> {
    let file = fs::File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut zip =
        zip::ZipArchive::new(file).with_context(|| format!("zip open {}", path.display()))?;
    if zip.len() == 0 {
        bail!("empty zip: {}", path.display());
    }
    let mut entry = zip.by_index(0)?;
    let mut buf = Vec::with_capacity(entry.size() as usize);
    entry.read_to_end(&mut buf)?;
    Ok(buf)
}

fn kind_of(script: &[u8]) -> &'static str {
    if script.len() > 132 {
        let off = u32::from_le_bytes(script[128..132].try_into().unwrap()) as usize;
        if (4..=4096).contains(&off) && 128 + off < script.len() {
            return "signed+fbo";
        }
        return "signed+other";
    }
    if script.first() == Some(&b'{') {
        return "json";
    }
    "short"
}

pub(crate) fn load_hot_update(path: &Path) -> Result<std::collections::HashMap<String, u64>> {
    let text = fs::read_to_string(path)
        .with_context(|| format!("read hot update list {}", path.display()))?;
    let json: serde_json::Value =
        dtnext_json::from_str(&text).context("parse hot update list json")?;
    let ab = json
        .get("abInfos")
        .and_then(|v| v.as_array())
        .ok_or_else(|| anyhow::anyhow!("hot update list has no abInfos"))?;
    let mut map = std::collections::HashMap::new();
    for item in ab {
        if let (Some(name), Some(cid)) = (item["name"].as_str(), item["cid"].as_u64()) {
            let stem = name.strip_prefix("anon/").unwrap_or(name);
            map.insert(stem.strip_suffix(".bin").unwrap_or(stem).to_owned(), cid);
        }
    }
    Ok(map)
}

pub(crate) fn dat_md5(dat: &Path) -> Option<String> {
    let stem = dat.file_stem()?.to_string_lossy();
    Some(stem.strip_prefix("anon_").unwrap_or(&stem).to_string())
}
