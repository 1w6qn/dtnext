use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use dtnext_data::manifest::{PackageManifest, PackageTable};
use sha2::{Digest, Sha256};

use super::validate_fbo;
use crate::{
    bundles::{collect_dat_files, dat_md5, load_hot_update, read_dat_entry, unityfs},
    hex,
    tables::{canonical_table, TABLE_NAMES},
    update,
};

/// CRYPTIC_A 掩码（= excel 管线 MASK_V2 / chatMask，32 字符）。
/// Key = mask[0..16]；IV = payload[0..16] XOR mask[16..32]。
const CRYPT_MASK: &[u8; 32] = b"UITpAi82pHAWwnzqHRMCwPonJLIB3WCl";

pub(crate) fn build(input: &Path, hot_update: &Path, output: &Path) -> Result<()> {
    let hot = load_hot_update(hot_update)?;
    let dats = collect_dat_files(input)?;
    if dats.is_empty() {
        bail!("no .dat files under {}", input.display());
    }
    let total = dats.len();
    let bundles: Vec<_> = dats.into_iter().filter_map(|dat| {
        let cid = *hot.get(&dat_md5(&dat)?)?;
        Some((dat, cid))
    }).collect();
    let skipped = total - bundles.len();
    build_from_bundles(&bundles, hot_update, output, skipped, read_dat_entry)
}

pub(crate) fn build_from_bundles(
    bundles: &[(PathBuf, u64)],
    hot_update: &Path,
    output: &Path,
    skipped_old: usize,
    mut read_bundle: impl FnMut(&Path) -> Result<Vec<u8>>,
) -> Result<()> {
    struct Best {
        cid: u64,
        dat: String,
        raw_name: String,
        script: Vec<u8>,
    }

    let mut best: std::collections::HashMap<&'static str, Best> = std::collections::HashMap::new();
    let mut scanned = 0usize;
    for (dat, cid) in bundles {
        let cid = *cid;
        let dat_name = dat
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let bundle_bytes = match read_bundle(dat) {
            Ok(b) => b,
            Err(err) => {
                dtnext_log::diagnostic!("{dat_name}: read error: {err:#}");
                continue;
            }
        };
        let assets = match unityfs::extract_text_assets(&bundle_bytes) {
            Ok(a) => a,
            Err(err) => {
                dtnext_log::diagnostic!("{dat_name}: parse error: {err:#}");
                continue;
            }
        };
        scanned += 1;
        for asset in assets {
            if let Some(table) = canonical_table(&asset.name) {
                let replace = match best.get(table) {
                    Some(prev) => prev.cid < cid,
                    None => true,
                };
                if replace {
                    best.insert(
                        table,
                        Best {
                            cid,
                            dat: dat_name.clone(),
                            raw_name: asset.name,
                            script: asset.script,
                        },
                    );
                }
            }
        }
    }

    if best.is_empty() {
        bail!("no table assets found; check --input and --hot-update");
    }

    let mut entries: Vec<(&'static str, Best)> = best.into_iter().collect();
    entries.sort_by_key(|(table, _)| *table);

    let mut written: Vec<PackageTable> = Vec::new();
    let mut hasher_all = Sha256::new();
    let mut pending: Vec<(String, String, Vec<u8>)> = Vec::new();
    for (table, best) in entries {
        if best.script.len() <= 128 {
            dtnext_log::diagnostic!("{table}: too short ({} B), skipped", best.script.len());
            continue;
        }
        let payload = &best.script[128..];
        let (decode, bytes) = if validate_fbo(payload).is_ok() {
            ("fbo", payload.to_vec())
        } else if let Ok(json) = aes_decrypt_json(payload) {
            ("aes-json", json)
        } else {
            dtnext_log::diagnostic!("{table}: unsupported payload ({} B)", payload.len());
            continue;
        };
        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        let payload_sha256 = hex::encode(&hasher.finalize());
        hasher_all.update(table.as_bytes());
        hasher_all.update(b":");
        hasher_all.update(decode.as_bytes());
        hasher_all.update(b":");
        hasher_all.update(payload_sha256.as_bytes());
        hasher_all.update(b"\n");
        let ext = if decode == "fbo" { "fbo" } else { "json" };
        let payload_bytes = bytes.len();
        pending.push((table.to_string(), ext.to_string(), bytes));
        written.push(PackageTable {
            name: table.to_string(),
            raw_name: Some(best.raw_name),
            source_dat: Some(best.dat),
            cid: Some(best.cid),
            decode: Some(decode.to_owned()),
            payload_bytes: Some(payload_bytes),
            payload_sha256: Some(payload_sha256),
            file: format!("tables/{table}.{ext}"),
            ..Default::default()
        });
    }

    let content_hash = hex::encode(&hasher_all.finalize());
    let pkg_dir = output.join("pkg").join(&content_hash);
    fs::create_dir_all(pkg_dir.join("tables"))?;
    for (table, ext, bytes) in &pending {
        fs::write(pkg_dir.join("tables").join(format!("{table}.{ext}")), bytes)?;
    }

    let manifest = PackageManifest {
        tool: Some("data-package".to_owned()),
        version: Some("0.1.0-m0".to_owned()),
        hot_update: Some(hot_update
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default()),
        content_hash: content_hash.clone(),
        expected_tables: Some(TABLE_NAMES.len()),
        table_count: Some(written.len()),
        tables: written,
        ..Default::default()
    };
    update::write_atomic(
        &pkg_dir.join("manifest.json"),
        &serde_json::to_vec_pretty(&manifest)?,
    )?;

    let missing: Vec<&str> = TABLE_NAMES
        .iter()
        .filter(|t| !manifest.tables.iter().any(|x| x.name == **t))
        .copied()
        .collect();
    dtnext_log::diagnostic!(
        "built: tables={}/{} bundles_scanned={} skipped_not_in_hot_update={} content_hash={}",
        manifest.tables.len(),
        TABLE_NAMES.len(),
        scanned,
        skipped_old,
        content_hash
    );
    if !missing.is_empty() {
        dtnext_log::diagnostic!("missing: {}", missing.join(", "));
    }
    Ok(())
}

/// AES-128-CBC 解密 AES 表载荷（payload 已去掉 128B 签名头）。
fn aes_decrypt_json(payload: &[u8]) -> Result<Vec<u8>> {
    use aes::Aes128;
    use cbc::cipher::block_padding::Pkcs7;
    use cbc::cipher::{BlockDecryptMut, KeyIvInit};
    use cbc::Decryptor;

    if payload.len() < 32 {
        bail!("aes payload too short: {}", payload.len());
    }
    let mut iv = [0u8; 16];
    for i in 0..16 {
        iv[i] = payload[i] ^ CRYPT_MASK[16 + i];
    }
    let key = &CRYPT_MASK[..16];
    let mut buf = payload[16..].to_vec();
    if buf.len() % 16 != 0 {
        bail!("aes ciphertext not block aligned: {}", buf.len());
    }
    let plain = Decryptor::<Aes128>::new_from_slices(key, &iv)
        .map_err(|e| anyhow::anyhow!("aes key/iv invalid: {e}"))?
        .decrypt_padded_mut::<Pkcs7>(&mut buf)
        .map_err(|e| anyhow::anyhow!("aes decrypt failed: {e}"))?;
    let bytes = plain.to_vec();
    dtnext_json::from_slice::<serde_json::Value>(&bytes)
        .context("aes plaintext is not valid json")?;
    Ok(bytes)
}
