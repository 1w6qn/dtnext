use crate::{ShardReply, ShardResult};
use bytes::Bytes;
use std::{
    io::Write,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc::{sync_channel, SyncSender, TrySendError},
        Arc, Mutex, OnceLock,
    },
};
use tokio::sync::oneshot;

pub(super) type GzipSlot = OnceLock<Option<Bytes>>;
pub(super) const CACHE_LIMIT: usize = 512 * 1024;
const QUEUE_BYTES: usize = 16 * 1024 * 1024;
static PENDING_BYTES: AtomicUsize = AtomicUsize::new(0);
static POOL: OnceLock<SyncSender<Job>> = OnceLock::new();

struct Budget(usize);
impl Budget {
    fn reserve(size: usize) -> Option<Self> {
        let mut used = PENDING_BYTES.load(Ordering::Relaxed);
        loop {
            let next = used.checked_add(size).filter(|next| *next <= QUEUE_BYTES)?;
            match PENDING_BYTES.compare_exchange_weak(
                used,
                next,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return Some(Self(size)),
                Err(actual) => used = actual,
            }
        }
    }
}

impl Drop for Budget {
    fn drop(&mut self) {
        PENDING_BYTES.fetch_sub(self.0, Ordering::Relaxed);
    }
}

struct Job {
    response: ShardReply,
    sender: oneshot::Sender<ShardResult>,
    slot: Option<Arc<GzipSlot>>,
    _budget: Option<Budget>,
}

impl Job {
    fn finish(mut self) {
        if self.sender.is_closed() {
            return;
        }
        let mut fresh = None;
        let cached = self.slot.as_ref().and_then(|slot| {
            slot.get_or_init(|| {
                fresh = compress(&self.response.bytes);
                fresh
                    .as_ref()
                    .filter(|bytes| bytes.len() <= CACHE_LIMIT)
                    .cloned()
            })
            .clone()
        });
        let encoded = cached.or(fresh).or_else(|| compress(&self.response.bytes));
        if let Some(bytes) = encoded {
            self.response = ShardReply { bytes, gzip: true };
        }
        let _ = self.sender.send(Ok(self.response));
    }
}

pub(super) fn send(
    sender: oneshot::Sender<ShardResult>,
    response: ShardResult,
    gzip: bool,
    slot: Option<Arc<GzipSlot>>,
) {
    let response = match response {
        Ok(response) if gzip && !response.gzip => response,
        other => {
            let _ = sender.send(other);
            return;
        }
    };
    let size = response.bytes.len();
    let budget = Budget::reserve(size);
    let job = Job {
        response,
        sender,
        slot,
        _budget: budget,
    };
    if job._budget.is_none() {
        // Keep negotiation unchanged when the bounded background queue is saturated.
        job.finish();
        return;
    }
    let pool = POOL.get_or_init(|| {
        let (tx, rx) = sync_channel::<Job>(16);
        let rx = Arc::new(Mutex::new(rx));
        for worker in 0..2 {
            let rx = Arc::clone(&rx);
            let _ = std::thread::Builder::new()
                .name(format!("sync-gzip-{worker}"))
                .spawn(move || loop {
                    let job = rx.lock().unwrap().recv();
                    let Ok(job) = job else { break };
                    job.finish();
                });
        }
        tx
    });
    if let Err(TrySendError::Full(job) | TrySendError::Disconnected(job)) = pool.try_send(job) {
        job.finish();
    }
}

fn compress(input: &[u8]) -> Option<Bytes> {
    let mut encoder = flate2::write::GzEncoder::new(
        Vec::with_capacity(input.len() / 6 + 64),
        flate2::Compression::fast(),
    );
    encoder.write_all(input).ok()?;
    encoder.finish().ok().map(Bytes::from)
}
