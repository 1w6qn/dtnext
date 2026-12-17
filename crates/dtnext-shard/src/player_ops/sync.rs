mod worker;

use crate::{ShardReply, ShardResult, ShardWorker};
use crate::execution::{Operation, Periods};
use tokio::sync::oneshot;

#[derive(Clone, Copy)]
pub enum AccountSync {
    Data { accept_gzip: bool, phase_now: i64 },
    Status,
    Push,
}

impl Operation for AccountSync {
    type Output = ShardReply;
    const PERIODS: Periods = Periods::Ordinary;

    fn run(self, worker: &mut ShardWorker, uid: &str, now: i64) -> ShardResult {
        match self {
            Self::Data { accept_gzip, phase_now } => worker.sync_data(uid, now, accept_gzip, phase_now),
            Self::Status => worker.sync_status(uid, now),
            Self::Push => worker.sync_push_message(uid, now),
        }
    }

    fn deliver(
        self,
        worker: &mut ShardWorker,
        uid: &str,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    ) {
        let accept_gzip = matches!(self, Self::Data { accept_gzip: true, .. });
        let result = self.run(worker, uid, now);
        let slot = if accept_gzip && matches!(&result, Ok(response) if !response.gzip) {
            worker.players.get(uid).and_then(|p| p.sync_gzip_slot(false, now))
        } else {
            None
        };
        crate::response_gzip::send(reply, result, accept_gzip, slot);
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
        // 分片确认后即可释放接收者锁，后台 gzip 通过独立通道返回。
        let (reply, response) = oneshot::channel();
        sync.deliver(worker, uid, now, reply);
        Ok(Some(response))
    }
}
