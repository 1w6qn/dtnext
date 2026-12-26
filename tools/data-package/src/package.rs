mod build {
    use std::collections::BTreeMap;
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
        let bundles: Vec<_> = dats
            .into_iter()
            .filter_map(|dat| {
                let cid = *hot.get(&dat_md5(&dat)?)?;
                Some((dat, cid))
            })
            .collect();
        let skipped = total - bundles.len();
        build_from_bundles(&bundles, hot_update, output, skipped, read_dat_entry).map(|_| ())
    }

    pub(crate) fn build_from_bundles(
        bundles: &[(PathBuf, u64)],
        hot_update: &Path,
        output: &Path,
        skipped_old: usize,
        mut read_bundle: impl FnMut(&Path) -> Result<Vec<u8>>,
    ) -> Result<usize> {
        struct Best {
            cid: u64,
            dat: String,
            raw_name: String,
            script: Vec<u8>,
        }

        let mut best = BTreeMap::<&'static str, Best>::new();
        let mut scanned = 0usize;
        for (dat, cid) in bundles {
            let cid = *cid;
            let dat_name = dat
                .file_name()
                .context("bundle has no file name")?
                .to_string_lossy();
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
                let Some(table) = canonical_table(&asset.name) else {
                    continue;
                };
                if best.get(table).is_some_and(|prev| prev.cid >= cid) {
                    continue;
                }
                best.insert(
                    table,
                    Best {
                        cid,
                        dat: dat_name.to_string(),
                        raw_name: asset.name,
                        script: asset.script,
                    },
                );
            }
        }

        let mut hasher_all = Sha256::new();
        let mut pending = Vec::with_capacity(best.len());
        for (table, mut best) in best {
            if best.script.len() <= 128 {
                dtnext_log::diagnostic!("{table}: too short ({} B), skipped", best.script.len());
                continue;
            }
            let payload = &mut best.script[128..];
            let (decode, ext, range) = if validate_fbo(payload).is_ok() {
                ("fbo", "fbo", 128..best.script.len())
            } else if let Ok(plain) = aes_decrypt_json(payload) {
                // JSON 明文位于签名头和 IV 之后，不包含末尾填充。
                let start = 128 + 16;
                ("aes-json", "json", start..start + plain.len())
            } else {
                dtnext_log::diagnostic!("{table}: unsupported payload ({} B)", payload.len());
                continue;
            };
            let payload_sha256 = hex::encode(&Sha256::digest(&best.script[range.clone()]));
            hasher_all.update(table.as_bytes());
            hasher_all.update(b":");
            hasher_all.update(decode.as_bytes());
            hasher_all.update(b":");
            hasher_all.update(payload_sha256.as_bytes());
            hasher_all.update(b"\n");
            let entry = PackageTable {
                name: table.to_string(),
                raw_name: Some(best.raw_name),
                source_dat: Some(best.dat),
                cid: Some(best.cid),
                decode: Some(decode.to_owned()),
                payload_bytes: Some(range.len()),
                payload_sha256: Some(payload_sha256),
                file: format!("tables/{table}.{ext}"),
                ..Default::default()
            };
            pending.push((entry, best.script, range));
        }
        if pending.is_empty() {
            bail!("no usable table assets found; check --input and --hot-update");
        }

        let content_hash = hex::encode(&hasher_all.finalize());
        let pkg_dir = output.join("pkg").join(&content_hash);
        fs::create_dir_all(pkg_dir.join("tables"))?;
        let mut written = Vec::with_capacity(pending.len());
        for (table, script, range) in pending {
            fs::write(pkg_dir.join(&table.file), &script[range])?;
            written.push(table);
        }

        let manifest = PackageManifest {
            tool: Some("data-package".to_owned()),
            version: Some("0.1.0-m0".to_owned()),
            hot_update: hot_update
                .file_name()
                .map(|s| s.to_string_lossy().into_owned()),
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
        Ok(scanned)
    }

    /// AES-128-CBC 解密 AES 表载荷（payload 已去掉 128B 签名头）。
    fn aes_decrypt_json(payload: &mut [u8]) -> Result<&[u8]> {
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
        let buf = &mut payload[16..];
        if buf.len() % 16 != 0 {
            bail!("aes ciphertext not block aligned: {}", buf.len());
        }
        let plain = Decryptor::<Aes128>::new_from_slices(key, &iv)
            .map_err(|e| anyhow::anyhow!("aes key/iv invalid: {e}"))?
            .decrypt_padded_mut::<Pkcs7>(buf)
            .map_err(|e| anyhow::anyhow!("aes decrypt failed: {e}"))?;
        dtnext_json::from_slice::<serde_json::Value>(plain)
            .context("aes plaintext is not valid json")?;
        Ok(plain)
    }
}
mod index;
mod verify;

pub(crate) use build::{build, build_from_bundles};
pub(crate) use index::{index_package, rebuild_indexes};
pub(crate) use verify::{VerifyOptions, verify, verify_with};

use anyhow::{Context, Result};

fn validate_fbo(bytes: &[u8]) -> Result<()> {
    dtnext_data::fbo::root_table(bytes).context("invalid FBO root or vtable")?;
    Ok(())
}
