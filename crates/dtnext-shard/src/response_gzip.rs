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

#[derive(Default)]
pub(super) struct GzipSlot {
    prefix_len: usize,
    encoded: OnceLock<Option<Encoded>>,
}

struct Encoded {
    bytes: Bytes,
    suffix_crc: Option<Arc<flate2::Crc>>,
}

impl GzipSlot {
    pub(super) fn new(prefix_len: usize) -> Self {
        Self { prefix_len, encoded: OnceLock::new() }
    }

    pub(super) fn bytes(&self) -> Option<Bytes> {
        Some(self.encoded.get()?.as_ref()?.bytes.clone())
    }

    pub(super) fn with_prefix(&self, prefix: &[u8]) -> Option<Self> {
        let old = self.encoded.get()?.as_ref()?;
        let crc = old.suffix_crc.as_ref()?;
        let mut out = gzip_prefix(prefix, old.bytes.len())?;
        out.extend_from_slice(&old.bytes[15 + self.prefix_len..old.bytes.len() - 8]);
        let encoded = finish_sync(out, prefix, Arc::clone(crc));
        (encoded.bytes.len() <= CACHE_LIMIT).then(|| Self {
            prefix_len: prefix.len(),
            encoded: OnceLock::from(Some(encoded)),
        })
    }

    fn encode(&self, input: &[u8]) -> Option<Encoded> {
        if self.prefix_len == 0 {
            return Some(Encoded { bytes: compress(input)?, suffix_crc: None });
        }
        let (prefix, suffix) = input.split_at(self.prefix_len);
        let out = gzip_prefix(prefix, input.len() / 6 + 64)?;
        let mut encoder = flate2::write::DeflateEncoder::new(out, flate2::Compression::fast());
        encoder.write_all(suffix).ok()?;
        let mut crc = flate2::Crc::new();
        crc.update(suffix);
        Some(finish_sync(encoder.finish().ok()?, prefix, Arc::new(crc)))
    }
}

// 单个 gzip 成员。时间戳放在非末尾的未压缩块，后续 DEFLATE 流独立于前缀字典。
fn gzip_prefix(prefix: &[u8], capacity: usize) -> Option<Vec<u8>> {
    let len = u16::try_from(prefix.len()).ok()?;
    let mut out = Vec::with_capacity(capacity);
    out.extend_from_slice(&[0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 4, 255]);
    out.push(0);
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&(!len).to_le_bytes());
    out.extend_from_slice(prefix);
    Some(out)
}

fn finish_sync(mut out: Vec<u8>, prefix: &[u8], suffix_crc: Arc<flate2::Crc>) -> Encoded {
    let mut crc = flate2::Crc::new();
    crc.update(prefix);
    crc.combine(&suffix_crc);
    out.extend_from_slice(&crc.sum().to_le_bytes());
    out.extend_from_slice(&crc.amount().to_le_bytes());
    Encoded { bytes: Bytes::from(out), suffix_crc: Some(suffix_crc) }
}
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
            slot.encoded.get_or_init(|| {
                let encoded = slot.encode(&self.response.bytes)?;
                if encoded.bytes.len() <= CACHE_LIMIT {
                    Some(encoded)
                } else {
                    fresh = Some(encoded.bytes);
                    None
                }
            }).as_ref().map(|encoded| encoded.bytes.clone())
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
