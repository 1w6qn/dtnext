//! 跨玩家社交关系：按账号行原子落盘，发布成功前读者仍看见上一版关系。

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::Path;
use std::sync::{Arc, RwLock};

use dtnext_rules::social::{PlayerSocial, SocialReject, SocialState};
use dtnext_store::AuxStore;

use super::{CommittedEdit, FriendEdit};

const LEGACY_ROW: &str = "social:state";
const PLAYER_PREFIX: &str = "social:player:";
const FLAG_PREFIX: &str = "social:friend-flag:";
const LAYOUT_ROW: &str = "social:layout";
const LAYOUT: &[u8] = b"1";

pub(super) struct Relations {
    store: AuxStore,
    inner: RwLock<Snapshot>,
    writer: Arc<tokio::sync::Mutex<()>>,
}

struct Snapshot {
    graph: SocialState,
    pending: BTreeSet<String>,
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

impl Relations {
    pub fn open(path: &Path) -> io::Result<Self> {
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
                if !store
                    .aux_scan_page(PLAYER_PREFIX, None, 1)
                    .map_err(io_error)?
                    .is_empty()
                {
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
        let pending = store
            .aux_scan(FLAG_PREFIX)
            .map_err(io_error)?
            .into_iter()
            .map(|(key, _)| key[FLAG_PREFIX.len()..].to_owned())
            .collect();
        tracing::info!(path = %path.display(), "social state store opened");
        Ok(Self {
            store,
            inner: RwLock::new(Snapshot {
                graph: state,
                pending,
            }),
            writer: Arc::new(tokio::sync::Mutex::new(())),
        })
    }

    /// 仅启动期间使用；已有库行（包括空图）时不再导入。
    pub fn import_legacy(&mut self, legacy: &Path) -> io::Result<bool> {
        if self.store.aux_get(LAYOUT_ROW).map_err(io_error)?.is_some() {
            return Ok(false);
        }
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
        self.inner
            .get_mut()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .graph = state;
        tracing::info!(path = %legacy.display(), "legacy social state imported");
        Ok(true)
    }

    pub fn read<R>(&self, f: impl FnOnce(&SocialState) -> R) -> R {
        let state = self
            .inner
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&state.graph)
    }

    pub fn pending_recipients(&self) -> Vec<String> {
        let state = self.inner.read().unwrap_or_else(|error| error.into_inner());
        state.pending.iter().cloned().collect()
    }

    /// 一次读取待投标记与当前收件箱；重试始终投递当前值。
    pub fn flag(&self, uid: &str) -> (bool, bool) {
        let state = self.inner.read().unwrap_or_else(|error| error.into_inner());
        (
            state
                .graph
                .players
                .get(uid)
                .is_some_and(|p| !p.requests.is_empty()),
            state.pending.contains(uid),
        )
    }

    async fn write<R: Send + 'static>(
        self: &Arc<Self>,
        f: impl FnOnce(&Self) -> io::Result<R> + Send + 'static,
    ) -> io::Result<R> {
        let writer = Arc::clone(&self.writer).lock_owned().await;
        let relations = Arc::clone(self);
        tokio::task::spawn_blocking(move || {
            // 任务取消后也必须持有写入序列，直到本次落盘与发布结束。
            let _writer = writer;
            f(&relations)
        })
        .await
        .map_err(io_error)?
    }

    pub async fn edit(
        self: &Arc<Self>,
        uid: String,
        edit: FriendEdit,
        now: i64,
        limits: Option<(usize, usize)>,
        request_limit: usize,
    ) -> io::Result<Result<CommittedEdit, SocialReject>> {
        self.write(move |db| {
            let original = db.read(|graph| {
                std::iter::once(uid.as_str())
                    .chain(edit.peer_row())
                    .filter_map(|id| {
                        graph
                            .players
                            .get(id)
                            .map(|player| (id.to_owned(), player.clone()))
                    })
                    .collect::<BTreeMap<_, _>>()
            });
            let mut candidate = SocialState {
                players: original.clone(),
            };
            let mut committed = match edit.apply(&mut candidate, &uid, now, limits, request_limit) {
                Ok(outcome) => CommittedEdit {
                    outcome,
                    recipients: Vec::new(),
                },
                Err(reject) => return Ok(Err(reject)),
            };
            candidate
                .players
                .retain(|id, player| original.get(id) != Some(player));
            if candidate.players.is_empty() {
                return Ok(Ok(committed));
            }
            let mut rows = vec![(LAYOUT_ROW.to_owned(), LAYOUT.to_vec())];
            for (id, player) in &candidate.players {
                rows.push((row_key(id), serde_json::to_vec(player).map_err(invalid)?));
                let old_inbox = original
                    .get(id)
                    .map(|p| p.requests.as_slice())
                    .unwrap_or_default();
                if old_inbox != player.requests.as_slice() {
                    rows.push((format!("{FLAG_PREFIX}{id}"), Vec::new()));
                    committed
                        .recipients
                        .push((id.clone(), player.requests.is_empty()));
                }
            }
            db.store.aux_apply_durable(&rows, &[]).map_err(io_error)?;
            let mut state = db.inner.write().unwrap_or_else(|error| error.into_inner());
            state.graph.players.extend(candidate.players);
            state
                .pending
                .extend(committed.recipients.iter().map(|(id, _)| id.clone()));
            Ok(Ok(committed))
        })
        .await
    }

    pub async fn acknowledge(self: &Arc<Self>, uid: String, delivered: bool) -> io::Result<()> {
        self.write(move |db| {
            // 分片等待期间可能收到另一条关系编辑；不同的目标值必须留给下一次投递。
            if db.flag(&uid) == (delivered, true) {
                db.store
                    .aux_remove_durable(&format!("{FLAG_PREFIX}{uid}"))
                    .map_err(io_error)?;
                db.inner
                    .write()
                    .unwrap_or_else(|error| error.into_inner())
                    .pending
                    .remove(&uid);
            }
            Ok(())
        })
        .await
    }
}
