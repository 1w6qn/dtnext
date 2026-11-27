//! 有界、独立的客户端诊断存储。data 保留原始字符串，不解压、不执行、不进抓包。
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;

const GLOBAL_LIMIT: usize = 64;
const ACCOUNT_LIMIT: usize = 8;

pub(crate) struct Sink {
    root: PathBuf,
    writer: Arc<Semaphore>,
}

impl Sink {
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        let root = path.join("multiplay-client-logs");
        fs::create_dir_all(&root)?;
        let root = fs::canonicalize(root)?;
        Ok(Self {
            root,
            writer: Arc::new(Semaphore::new(1)),
        })
    }

    pub(crate) async fn save(
        &self,
        uid: &str,
        activity_id: String,
        scene_id: String,
        data: String,
    ) -> bool {
        // 独占一次磁盘操作，防止待处理的阻塞任务无界增长。
        let Ok(permit) = Arc::clone(&self.writer).try_acquire_owned() else {
            return false;
        };
        let uid = uid.to_owned();
        let root = self.root.clone();
        match tokio::task::spawn_blocking(move || {
            let _permit = permit;
            save_log(&root, &uid, &activity_id, &scene_id, &data)
        })
        .await
        {
            Ok(Ok(())) => true,
            Ok(Err(error)) => {
                tracing::warn!(kind = ?error.kind(), "multiplay client diagnostic storage failed");
                false
            }
            Err(_) => false,
        }
    }
}

fn record_name(name: &str, extension: &str) -> bool {
    name.strip_suffix(extension).is_some_and(|stem| {
        stem.len() == 81
            && stem.as_bytes()[16] == b'-'
            && stem.bytes().enumerate().all(|(index, byte)| {
                index == 16 || byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
            })
    })
}

fn save_log(root: &Path, uid: &str, activity: &str, scene: &str, data: &str) -> io::Result<()> {
    let account = format!("{:x}", Sha256::digest(uid));
    let prefix = &account[..16];
    let mut digest = Sha256::new();
    for value in [uid, activity, scene, data] {
        digest.update((value.len() as u64).to_be_bytes());
        digest.update(value.as_bytes());
    }
    let name = format!("{prefix}-{:x}.json", digest.finalize());
    let final_path = root.join(&name);
    match fs::symlink_metadata(&final_path) {
        Ok(metadata) if metadata.file_type().is_file() => return Ok(()),
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "invalid existing diagnostic path",
            ));
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }

    let mut entries = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !entry.file_type()?.is_file() {
            continue;
        }
        if record_name(&name, ".pending") {
            // 清理上次进程异常退出遗留的专用临时文件。
            fs::remove_file(entry.path())?;
        } else if record_name(&name, ".json") {
            let time = entry.metadata()?.modified().unwrap_or(UNIX_EPOCH);
            entries.push((time, name));
        }
    }
    entries.sort_unstable();
    let own_count = entries
        .iter()
        .filter(|(_, name)| name.starts_with(prefix))
        .count();
    let retire_own = own_count.saturating_add(1).saturating_sub(ACCOUNT_LIMIT);
    let retire_total = entries.len().saturating_add(1).saturating_sub(GLOBAL_LIMIT);
    let mut retire: Vec<_> = entries
        .iter()
        .filter(|(_, name)| name.starts_with(prefix))
        .take(retire_own)
        .map(|(_, name)| name)
        .collect();
    for (_, name) in &entries {
        if retire.len() >= retire_total {
            break;
        }
        if !retire.contains(&name) {
            retire.push(name);
        }
    }

    let pending = final_path.with_extension("pending");
    let result = (|| -> io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&pending)?;
        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        serde_json::to_writer(
            &mut file,
            &json!({
                "uid":uid,"activityId":activity,"sceneId":scene,"receivedAt":seconds,"data":data
            }),
        )?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        drop(file);
        for name in retire {
            fs::remove_file(root.join(name))?;
        }
        fs::rename(&pending, &final_path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(pending);
    }
    result
}
