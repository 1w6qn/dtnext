//! 跨玩家社交关系：按账号行原子落盘，发布成功前读者仍看见上一版关系。

use std::collections::BTreeSet;
use std::io;
use std::path::Path;
use std::sync::{Arc, RwLock};

use dtnext_rules::social::{SocialReject, SocialState};
use dtnext_store::AuxStore;

use super::{CommittedEdit, FriendEdit};

const PLAYER_PREFIX: &str = "social:player:";
const FLAG_PREFIX: &str = "social:friend-flag:";
const LAYOUT_ROW: &str = "social:layout";
const LAYOUT: &[u8] = b"1";

pub(super) struct Relations {
    store: AuxStore,
    inner: RwLock<Snapshot>,
    writer: Arc<tokio::sync::Mutex<()>>,
}

#[derive(Default)]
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

impl Relations {
    pub fn open(path: &Path) -> io::Result<Self> {
        let store = AuxStore::open(path, 8 * 1024 * 1024).map_err(io_error)?;
        let mut snapshot = Snapshot::default();
        let rows = store.aux_scan("social:").map_err(io_error)?;
        let mut has_layout = false;
        for (key, bytes) in rows {
            if key == LAYOUT_ROW && bytes == LAYOUT {
                has_layout = true;
            } else if let Some(uid) = key.strip_prefix(PLAYER_PREFIX) {
                let player = dtnext_json::from_slice(&bytes)
                    .map_err(|error| invalid(format!("parse social player {uid}: {error}")))?;
                snapshot.graph.players.insert(uid.to_owned(), player);
            } else if let Some(uid) = key.strip_prefix(FLAG_PREFIX) {
                snapshot.pending.insert(uid.to_owned());
            } else {
                return Err(invalid(format!("unsupported social row: {key}")));
            }
        }
        if !has_layout && (!snapshot.graph.players.is_empty() || !snapshot.pending.is_empty()) {
            return Err(invalid("social rows have no layout marker"));
        }
        tracing::info!(path = %path.display(), "social state store opened");
        Ok(Self {
            store,
            inner: RwLock::new(snapshot),
            writer: Arc::new(tokio::sync::Mutex::new(())),
        })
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
            let mut candidate = db.read(|graph| SocialState {
                players: std::iter::once(uid.as_str())
                    .chain(edit.peer_row())
                    .filter_map(|id| {
                        graph
                            .players
                            .get(id)
                            .map(|player| (id.to_owned(), player.clone()))
                    })
                    .collect(),
            });
            let mut committed = match edit.apply(&mut candidate, &uid, now, limits, request_limit) {
                Ok(outcome) => CommittedEdit {
                    outcome,
                    recipients: Vec::new(),
                },
                Err(reject) => return Ok(Err(reject)),
            };
            // writer 持有到发布结束，比较时仍可借用同一版关系。
            db.read(|graph| {
                candidate.players.retain(|id, player| {
                    let original = graph.players.get(id);
                    if original == Some(player) {
                        return false;
                    }
                    let old_inbox = original.map(|p| p.requests.as_slice()).unwrap_or_default();
                    if old_inbox != player.requests.as_slice() {
                        committed.recipients.push((id.clone(), player.requests.is_empty()));
                    }
                    true
                });
            });
            if candidate.players.is_empty() {
                return Ok(Ok(committed));
            }
            let mut rows = Vec::with_capacity(1 + candidate.players.len() + committed.recipients.len());
            rows.push((LAYOUT_ROW.to_owned(), LAYOUT.to_vec()));
            for (id, player) in &candidate.players {
                rows.push((format!("{PLAYER_PREFIX}{id}"), serde_json::to_vec(player).map_err(invalid)?));
            }
            for (id, _) in &committed.recipients {
                rows.push((format!("{FLAG_PREFIX}{id}"), Vec::new()));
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
