//! 好友编辑与红点投递。关系库记录收件箱和待投递账号，玩家分片持有红点。

mod store;

use std::hash::{BuildHasher, RandomState};
use std::{io, path::Path, sync::Arc};

use bytes::Bytes;
use dtnext_rules::social::{SocialState, MAX_STAR_FRIENDS};
use dtnext_shard::player_ops::social::{FriendRequestFlag, SocialFriendAccess, SocialFriendLimit};
use dtnext_shard::player_ops::sync::{AccountSync, SyncIfReady};
use dtnext_shard::{PlayerOperation, ShardDispatchError, ShardError, ShardResult, ShardRouter};
use tokio::sync::Mutex;

pub use dtnext_rules::social::SocialReject;

pub enum FriendEdit {
    Send(String),
    Accept(String),
    Reject(String),
    Delete(String),
    Alias { target: String, alias: String },
    Stars(Vec<String>),
}

impl FriendEdit {
    fn target(&self) -> Option<&str> {
        match self {
            Self::Send(id)
            | Self::Accept(id)
            | Self::Reject(id)
            | Self::Delete(id)
            | Self::Alias { target: id, .. } => Some(id),
            Self::Stars(_) => None,
        }
    }

    fn peer_row(&self) -> Option<&str> {
        match self {
            Self::Send(id) | Self::Accept(id) | Self::Delete(id) => Some(id),
            Self::Reject(_) | Self::Alias { .. } | Self::Stars(_) => None,
        }
    }

    fn apply(
        self,
        graph: &mut SocialState,
        uid: &str,
        now: i64,
        limits: Option<(usize, usize)>,
        request_limit: usize,
    ) -> Result<EditOutcome, SocialReject> {
        let mut outcome = EditOutcome::default();
        match self {
            Self::Send(target) => graph.send_request(uid, &target, now, request_limit)?,
            Self::Accept(target) => {
                graph.process_request(uid, &target, 1, now, limits)?;
            }
            Self::Reject(target) => {
                graph.process_request(uid, &target, 0, now, None)?;
            }
            Self::Delete(target) => {
                graph.delete_friend(uid, &target);
            }
            Self::Alias { target, alias } => {
                if !graph.set_alias(uid, &target, &alias) {
                    return Err(SocialReject::NotFriends);
                }
            }
            Self::Stars(ids) => outcome.stars = graph.set_star(uid, &ids, MAX_STAR_FRIENDS),
        }
        Ok(outcome)
    }
}

#[derive(Debug)]
pub enum EditError {
    Rejected(SocialReject),
    Shard(ShardError),
    Unavailable,
}

#[derive(Default)]
pub struct EditOutcome {
    /// 只在处理本人最后一条申请并取得分片回执时有值。
    pub delta: Option<Bytes>,
    pub stars: Vec<String>,
}

struct CommittedEdit {
    outcome: EditOutcome,
    recipients: Vec<(String, bool)>,
}

#[derive(Clone)]
pub struct SocialStore {
    relations: Arc<store::Relations>,
    router: Arc<ShardRouter>,
    request_limit: usize,
    delivery_hash: RandomState,
    delivery_locks: Arc<[Mutex<()>]>,
}

impl SocialStore {
    pub fn open(path: impl AsRef<Path>, router: Arc<ShardRouter>, request_limit: usize) -> io::Result<Self> {
        // 按接收者分散等待，避免一个慢请求阻塞整个玩家分片的红点投递。
        let delivery_locks = (0..1024).map(|_| Mutex::new(())).collect();
        Ok(Self {
            relations: Arc::new(store::Relations::open(path.as_ref())?),
            router,
            request_limit,
            delivery_hash: RandomState::new(),
            delivery_locks,
        })
    }

    pub fn import_legacy(&mut self, path: impl AsRef<Path>) -> io::Result<bool> {
        Arc::get_mut(&mut self.relations)
            .ok_or_else(|| io::Error::other("social store already shared"))?
            .import_legacy(path.as_ref())
    }

    pub fn request_limit(&self) -> usize {
        self.request_limit
    }

    pub fn read<R>(&self, f: impl FnOnce(&SocialState) -> R) -> R {
        self.relations.read(f)
    }

