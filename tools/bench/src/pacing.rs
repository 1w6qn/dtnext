use super::Args;
use anyhow::Context;
use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use tokio::sync::oneshot;

type SlotRequest = oneshot::Sender<(u64, Instant)>;

// 每个空闲连接只申请一个时间槽。用独立线程等待绝对时刻，避免异步定时器
// 把多个短间隔合并唤醒。连接全部忙碌时保留原计划时刻，积压仍计入延迟。
fn start_pacer(
    start: Instant,
    deadline: Instant,
    rate: u64,
    scheduled: u64,
    limit: u64,
    spin: Duration,
) -> mpsc::Sender<SlotRequest> {
    let (tx, rx) = mpsc::channel::<SlotRequest>();
    std::thread::spawn(move || {
        for seq in 0..scheduled {
            let Ok(reply) = rx.recv() else { return };
            let nanos = (seq % rate) as u128 * 1_000_000_000 / rate as u128;
            let slot = start + Duration::new(seq / rate, nanos as u32);
            if let Some(wait) = slot.checked_duration_since(Instant::now()) {
                let sleep = wait.saturating_sub(spin);
                if !sleep.is_zero() {
                    std::thread::sleep(sleep);
                }
                while !spin.is_zero() && Instant::now() < slot {
                    std::hint::spin_loop();
                }
            }
            if Instant::now() >= deadline {
                return;
            }
            let _ = reply.send((seq, slot));
        }
        // 测量窗口也要覆盖最后一槽至截止的空档。
        if limit == 0 || scheduled < limit {
            std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
        }
    });
    tx
}

pub(super) struct PhaseRequests {
    deadline: Instant,
    limit: u64,
    next_sequence: AtomicU64,
    pacer: Option<mpsc::Sender<SlotRequest>>,
}

impl PhaseRequests {
    pub(super) fn new(
        args: &Args,
        start: Instant,
        seconds: u64,
    ) -> anyhow::Result<(Self, Option<u64>)> {
        let deadline = start
            .checked_add(Duration::from_secs(seconds))
            .context("压测时长超出时钟范围")?;
        let scheduled = match (args.rate, args.requests) {
            (0, _) => None,
            (rate, 0) => Some(seconds.checked_mul(rate).context("计划请求数超出范围")?),
            (rate, limit) => Some(seconds.saturating_mul(rate).min(limit)),
        };
        let requests = Self {
            deadline,
            limit: args.requests,
            next_sequence: AtomicU64::new(0),
            pacer: scheduled.map(|count| {
                start_pacer(
                    start,
                    deadline,
                    args.rate,
                    count,
                    args.requests,
                    Duration::from_micros(args.pace_spin_us),
                )
            }),
        };

        Ok((requests, scheduled))
    }
    pub(super) async fn next(&self) -> Option<(u64, Instant)> {
        if let Some(pacer) = &self.pacer {
            let (reply, slot) = oneshot::channel();
            pacer.send(reply).ok()?;
            return slot.await.ok().filter(|_| self.start_time().is_some());
        }
        let now = self.start_time()?;
        let seq = self.next_sequence.fetch_add(1, Ordering::Relaxed);
        (self.limit == 0 || seq < self.limit).then_some((seq, now))
    }

    pub(super) fn start_time(&self) -> Option<Instant> {
        let now = Instant::now();
        (now < self.deadline).then_some(now)
    }
}
