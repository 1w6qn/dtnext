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
) {
    let poll_interval = Duration::from_millis((settings.snapshot_interval_ms / 2).clamp(50, 1_000));
    let waker = Waker::from(Arc::new(ShardThread(thread::current())));
    let mut worker = ShardWorker::new(id, seed, resources, settings, opened, social_directory);
    worker.recover_arkhub_exchanges(id, shards);
    worker.recover_autochess_switches(shards);
    let requested_shutdown = loop {
        let req = match recv_timeout(&mut rx, &waker, poll_interval) {
            Ok(req) => req,
            Err(RecvTimeoutError::Timeout) => {
                // 空闲轮询档期：先把管理面控制命令处理掉，再落快照。
                drain_control(&mut worker, &mut ctx_rx, 8);
                worker.recover_arkhub_exchanges(id, shards);
                worker.recover_autochess_switches(shards);
                worker.maybe_snapshot();
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => break false,
        };
        match req {
            ShardMessage::Player(task) => task.run(&mut worker),
            ShardMessage::Shutdown(reply) => {
                worker.shutdown();
                let _ = reply.send(());
                break true;
            }
        }
        // 玩家请求处理完再顺带处理少量控制命令：管理面有进展，但玩家热路径优先。
        drain_control(&mut worker, &mut ctx_rx, 2);
        worker.maybe_snapshot();
    };
    if !requested_shutdown {
        worker.close();
    }
    tracing::info!(shard = id, "shard runtime stopped");
}

/// 处理一批管理面控制命令（最多 max 条）。
///
/// 只在玩家请求的间隙/超时空档调用，绝不放在 recv_timeout 之前：
/// 玩家请求永远优先，控制命令不能把热路径挤到队尾。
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

/// 分片线程需同时等待 Tokio 队列或空闲维护期限。unpark 的令牌覆盖注册后、park 前的唤醒。
fn recv_timeout<T>(rx: &mut Receiver<T>, waker: &Waker, interval: Duration) -> Result<T, RecvTimeoutError> {
    let mut context = task::Context::from_waker(waker);
    let deadline = Instant::now() + interval;
    loop {
        if let Poll::Ready(value) = rx.poll_recv(&mut context) {
            return value.ok_or(RecvTimeoutError::Disconnected);
        }
        let Some(wait) = deadline.checked_duration_since(Instant::now()) else {
            return Err(RecvTimeoutError::Timeout);
        };
        thread::park_timeout(wait);
    }
}