    pub async fn edit(
        &self,
        uid: &str,
        edit: FriendEdit,
        now: i64,
        take_delta: bool,
    ) -> Result<EditOutcome, EditError> {
        if edit.target() == Some("") {
            return Err(EditError::Rejected(SocialReject::MissingTarget));
        }
        let limits = match &edit {
            FriendEdit::Send(target) => {
                if uid == target {
                    return Err(EditError::Rejected(SocialReject::SelfRequest));
                }
                let accepts = self
                    .player_query(target, now, SocialFriendAccess {})
                    .await?;
                if !accepts {
                    return Err(EditError::Rejected(SocialReject::Private));
                }
                None
            }
            FriendEdit::Accept(target) if uid != target => Some(tokio::try_join!(
                self.friend_limit(uid, now),
                self.friend_limit(target, now)
            )?),
            _ => None,
        };
        let committed = self
            .relations
            .edit(uid.to_owned(), edit, now, limits, self.request_limit)
            .await
            .map_err(|error| {
                tracing::error!(uid, %error, "persist friend edit failed");
                EditError::Unavailable
            })?
            .map_err(EditError::Rejected)?;
        let mut outcome = committed.outcome;
        for (recipient, cleared) in committed.recipients {
            let mode = if take_delta && uid == recipient && cleared {
                Delivery::ActorDelta
            } else {
                Delivery::Pending
            };
            match self.deliver(&recipient, now, mode).await {
                Ok(Some(delta)) => outcome.delta = Some(delta),
                Ok(None) => {}
                Err(error) => tracing::warn!(%recipient, ?error, "friend flag delivery deferred"),
            }
        }
        Ok(outcome)
    }

    async fn player_query<T>(
        &self,
        uid: &str,
        now: i64,
        operation: impl PlayerOperation<Output = Option<T>>,
    ) -> Result<T, EditError> {
        self.router
            .handle_for(uid)
            .execute(uid, now, operation)
            .await
            .map_err(|_| EditError::Unavailable)?
            .map_err(EditError::Shard)?
            .ok_or(EditError::Rejected(SocialReject::PlayerNotFound))
    }

    async fn friend_limit(&self, uid: &str, now: i64) -> Result<usize, EditError> {
        self.player_query(uid, now, SocialFriendLimit {}).await
    }

    fn delivery_lock(&self, uid: &str) -> &Mutex<()> {
        &self.delivery_locks[self.delivery_hash.hash_one(uid) as usize % self.delivery_locks.len()]
    }

    /// 保持接收者投递顺序，仅在无需红点写入和跨玩家投递时合并账号同步。
    pub async fn try_sync(
        &self,
        uid: &str,
        now: i64,
        sync: AccountSync,
    ) -> Result<Option<ShardResult>, ShardDispatchError> {
        let delivery = self.delivery_lock(uid).lock().await;
        let (flag, pending) = self.relations.flag(uid);
        if pending {
            return Ok(None);
        }
        let result = self.router.handle_for(uid)
            .execute(uid, now, SyncIfReady { flag, sync })
            .await?;
        drop(delivery);
        match result {
            Ok(None) => Ok(None),
            Ok(Some(response)) => response.await.map(Some).map_err(|_| ShardDispatchError::ReplyLost),
            Err(error) => Ok(Some(Err(error))),
        }
    }

    /// 全量同步也校正已有存档中的红点，保留该账号尚未领取的 delta。
    pub async fn reconcile(&self, uid: &str, now: i64) -> Result<(), EditError> {
        self.deliver(uid, now, Delivery::Reconcile)
            .await
            .map(|_| ())
    }

    pub async fn retry_pending(&self, now: i64) {
        for uid in self.relations.pending_recipients() {
            if let Err(error) = self.deliver(&uid, now, Delivery::Pending).await {
                tracing::warn!(%uid, ?error, "friend flag delivery deferred");
            }
        }
    }

    async fn deliver(
        &self,
        uid: &str,
        now: i64,
        mode: Delivery,
    ) -> Result<Option<Bytes>, EditError> {
        // 同一接收者从读取投递值到分片确认始终串行；关系编辑仍能独立提交。
        let _delivery = self.delivery_lock(uid).lock().await;
        let (flag, pending) = self.relations.flag(uid);
        if !pending && matches!(mode, Delivery::Pending) {
            return Ok(None);
        }
        let take_delta = !flag && matches!(mode, Delivery::ActorDelta);
        let response = self
            .router
            .handle_for(uid)
            .execute(uid, now, FriendRequestFlag {
                pending: flag,
                take_delta,
            })
            .await
            .map_err(|_| EditError::Unavailable)?
            .map_err(EditError::Shard)?;
        if pending {
            if let Err(error) = self.relations.acknowledge(uid.to_owned(), flag).await {
                tracing::warn!(uid, %error, "friend flag acknowledgement deferred");
            }
        }
        Ok(take_delta.then_some(response.bytes))
    }
}

enum Delivery {
    Pending,
    Reconcile,
    ActorDelta,
}
