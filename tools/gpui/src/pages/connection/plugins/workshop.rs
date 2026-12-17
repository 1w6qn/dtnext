//! Ship the same offline block editor in the desktop binary and source tree.
//! Opening a preview never installs a plugin or touches the game directory.
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
};

use anyhow::{Result, ensure};
use sha2::{Digest, Sha256};

use crate::backend;

macro_rules! asset {
    ($file:literal) => {
        (
            $file,
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../il2cpp/bridge/lua/plugins/local-skill-graph/editor/",
                $file
            )),
        )
    };
}

// Publish the entry last: an interrupted write never presents an incomplete UI.
const ASSETS: [(&str, &[u8]); 4] = [
    asset!("editor.css"),
    asset!("model.js"),
    asset!("editor.js"),
    asset!("index.html"),
];

fn intact(dir: &Path) -> bool {
    ASSETS.iter().all(|(name, bytes)| {
        let path = dir.join(name);
        fs::symlink_metadata(&path)
            .is_ok_and(|meta| meta.is_file() && meta.len() == bytes.len() as u64)
            && fs::read(&path).is_ok_and(|data| data == *bytes)
    })
}

pub(super) fn prepare(repo: &Path) -> Result<PathBuf> {
    let mut digest = Sha256::new();
    for (name, bytes) in ASSETS {
        digest.update(name);
        digest.update((bytes.len() as u64).to_le_bytes());
        digest.update(bytes);
    }
    let hash = format!("{:x}", digest.finalize());
    let parent = backend::subdirs(repo, &["run", "native-gpui", "skill-workshop"])?;
    // Never overwrite a player's edited copy. A second click after interruption
    // uses the next intact cache directory, not a half-written script.
    for index in 0..16 {
        let dir = parent.join(format!("{}-{index}", &hash[..20]));
        match fs::create_dir(&dir) {
            Ok(()) => {
                for (name, bytes) in ASSETS {
                    let mut file = File::create_new(dir.join(name))?;
                    file.write_all(bytes)?;
                }
                ensure!(intact(&dir), "工坊文件未完整写入。");
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                if !fs::symlink_metadata(&dir)?.is_dir()
                    || dir.canonicalize()? != dir
                    || !intact(&dir)
                {
                    continue;
                }
            }
            Err(err) => return Err(err.into()),
        }
        return Ok(dir.join("index.html"));
    }
    anyhow::bail!("本地工坊缓存与内置版本不一致，未覆盖现有文件。")
}
