//! 玩家操作在所属分片线程上执行，周期结算和回包使用同一个队列信封。

use crate::{ShardResult, ShardWorker};
use tokio::sync::oneshot;

pub(crate) enum Periods {
    Ordinary,
    SocialOnly,
    Skip,
}

impl Periods {
    pub(crate) fn prepare(self, worker: &mut ShardWorker, uid: &str, now: i64) -> ShardResult<()> {
        match self {
            Self::Ordinary => {
                worker.prepare_social_period(uid, now)?;
                worker.prepare_mission_period(uid, now)
            }
            Self::SocialOnly => worker.prepare_social_period(uid, now),
            Self::Skip => Ok(()),
        }
    }
}

pub(crate) trait Operation: Sized + Send + 'static {
    type Output: Send + 'static;
    const PERIODS: Periods;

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
    pub(crate) fn new(run: impl FnOnce(&mut ShardWorker) + Send + 'static) -> Self {
        Self(Box::new(run))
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
        endpoint: Option<&'static str>,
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
        endpoint: Option<&'static str>,
        reply: oneshot::Sender<ShardResult<T>>,
    ) -> PlayerTask {
        PlayerTask::new(move |worker| match C::PERIODS.prepare(worker, &uid, now) {
            Ok(()) => {
                // 周期结算独立提交，只有本次业务操作携带触发它的契约路径。
                if let Some(store) = &mut worker.store {
                    store.request = endpoint.map(|path| (path, now));
                }
                self.deliver(worker, &uid, now, reply);
                if let Some(store) = &mut worker.store {
                    store.request = None;
                }
            }
            Err(error) => {
                let _ = reply.send(Err(error));
            }
        })
    }
}
