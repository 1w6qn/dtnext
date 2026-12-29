//! Read-through cache, not a replacement for release verification. Trust a
//! cached digest only for an unchanged local file identity and change time.
//! FAT and other filesystems lacking these signals fall back to hashing.
use super::{
    read_file, resources, write_atomic, BTreeMap, File, Path, PathBuf, Read, Result,
};
use anyhow::ensure;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    stamp: String,
    digest: String,
}

#[derive(Clone)]
pub(super) struct Index {
    location: PathBuf,
    rows: BTreeMap<String, Entry>,
    hits: usize,
    checked: usize,
}

impl Index {
    pub(super) fn open(cache: &Path, game: &Path) -> Self {
        let key = resources::sha256(game.as_os_str().as_encoded_bytes());
        let location = cache.join(format!("installed-{key}.json"));
        let rows = read_file(&location, 8 * 1024 * 1024)
            .ok()
            .and_then(|bytes| dtnext_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            location,
            rows,
            hits: 0,
            checked: 0,
        }
    }

    pub(super) fn digest(&mut self, path: &Path, len: u64) -> Result<String> {
        let file = File::open(path)?;
        let original = stamp(&file);
        let key = resources::sha256(path.as_os_str().as_encoded_bytes());
        if let Some(id) = &original {
            if let Some(old) = self.rows.get(&key) {
                if &old.stamp == id
                    && old.digest.len() == 64
                    && old.digest.bytes().all(|b| b.is_ascii_hexdigit())
                {
                    self.hits += 1;
                    return Ok(old.digest.clone());
                }
            }
        }
        let mut reader = (&file).take(len + 1);
        let mut header = [0; 8];
        if let Err(error) = reader.read_exact(&mut header) {
            ensure!(
                error.kind() != std::io::ErrorKind::UnexpectedEof,
                "安装表包不完整"
            );
            return Err(error.into());
        }
        ensure!(&header == b"UnityFS\0", "安装表包不完整");
        let mut hash = Sha256::new();
        hash.update(header);
        let count = std::io::copy(&mut reader, &mut hash)?;
        ensure!(header.len() as u64 + count == len, "安装表包不完整");
        let digest = format!("{:x}", hash.finalize());
        if let Some(id) = original {
            ensure!(
                stamp(&file).as_ref() == Some(&id),
                "本机表包在读取期间发生变化"
            );
            self.rows.insert(
                key,
                Entry {
                    stamp: id,
                    digest: digest.clone(),
                },
            );
        }
        self.checked += 1;
        Ok(digest)
    }

    pub(super) fn commit(&self) -> Result<()> {
        if self.checked > 0 {
            let bytes = serde_json::to_vec(&self.rows)?;
            if bytes.len() <= 8 * 1024 * 1024 {
                write_atomic(&self.location, &bytes)?;
            }
        }
        eprintln!(
            "DTNEXT-PHASE 安装资源：复用 {} 份索引，重新校验 {} 个文件。",
            self.hits, self.checked
        );
        Ok(())
    }
}

#[cfg(windows)]
pub(in crate::update) fn stamp(file: &File) -> Option<String> {
    use std::{mem::size_of, os::windows::io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        FileBasicInfo, FileIdInfo, GetFileInformationByHandleEx, FILE_BASIC_INFO, FILE_ID_INFO,
    };
    let mut basic = FILE_BASIC_INFO::default();
    let mut id = FILE_ID_INFO::default();
    // Each initialized output buffer matches the requested information class.
    // Both reads refer to the open handle, not to a path that could be swapped.
    let valid = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileBasicInfo,
            std::ptr::from_mut(&mut basic).cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        ) != 0
            && GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileIdInfo,
                std::ptr::from_mut(&mut id).cast(),
                size_of::<FILE_ID_INFO>() as u32,
            ) != 0
    };
    if !valid || basic.ChangeTime <= 0 || id.FileId.Identifier == [0; 16] {
        return None;
    }
    Some(format!(
        "{}:{:x?}:{}:{}:{}",
        id.VolumeSerialNumber,
        id.FileId.Identifier,
        basic.ChangeTime,
        basic.LastWriteTime,
        file.metadata().ok()?.len()
    ))
}

#[cfg(unix)]
pub(in crate::update) fn stamp(file: &File) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let m = file.metadata().ok()?;
    Some(format!(
        "{}:{}:{}:{}:{}:{}:{}",
        m.dev(),
        m.ino(),
        m.len(),
        m.ctime(),
        m.ctime_nsec(),
        m.mtime(),
        m.mtime_nsec()
    ))
}

#[cfg(not(any(windows, unix)))]
pub(in crate::update) fn stamp(_: &File) -> Option<String> {
    None
}
