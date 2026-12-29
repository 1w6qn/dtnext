//! Share *bytes* between immutable releases. Keep every descriptor and every
//! original path: sharing an object never changes a replay's release id.
use super::{read_release_manifest, safe_relative, validate_release_id, Manifest};
use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

fn identical(file: &Path, expected: &str, length: u64) -> bool {
    let check = || -> Result<bool> {
        ensure!(file.symlink_metadata()?.is_file() && file.canonicalize()? == file);
        let mut source = fs::File::open(file)?;
        if source.metadata()?.len() != length {
            return Ok(false);
        }
        let mut hash = Sha256::new();
        io::copy(&mut source, &mut hash)?;
        Ok(format!("{:x}", hash.finalize()) == expected)
    };
    check().unwrap_or(false)
}

/// May only replace files inside a newly-created, unpublished candidate.
/// Caller still verifies the entire staged release after linking and before
/// committing it. Unsupported hard links (e.g. FAT) leave the private copy.
pub fn share_candidate_files(
    root: &Path,
    stage: &Path,
    manifest: &Manifest,
) -> Result<(usize, u64)> {
    let canonical = root.canonicalize()?;
    let releases = canonical.join("releases");
    let stage = stage.canonicalize()?;
    let name = stage
        .file_name()
        .and_then(|s| s.to_str())
        .context("资源暂存目录无效")?;
    ensure!(
        (stage.parent() == Some(&canonical) && name.starts_with(".staging-"))
            || (stage.parent() == Some(&releases) && name.starts_with(".desktop-import-")),
        "只能在本次尚未发布的暂存目录中合并资源"
    );

    let mut pool: BTreeMap<String, PathBuf> = BTreeMap::new();
    if releases.try_exists()? {
        ensure!(
            releases.canonicalize()? == releases,
            "资源库不能指向其他位置"
        );
        for peer in fs::read_dir(&releases)?.flatten() {
            let dir = peer.path();
            let id = peer.file_name();
            let Some(id) = id.to_str().filter(|id| validate_release_id(id).is_ok()) else {
                continue;
            };
            if !peer.file_type().is_ok_and(|t| t.is_dir())
                || !dir
                    .join("release.json")
                    .canonicalize()
                    .is_ok_and(|p| p == dir.join("release.json"))
            {
                continue;
            }
            if let Ok(previous) = read_release_manifest(&dir, id) {
                for (file, hash) in previous.files {
                    pool.entry(hash).or_insert_with(|| dir.join(file));
                }
            }
        }
    }

    let mut shared = 0;
    let mut saved = 0;
    for (relative, expected) in &manifest.files {
        let path = stage.join(safe_relative(relative)?);
        let meta = path.symlink_metadata()?;
        ensure!(
            meta.is_file() && path.canonicalize()? == path,
            "资源载荷不是本地普通文件：{relative}"
        );
        // 暂存副本即将被替换；无论链接是否成功，发布前都会校验最终留下的文件。
        if let Some(source) = pool
            .get(expected)
            .filter(|source| identical(source, expected, meta.len()))
        {
            // The temporary entry is on the same volume. A failed operation
            // cannot unlink the candidate's only copy or change the old release.
            let link = stage.join(format!(".reusing-{shared}-{expected}"));
            if fs::hard_link(source, &link).is_ok() {
                if let Err(e) = fs::rename(&link, &path) {
                    fs::remove_file(&link)?;
                    if !matches!(
                        e.kind(),
                        io::ErrorKind::PermissionDenied | io::ErrorKind::AlreadyExists
                    ) {
                        return Err(e.into());
                    }
                } else {
                    shared += 1;
                    saved += meta.len();
                }
            }
        }
        pool.insert(expected.clone(), path);
    }
    Ok((shared, saved))
}
