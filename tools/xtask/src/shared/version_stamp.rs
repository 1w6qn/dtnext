use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
};

use anyhow::Result;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub(crate) const STORE: &str = "run/native-gpui/tool-versions";

pub(crate) fn digest(path: &Path) -> Result<(u64, String)> {
    let mut hasher = Sha256::new();
    let size = io::copy(&mut File::open(path)?, &mut hasher)?;
    Ok((size, format!("{:x}", hasher.finalize())))
}

pub(crate) fn paths(repo: &Path, id: &str, path: &Path, sha256: &str) -> [PathBuf; 2] {
    let store = repo.join(STORE).join("stamps").join(id);
    let mut sidecar = path.as_os_str().to_owned();
    sidecar.push(".version.json");
    [store.join(format!("{sha256}.json")), sidecar.into()]
}

pub(crate) fn local(
    repo: &Path,
    id: &str,
    path: &Path,
    version: &str,
    commit: Option<&str>,
    dirty: bool,
) -> Result<(Value, [PathBuf; 2])> {
    let (size, sha256) = digest(path)?;
    let data = json!({
        "schema":1, "id":id, "sha256":sha256, "size":size, "version":version,
        "commit":commit, "dirty":dirty, "builtAt":chrono::Utc::now().to_rfc3339()
    });
    Ok((data, paths(repo, id, path, &sha256)))
}
