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

#[derive(Clone)]
pub(super) struct ShardStartup {
    pub(super) shards: usize,
    pub(super) seed: PlayerSeed,
    pub(super) resources: Arc<ShardResources>,
    pub(super) settings: ShardSettings,
    pub(super) social_directory: Arc<SocialDirectory>,
}

enum Turn {
    Player,
    Control,
    Idle,
    Closed,
}

impl ShardInbox {
    fn poll(&mut self, worker: &mut ShardWorker, context: &mut task::Context<'_>) -> Turn {
        match self.players.poll_recv(context) {
            Poll::Ready(Some(task)) => {
                self.run_player(worker, task);
                Turn::Player
            }
            Poll::Ready(None) => Turn::Closed,
            Poll::Pending => match self.controls.poll_recv(context) {
                Poll::Ready(Some(request)) => {
                    worker.handle_control(request);
                    Turn::Control
                }
                _ => Turn::Idle,
            },
        }
    }

    fn run_player(&mut self, worker: &mut ShardWorker, task: PlayerTask) {
        task.run(worker);
        for _ in 0..CONTROL_REQUESTS_PER_PLAYER_TASK {
            let Ok(request) = self.controls.try_recv() else {
                break;
            };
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

impl ShardStartup {
    pub(super) fn run(
        self,
        id: usize,
        mut inbox: ShardInbox,
        store: Option<ShardStore>,
    ) -> anyhow::Result<()> {
        let Self {
            shards,
            seed,
            resources,
            settings,
            social_directory,
        } = self;
        let interval = Duration::from_millis((settings.snapshot_interval_ms / 2).clamp(50, 1_000));
        let mut worker = ShardWorker::new(id, seed, resources, settings, store, social_directory);
        let waker = Waker::from(Arc::new(ShardThread(thread::current())));
        let mut context = task::Context::from_waker(&waker);
        let mut maintenance = worker.recover_pending(shards, interval);
        let mut next_snapshot_turn = None;

        while !inbox.stopping.load(Ordering::Acquire) {
            match inbox.poll(&mut worker, &mut context) {
                Turn::Closed => return worker.close(),
                // 玩家积压时让出前台时间片，空闲时立即续写快照。
                Turn::Player if next_snapshot_turn.is_some_and(|at| Instant::now() < at) => {
                    continue
                }
                Turn::Idle if next_snapshot_turn.is_none() => {
                    if let Some(wait) = maintenance.checked_duration_since(Instant::now()) {
                        thread::park_timeout(wait);
                        continue;
                    }
                }
                _ => {}
            }
            if Instant::now() >= maintenance {
                maintenance = worker.recover_pending(shards, interval);
            }
            next_snapshot_turn = worker.maybe_snapshot();
        }
        inbox.drain(&mut worker);
        worker.shutdown()?;
        tracing::info!(shard = id, "shard runtime stopped");
        Ok(())
    }
}

impl ShardWorker {
    fn recover_pending(&mut self, shards: usize, interval: Duration) -> Instant {
        self.recover_arkhub_exchanges(self.shard_id, shards);
        self.recover_autochess_commits(shards);
        // 慢盘恢复结束后再计时，避免连续追赶错过的周期。
        Instant::now() + interval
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
