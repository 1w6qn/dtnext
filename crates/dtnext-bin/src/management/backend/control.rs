use std::future::Future;
use std::time::Duration;

use dtnext_manage::backend::{BackendResult, ControlError, ControlReply};
use dtnext_manage::{BackendError, SaveImport, SaveImportError, SaveImportMode};
use dtnext_shard::{ControlHandle, ControlRequest, ControlResult, SaveImportError as ShardError};
use tokio::sync::oneshot;
use tokio::task::JoinSet;
use tokio::time::timeout;

use super::RouterBackend;

const CONTROL_TIMEOUT: Duration = Duration::from_millis(1500);

async fn enqueue<T>(
    handle: &ControlHandle,
    make: impl FnOnce(oneshot::Sender<T>) -> ControlRequest,
) -> Result<oneshot::Receiver<T>, String> {
    let (reply, response) = oneshot::channel();
    handle.send(make(reply)).await?;
    Ok(response)
}

pub(super) async fn read<T>(
    handle: &ControlHandle,
    make: impl FnOnce(oneshot::Sender<T>) -> ControlRequest,
) -> BackendResult<T> {
    timeout(CONTROL_TIMEOUT, async {
        let response = enqueue(handle, make)
            .await
            .map_err(|err| BackendError(format!("shard control send failed: {err}")))?;
        response
            .await
            .map_err(|_| BackendError("shard control channel closed".into()))
    })
    .await
    .map_err(|_| BackendError("shard control timeout".into()))?
}

pub(super) async fn query<T>(
    handle: &ControlHandle,
    make: impl FnOnce(oneshot::Sender<ControlResult<T>>) -> ControlRequest,
) -> BackendResult<T> {
    read(handle, make)
        .await?
        .map_err(|err| BackendError(format!("shard control error: {err}")))
}

impl RouterBackend {
    pub(super) async fn query_player<T>(
        &self,
        uid: &str,
        make: impl FnOnce(String, oneshot::Sender<ControlResult<T>>) -> ControlRequest,
    ) -> BackendResult<T> {
        query(self.controls.handle_for(uid), |reply| {
            make(uid.to_owned(), reply)
        })
        .await
    }

    pub(super) async fn command<T>(
        &self,
        route: &str,
        writes: bool,
        make: impl FnOnce(oneshot::Sender<T>) -> ControlRequest,
    ) -> ControlReply<T> {
        let handle = self.controls.handle_for(route);
        if !writes {
            return read(handle, make).await.map_err(|_| ControlError::Unavailable);
        }

        // 写入只限制排队时间。分片接收后仍可能提交，不能把等待超时视为可重试。
        let Ok(Ok(response)) = timeout(CONTROL_TIMEOUT, enqueue(handle, make)).await else {
            return Err(ControlError::NotAdmitted);
        };
        response.await.map_err(|_| ControlError::OutcomeUnknown)
    }

    pub(super) async fn read_shards<T, F>(
        &self,
        read: impl Fn(ControlHandle) -> F,
        mut merge: impl FnMut(T),
    ) -> BackendResult<()>
    where
        T: Send + 'static,
        F: Future<Output = BackendResult<T>> + Send + 'static,
    {
        let mut reads = JoinSet::new();
        for handle in self.controls.iter().cloned() {
            reads.spawn(read(handle));
        }
        while let Some(result) = reads.join_next().await {
            merge(result.map_err(|err| BackendError(err.to_string()))??);
        }
        Ok(())
    }

    pub(super) async fn submit_import(
        &self,
        uid: &str,
        body: bytes::Bytes,
        mode: SaveImportMode,
    ) -> Result<SaveImport, SaveImportError> {
        // 队满时避免管理线程积压大存档，入队后仍须等待分片确认。
        let (reply, result) = oneshot::channel();
        self.controls
            .handle_for(uid)
            .try_send(ControlRequest::ImportSave {
                uid: uid.to_owned(),
                body,
                mode,
                reply,
            })
            .map_err(|err| SaveImportError::Unavailable(BackendError(err)))?;
        match result.await {
            Ok(Ok(import)) => Ok(import),
            Ok(Err(ShardError::Invalid(message))) => Err(SaveImportError::Invalid(message)),
            Ok(Err(ShardError::Conflict(message))) => Err(SaveImportError::Conflict(message)),
            Ok(Err(ShardError::Storage(err))) => Err(SaveImportError::Unavailable(BackendError(
                format!("{err:#}"),
            ))),
            Ok(Err(ShardError::OutcomeUnknown)) | Err(_) => Err(SaveImportError::OutcomeUnknown),
        }
    }
}
