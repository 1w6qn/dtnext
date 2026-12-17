//! 每个分片线程的玩家优先事件循环与控制队列调度。

use super::*;
use crate::resources::{ShardResources, ShardSettings};
use crate::router::ShardMessage;
use std::sync::mpsc::RecvTimeoutError;
use std::task::{self, Poll, Wake, Waker};
use std::thread;
use std::time::Instant;
use tokio::sync::mpsc::Receiver;

pub(super) fn run_shard(
    id: usize,
    shards: usize,
    seed: PlayerSeed,
    mut rx: Receiver<ShardMessage>,
    mut ctx_rx: Receiver<ControlRequest>,
    resources: Arc<ShardResources>,
    settings: ShardSettings,
    opened: Option<ShardStore>,
    social_directory: Arc<SocialDirectory>,
) -> anyhow::Result<()> {
    let poll_interval = Duration::from_millis((settings.snapshot_interval_ms / 2).clamp(50, 1_000));
    let waker = Waker::from(Arc::new(ShardThread(thread::current())));
    let mut worker = ShardWorker::new(id, seed, resources, settings, opened, social_directory);
    worker.recover_arkhub_exchanges(id, shards);
    worker.recover_autochess_commits(shards);
    let mut maintenance = Instant::now() + poll_interval;
    loop {
        match wait_for_player(&mut rx, &mut ctx_rx, &mut worker, &waker, maintenance) {
            Ok(ShardMessage::Player(task)) => {
                task.run(&mut worker);
                drain_control(&mut worker, &mut ctx_rx, 2);
            }
            Ok(ShardMessage::Shutdown) => break,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return worker.close(),
        }
        // 即便队列一直非空也要重试提交。慢盘恢复结束后再计时，避免连续追赶错过的周期。
        if Instant::now() >= maintenance {
            worker.recover_arkhub_exchanges(id, shards);
            worker.recover_autochess_commits(shards);
            maintenance = Instant::now() + poll_interval;
        }
        worker.maybe_snapshot();
    }
    worker.shutdown()?;
    tracing::info!(shard = id, "shard runtime stopped");
    Ok(())
}

/// 玩家队列繁忙时仍为控制面保留有限的处理机会。
fn drain_control(worker: &mut ShardWorker, rx: &mut Receiver<ControlRequest>, max: usize) {
    for _ in 0..max {
        match rx.try_recv() {
            Ok(req) => worker.handle_control(req),
            // 没有命令，或路由器已销毁（关停中）：立即停手。
            Err(_) => break,
        }
    }
}

struct ShardThread(thread::Thread);

impl Wake for ShardThread {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.unpark();
    }
}

/// 两个队列都可唤醒空闲分片。每次控制操作后重新优先检查玩家队列，不推迟维护期限。
fn wait_for_player(
    rx: &mut Receiver<ShardMessage>,
    control: &mut Receiver<ControlRequest>,
    worker: &mut ShardWorker,
    waker: &Waker,
    deadline: Instant,
) -> Result<ShardMessage, RecvTimeoutError> {
    let mut context = task::Context::from_waker(waker);
    loop {
        if let Poll::Ready(value) = rx.poll_recv(&mut context) {
            return value.ok_or(RecvTimeoutError::Disconnected);
        }
        let Some(wait) = deadline.checked_duration_since(Instant::now()) else {
            return Err(RecvTimeoutError::Timeout);
        };
        if let Poll::Ready(Some(request)) = control.poll_recv(&mut context) {
            worker.handle_control(request);
            continue;
        }
        thread::park_timeout(wait);
    }
}
