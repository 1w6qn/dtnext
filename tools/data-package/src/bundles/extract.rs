use std::fs;
use std::path::Path;

use anyhow::{bail, Result};
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::{collect_dat_files, kind_of, read_dat_entry, unityfs};
use crate::hex;

#[derive(Serialize)]
struct AssetMeta {
    name: String,
    len: usize,
    sha256: String,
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
            let mut hasher = Sha256::new();
            hasher.update(&asset.script);
            metas.push(AssetMeta {
                name: asset.name,
                len: asset.script.len(),
                sha256: hex::encode(&hasher.finalize()),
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
