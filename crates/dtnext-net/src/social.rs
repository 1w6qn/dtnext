//! 社交关系存储（reactor 侧）：加载/落盘 `dtnext-social` 的纯状态。
//!
//! 关系数据跨玩家，不属于任何单个玩家存档；这里用一把互斥锁包住整份状态，
//! 每次变更后原子写回（同目录 tmp + rename），崩溃时最多丢最后一次成功写入之后的变更。
//! 路径由配置 `social_path` 指定（缺省 `data/social.json`）。

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use dtnext_social::SocialState;

pub struct SocialStore {
    path: PathBuf,
    inner: Mutex<SocialState>,
}

impl SocialStore {
    /// 打开（或创建）社交状态文件。文件损坏属配置/磁盘问题，启动即失败而不是静默重置。
    pub fn open(path: impl AsRef<Path>) -> std::io::Result<Self> {
        let path = path.as_ref().to_path_buf();
        let state = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|err| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("parse social state {}: {err}", path.display()),
                )
            })?,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => SocialState::default(),
            Err(err) => return Err(err),
        };
        Ok(Self {
            path,
            inner: Mutex::new(state),
        })
    }

    /// 只读访问（不要在闭包里 await）。
    pub fn read<R>(&self, f: impl FnOnce(&SocialState) -> R) -> R {
        let guard = self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&guard)
    }

    /// 读写访问：闭包返回后立刻落盘（失败只记日志，内存变更保留）。
    pub fn update<R>(&self, f: impl FnOnce(&mut SocialState) -> R) -> R {
        let mut guard = self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let out = f(&mut guard);
        if let Err(err) = persist(&self.path, &guard) {
            tracing::warn!(path = %self.path.display(), error = %err, "persist social state failed");
        }
        out
    }
}

fn persist(path: &Path, state: &SocialState) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let bytes = serde_json::to_vec_pretty(state)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err.to_string()))?;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, &bytes)?;
    std::fs::rename(&tmp, path)
}
