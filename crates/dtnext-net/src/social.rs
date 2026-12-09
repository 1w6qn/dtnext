//! 社交关系存储（reactor 侧）：加载/落盘 `dtnext_rules::social` 的纯状态。
//!
//! 关系数据跨玩家，不属于任何单个玩家存档；这里用一把互斥锁包住整份状态，
//! 每次变更后写回**控制面 redb 库**的 aux 行 `social:state`（`Durability::Immediate`）——
//! 社交没有 WAL 重放兜底，必须显式 fsync。路径由配置 `social_path` 指定（缺省 `data/social.redb`）。

use std::path::Path;
use std::sync::{Arc, Mutex};

use dtnext_rules::social::SocialState;
use dtnext_store::AuxStore;

/// 控制面库里存放整份社交状态的 aux 行。
const SOCIAL_ROW: &str = "social:state";

pub struct SocialStore {
    store: Arc<AuxStore>,
    inner: Mutex<SocialState>,
}

impl SocialStore {
    /// 打开（或创建）社交状态库。库损坏属配置/磁盘问题，启动即失败而不是静默重置。
    pub fn open(path: impl AsRef<Path>) -> std::io::Result<Self> {
        let path = path.as_ref();
        let store = AuxStore::open(path, 8 * 1024 * 1024)
            .map_err(|err| std::io::Error::other(err.to_string()))?;
        let state = match store
            .aux_get(SOCIAL_ROW)
            .map_err(|err| std::io::Error::other(err.to_string()))?
        {
            Some(bytes) => dtnext_json::from_slice(&bytes).map_err(|err| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("parse social state {}: {err}", path.display()),
                )
            })?,
            None => SocialState::default(),
        };
        tracing::info!(path = %path.display(), "social state store opened");
        Ok(Self {
            store: Arc::new(store),
            inner: Mutex::new(state),
        })
    }

    /// 首次启动从旧 JSON 文件一次性导入（库里有状态则跳过）；返回是否导入。
    pub fn import_legacy(&self, legacy: impl AsRef<Path>) -> std::io::Result<bool> {
        let legacy = legacy.as_ref();
        if self
            .store
            .aux_get(SOCIAL_ROW)
            .map_err(|err| std::io::Error::other(err.to_string()))?
            .is_some()
        {
            return Ok(false);
        }
        let bytes = match std::fs::read(legacy) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(err) => return Err(err),
        };
        let state: SocialState = dtnext_json::from_slice(&bytes).map_err(|err| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("parse legacy social state {}: {err}", legacy.display()),
            )
        })?;
        let bytes = serde_json::to_vec(&state)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err.to_string()))?;
        self.store
            .aux_set_durable(SOCIAL_ROW, &bytes)
            .map_err(|err| std::io::Error::other(err.to_string()))?;
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = state;
        tracing::info!(path = %legacy.display(), "legacy social state imported");
        Ok(true)
    }

    /// 只读访问（不要在闭包里 await）。
    pub fn read<R>(&self, f: impl FnOnce(&SocialState) -> R) -> R {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&guard)
    }

    /// 在候选副本上执行变更，立即落库成功后才发布到内存；失败保留原状态。
    /// 闭包的业务返回值原样放在外层 IO 结果中，调用方仍须检查业务拒绝。
    pub fn update<R>(&self, f: impl FnOnce(&mut SocialState) -> R) -> std::io::Result<R> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut candidate = guard.clone();
        let out = f(&mut candidate);
        persist(&self.store, &candidate)?;
        *guard = candidate;
        Ok(out)
    }
}

fn persist(store: &AuxStore, state: &SocialState) -> std::io::Result<()> {
    let bytes = serde_json::to_vec(state)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err.to_string()))?;
    store
        .aux_set_durable(SOCIAL_ROW, &bytes)
        .map_err(|err| std::io::Error::other(err.to_string()))
}
