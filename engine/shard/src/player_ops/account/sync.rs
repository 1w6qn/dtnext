use crate::execution::{Operation, Periods};
use crate::{ShardReply, ShardResult, ShardWorker};
use serde_json::Value;
use std::sync::Arc;
use tokio::sync::oneshot;

#[derive(Clone)]
pub enum AccountSync {
    Data { accept_gzip: bool, phase_now: i64 },
    Status(StatusModules),
    Push,
}

#[derive(Clone)]
pub struct StatusModules {
    mask: Option<i64>,
    pub(crate) good_id_map: Option<Arc<Value>>,
}

impl StatusModules {
    pub const UNREAD_MAILS: i64 = 1;
    pub const ANNOUNCEMENTS: i64 = 4;
    pub const USER_CARD: i64 = 8;
    pub const PURCHASES: i64 = 16;
    pub const CLUES: i64 = 64;
    pub const BUILDING: i64 = 128;
    pub const CRISIS: i64 = 256;
    pub const ACTIVITIES: i64 = 512 | 4096;
    pub const MEDALS: i64 = 1024;
    pub const FORBIDDEN: i64 = 2048;

    pub fn new(mask: Option<i64>, mut params: Value) -> Self {
        let good_id_map = params.get_mut("16")
            .and_then(|param| param.get_mut("goodIdMap"))
            .map(|map| Arc::new(map.take()));
        Self { mask, good_id_map }
    }

    pub(crate) fn requested(&self, bits: i64) -> bool {
        self.mask.is_some_and(|mask| mask & bits != 0)
    }

    pub(crate) fn refresh(&self, bits: i64) -> bool {
        self.mask.is_none() || self.requested(bits)
    }
}

impl Operation for AccountSync {
    type Output = ShardReply;
    const PERIODS: Periods = Periods::Ordinary;

    fn run(self, worker: &mut ShardWorker, uid: &str, now: i64) -> ShardResult {
        worker.account_sync(uid, now, self)
    }

    fn deliver(
        self,
        worker: &mut ShardWorker,
        uid: &str,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    ) {
        let accept_gzip = matches!(
            self,
            Self::Data {
                accept_gzip: true,
                ..
            }
        );
        let result = self.run(worker, uid, now);
        let slot = if accept_gzip && matches!(&result, Ok(response) if !response.gzip) {
            worker
                .players
                .get(uid)
                .and_then(|p| p.sync_gzip_slot(false, now))
        } else {
            None
        };
        crate::reply::gzip::send(reply, result, accept_gzip, slot);
    }
}

player_operation! {
    SyncIfReady { flag: bool, sync: AccountSync }
    [Skip -> Option<oneshot::Receiver<ShardResult>>] |worker, uid, now| {
        // 回退前不能推进周期或消费 delta。
        if !worker.social_ready(uid, flag) {
            return Ok(None);
        }
        AccountSync::PERIODS.prepare(worker, uid, now)?;
        // None 只表示尚未执行同步。已执行的请求通过独立通道接收后台 gzip 结果。
        let (reply, response) = oneshot::channel();
        sync.deliver(worker, uid, now, reply);
        Ok(Some(response))
    }
}
