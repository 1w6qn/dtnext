use super::*;
use crate::execution::PlayerTask;
use crate::resources::{ShardResources, ShardSettings};
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{self, Poll, Wake, Waker};
use std::thread;
use std::time::Instant;
use tokio::sync::mpsc::Receiver;

const CONTROL_REQUESTS_PER_PLAYER_TASK: usize = 2;

pub(super) struct ShardInbox {
    pub(super) players: Receiver<PlayerTask>,
    pub(super) controls: Receiver<ControlRequest>,
    pub(super) stopping: Arc<AtomicBool>,
}

impl ShardInbox {
    fn run_player(&mut self, worker: &mut ShardWorker, task: PlayerTask) {
        task.run(worker);
        for _ in 0..CONTROL_REQUESTS_PER_PLAYER_TASK {
            let Ok(request) = self.controls.try_recv() else { break };
            worker.handle_control(request);
        }
    }

    fn drain(&mut self, worker: &mut ShardWorker) {
        self.players.close();
        self.controls.close();
        // close 前取得的发送许可仍可投递，不能把 try_recv 的暂时为空当作排空。
        while let Some(task) = self.players.blocking_recv() {
            self.run_player(worker, task);
        }
        while let Some(request) = self.controls.blocking_recv() {
            worker.handle_control(request);
        }
    }
}

pub(super) fn run_shard(
    id: usize,
    shards: usize,
    seed: PlayerSeed,
    mut inbox: ShardInbox,
    resources: Arc<ShardResources>,
    settings: ShardSettings,
    opened: Option<ShardStore>,
    social_directory: Arc<SocialDirectory>,
) -> anyhow::Result<()> {
    let poll_interval = Duration::from_millis((settings.snapshot_interval_ms / 2).clamp(50, 1_000));
    let waker = Waker::from(Arc::new(ShardThread(thread::current())));
    let mut context = task::Context::from_waker(&waker);
    let mut worker = ShardWorker::new(id, seed, resources, settings, opened, social_directory);
    worker.recover_arkhub_exchanges(id, shards);
    worker.recover_autochess_commits(shards);
    let mut maintenance = Instant::now() + poll_interval;
    let mut next_snapshot_turn = None;
    while !inbox.stopping.load(Ordering::Acquire) {
        match inbox.players.poll_recv(&mut context) {
            Poll::Ready(Some(task)) => {
                inbox.run_player(&mut worker, task);
                // 有积压时给前台一个时间片，空闲时立即续写快照。
                if next_snapshot_turn.is_some_and(|resume| Instant::now() < resume) {
                    continue;
                }
            }
            Poll::Ready(None) => return worker.close(),
            Poll::Pending => {
                if let Poll::Ready(Some(request)) = inbox.controls.poll_recv(&mut context) {
                    worker.handle_control(request);
                } else if next_snapshot_turn.is_none() {
                    if let Some(wait) = maintenance.checked_duration_since(Instant::now()) {
                        thread::park_timeout(wait);
                        continue;
                    }
                }
            }
        }
        // 慢盘恢复结束后再计时，避免连续追赶错过的周期。
        if Instant::now() >= maintenance {
            worker.recover_arkhub_exchanges(id, shards);
            worker.recover_autochess_commits(shards);
            maintenance = Instant::now() + poll_interval;
        }
        next_snapshot_turn = worker.maybe_snapshot();
    }
    inbox.drain(&mut worker);
    worker.shutdown()?;
    tracing::info!(shard = id, "shard runtime stopped");
    Ok(())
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
