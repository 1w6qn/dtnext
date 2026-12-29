//! 玩家操作在所属分片线程上执行，周期结算和回包使用同一个队列信封。

use crate::activities::refresh;
use crate::{ShardResult, ShardWorker};
use tokio::sync::oneshot;

// 仅在请求 Future 被轮询时读取静态契约路径，投递前复制到队列任务。
tokio::task_local! {
    static ENDPOINT: &'static str;
}

pub async fn with_endpoint<F: std::future::Future>(path: &'static str, dispatch: F) -> F::Output {
    ENDPOINT.scope(path, dispatch).await
}

#[derive(Clone, Copy)]
pub(super) enum Source {
    Endpoint(&'static str),
    Command,
    Control,
    Period,
}

#[derive(Clone, Copy)]
pub(super) struct RequestOrigin {
    pub source: Source,
    pub command: &'static str,
    pub now: i64,
}

impl ShardWorker {
    pub(super) fn in_request<R>(
        &mut self,
        origin: RequestOrigin,
        run: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let previous = self
            .store
            .as_mut()
            .and_then(|store| store.request.replace(origin));
        let result = run(self);
        if let Some(store) = &mut self.store {
            store.request = previous;
        }
        result
    }
}

pub(crate) enum Periods {
    Ordinary,
    DeferMissions,
    Skip,
}

impl Periods {
    pub(crate) fn prepare(self, worker: &mut ShardWorker, uid: &str, now: i64) -> ShardResult<()> {
        if matches!(self, Self::Skip) {
            return Ok(());
        }
        let period = |command| RequestOrigin {
            source: Source::Period,
            command,
            now,
        };
        worker.in_request(period("ConsumableExpiry"), |worker| {
            let Some(package) = worker.resources.package.clone() else { return Ok(()) };
            let player = worker.player_mut(uid).map_err(crate::anyhow_to_shard)?;
            let due = player.sync_cache.expiring_items(&mut player.player, &package, now)?;
            worker.request(uid, now, crate::persist::OP_CONSUMABLE_EXPIRY).commit_refresh(
                "item::ExpiredConsumables::apply", due,
                |player, batch| batch.apply(&mut player.player, &package).map_err(Into::into),
            )
        })?;
        worker.in_request(period("SocialPeriod"), |worker| {
            refresh::SOCIAL_PERIOD.commit(worker, uid, now)
        })?;
        if matches!(self, Self::Ordinary) {
            worker.in_request(period("MissionPeriod"), |worker| {
                refresh::MISSION_PERIOD.commit(worker, uid, now)
            })?;
        }
        Ok(())
    }
}

pub(crate) trait Operation: Sized + Send + 'static {
    type Output: Send + 'static;
    const PERIODS: Periods;

    fn command_name(&self) -> &'static str {
        std::any::type_name::<Self>().rsplit("::").next().unwrap()
    }

    fn run(self, worker: &mut ShardWorker, uid: &str, now: i64) -> ShardResult<Self::Output>;

    fn deliver(
        self,
        worker: &mut ShardWorker,
        uid: &str,
        now: i64,
        reply: oneshot::Sender<ShardResult<Self::Output>>,
    ) {
        let _ = reply.send(self.run(worker, uid, now));
    }
}

pub struct PlayerTask(Box<dyn FnOnce(&mut ShardWorker) + Send>);

impl PlayerTask {
    pub(crate) fn new(
        command: &'static str,
        now: i64,
        run: impl FnOnce(&mut ShardWorker) + Send + 'static,
    ) -> Self {
        let source = ENDPOINT
            .try_with(|&path| Source::Endpoint(path))
            .unwrap_or(Source::Command);
        let origin = RequestOrigin {
            source,
            command,
            now,
        };
        Self(Box::new(move |worker| worker.in_request(origin, run)))
    }

    pub(crate) fn run(self, worker: &mut ShardWorker) {
        (self.0)(worker);
    }
}

mod sealed {
    pub trait Sealed {}
    impl<C: super::Operation> Sealed for C {}
}

pub trait PlayerOperation: sealed::Sealed + Send + 'static {
    type Output: Send + 'static;

    #[doc(hidden)]
    fn into_task(
        self,
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult<Self::Output>>,
    ) -> PlayerTask;
}

impl<C, T> PlayerOperation for C
where
    C: Operation<Output = T>,
    T: Send + 'static,
{
    type Output = T;

    fn into_task(
        self,
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult<T>>,
    ) -> PlayerTask {
        PlayerTask::new(self.command_name(), now, move |worker| {
            match C::PERIODS.prepare(worker, &uid, now) {
                Ok(()) => self.deliver(worker, &uid, now, reply),
                Err(error) => {
                    let _ = reply.send(Err(error));
                }
            }
        })
    }
}
