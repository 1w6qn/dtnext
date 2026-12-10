//! 跨玩家社交关系：按账号行原子落盘，发布成功前读者仍看见上一版关系。

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, RwLock};

use dtnext_rules::social::{PlayerSocial, SocialState};
use dtnext_store::AuxStore;

const LEGACY_ROW: &str = "social:state";
const PLAYER_PREFIX: &str = "social:player:";
const LAYOUT_ROW: &str = "social:layout";
const LAYOUT: &[u8] = b"1";

pub struct SocialStore {
    store: Arc<AuxStore>,
    inner: Arc<RwLock<SocialState>>,
    writer: Arc<tokio::sync::Mutex<()>>,
}

fn io_error(error: impl std::fmt::Display) -> std::io::Error {
    std::io::Error::other(error.to_string())
}

fn invalid(error: impl std::fmt::Display) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, error.to_string())
}

fn row_key(uid: &str) -> String {
    format!("{PLAYER_PREFIX}{uid}")
}

fn initialize(store: &AuxStore, state: &SocialState) -> std::io::Result<()> {
    let mut rows = Vec::with_capacity(state.players.len() + 1);
    for (uid, player) in &state.players {
        rows.push((row_key(uid), serde_json::to_vec(player).map_err(invalid)?));
    }
    rows.push((LAYOUT_ROW.to_owned(), LAYOUT.to_vec()));
    // 行、格式标记与旧整图的删除同事务，断电不会读到半次迁移。
    store
        .aux_apply_durable(&rows, &[LEGACY_ROW.to_owned()])
        .map_err(io_error)
}

impl SocialStore {
    pub fn open(path: impl AsRef<Path>) -> std::io::Result<Self> {
        let path = path.as_ref();
        let store = AuxStore::open(path, 8 * 1024 * 1024).map_err(io_error)?;
        let state = match store.aux_get(LAYOUT_ROW).map_err(io_error)? {
            Some(layout) => {
                if layout != LAYOUT {
                    return Err(invalid("unsupported social row layout"));
                }
                if store.aux_get(LEGACY_ROW).map_err(io_error)?.is_some() {
                    return Err(invalid("mixed social row layouts"));
                }
                let mut players = BTreeMap::new();
                for (key, bytes) in store.aux_scan(PLAYER_PREFIX).map_err(io_error)? {
                    let uid = key.strip_prefix(PLAYER_PREFIX).expect("scanned prefix");
                    let player: PlayerSocial = dtnext_json::from_slice(&bytes)
                        .map_err(|error| invalid(format!("parse social player {uid}: {error}")))?;
                    players.insert(uid.to_owned(), player);
                }
                SocialState { players }
            }
            None => {
                if !store.aux_scan_page(PLAYER_PREFIX, None, 1).map_err(io_error)?.is_empty() {
                    return Err(invalid("social player rows have no layout marker"));
                }
                match store.aux_get(LEGACY_ROW).map_err(io_error)? {
                    Some(bytes) => {
                        let state = dtnext_json::from_slice(&bytes).map_err(|error| {
                            invalid(format!("parse social state {}: {error}", path.display()))
                        })?;
                        initialize(&store, &state)?;
                        state
                    }
                    None => SocialState::default(),
                }
            }
        };
        tracing::info!(path = %path.display(), "social state store opened");
        Ok(Self {
            store: Arc::new(store),
            inner: Arc::new(RwLock::new(state)),
            writer: Arc::new(tokio::sync::Mutex::new(())),
        })
    }

    /// 仅启动期间使用；已有库行（包括空图）时不再导入。
    pub fn import_legacy(&self, legacy: impl AsRef<Path>) -> std::io::Result<bool> {
        if self.store.aux_get(LAYOUT_ROW).map_err(io_error)?.is_some() {
            return Ok(false);
        }
        let legacy = legacy.as_ref();
        let bytes = match std::fs::read(legacy) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        };
        let state = dtnext_json::from_slice(&bytes).map_err(|error| {
            invalid(format!(
                "parse legacy social state {}: {error}",
                legacy.display()
            ))
        })?;
        initialize(&self.store, &state)?;
        *self
            .inner
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = state;
        tracing::info!(path = %legacy.display(), "legacy social state imported");
        Ok(true)
    }

    pub fn read<R>(&self, f: impl FnOnce(&SocialState) -> R) -> R {
        let state = self
            .inner
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&state)
    }

    /// 闭包只能读写声明的账号；双向关系必须同时声明双方。
    /// 独立串行写入者保留校验与发布顺序，读锁不跨越编码或 fsync。
    pub async fn update<R: Send + 'static>(
        &self,
        player_ids: Vec<String>,
        f: impl FnOnce(&mut SocialState) -> R + Send + 'static,
    ) -> std::io::Result<R> {
        let writer = Arc::clone(&self.writer).lock_owned().await;
        let inner = Arc::clone(&self.inner);
        let store = Arc::clone(&self.store);
        tokio::task::spawn_blocking(move || {
            // 任务取消后也必须持有写入序列，直到本次落盘与发布结束。
            let _writer = writer;
            let ids: BTreeSet<String> = player_ids.into_iter().collect();
            let original = {
                let state = inner
                    .read()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                ids.iter()
                    .filter_map(|uid| {
                        state
                            .players
                            .get(uid)
                            .cloned()
                            .map(|player| (uid.clone(), player))
                    })
                    .collect::<BTreeMap<_, _>>()
            };
            let mut candidate = SocialState {
                players: original.clone(),
            };
            let output = f(&mut candidate);
            if candidate.players.keys().any(|uid| !ids.contains(uid)) {
                return Err(invalid("social mutation escaped declared players"));
            }
            let mut upserts = Vec::new();
            let mut removals = Vec::new();
            for uid in &ids {
                if original.get(uid) == candidate.players.get(uid) {
                    continue;
                }
                match candidate.players.get(uid) {
                    Some(player) => {
                        upserts.push((row_key(uid), serde_json::to_vec(player).map_err(invalid)?))
                    }
                    None => removals.push(row_key(uid)),
                }
            }
            if upserts.is_empty() && removals.is_empty() {
                return Ok(output);
            }
            upserts.push((LAYOUT_ROW.to_owned(), LAYOUT.to_vec()));
            store
                .aux_apply_durable(&upserts, &removals)
                .map_err(io_error)?;
            let mut state = inner
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            for uid in ids {
                match candidate.players.remove(&uid) {
                    Some(player) => {
                        state.players.insert(uid, player);
                    }
                    None => {
                        state.players.remove(&uid);
                    }
                }
            }
            Ok(output)
        })
        .await
        .map_err(io_error)?
    }
}
