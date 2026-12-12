use crate::{ShardReply, ShardResult, ShardWorker};
use crate::execution::{Operation, Periods};
use tokio::sync::oneshot;

pub struct SyncData {
    pub accept_gzip: bool,
}

impl Operation for SyncData {
    type Output = ShardReply;
    const PERIODS: Periods = Periods::Ordinary;

    fn run(self, worker: &mut ShardWorker, uid: &str, now: i64) -> ShardResult {
        worker.sync_data(uid, now, self.accept_gzip)
    }

    fn deliver(
        self,
        worker: &mut ShardWorker,
        uid: &str,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    ) {
        let accept_gzip = self.accept_gzip;
        let result = self.run(worker, uid, now);
        let slot = if accept_gzip {
            worker.players.get(uid).and_then(|p| p.sync_gzip_slot(false, now))
        } else {
            None
        };
        crate::response_gzip::send(reply, result, accept_gzip, slot);
    }
}

player_operation! {
    SyncStatus {}
    [Ordinary] |worker, uid, now| worker.sync_status(uid, now)
}

player_operation! {
    SyncStatusIfReady { flag: bool }
    [Skip -> Option<ShardReply>] |worker, uid, now| {
        // 回退前不能推进周期或消费 delta。
        if !worker.social_ready(uid, flag) {
            return Ok(None);
        }
        SyncStatus::PERIODS.prepare(worker, uid, now)?;
        SyncStatus {}.run(worker, uid, now).map(Some)
    }
}

player_operation! {
    SyncPushMessage {}
    [Ordinary] |worker, uid, now| worker.sync_push_message(uid, now)
}
