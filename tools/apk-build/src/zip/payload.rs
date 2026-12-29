use super::reader::Entry;
use super::*;

pub(super) struct PayloadDigest {
    pub(super) sha256: String,
    pub(super) size: u64,
    pub(super) crc32: u32,
}

struct PayloadHasher {
    hasher: Sha256,
    crc: Crc32Hasher,
    size: u64,
}

impl PayloadHasher {
    pub(super) fn new() -> Self {
        Self {
            hasher: Sha256::new(),
            crc: Crc32Hasher::new(),
            size: 0,
        }
    }

    fn feed(&mut self, bytes: &[u8]) {
        self.hasher.update(bytes);
        self.crc.update(bytes);
        self.size += bytes.len() as u64;
    }

    pub(super) fn finish(self) -> PayloadDigest {
        PayloadDigest {
            sha256: hex::encode(self.hasher.finalize()),
            size: self.size,
            crc32: self.crc.finalize(),
        }
    }
}

/// Read one member's compressed bytes, hash the uncompressed payload, and
/// optionally write the compressed bytes through to `out`.
///
/// Nothing is buffered beyond one chunk: stored members are hashed as-is while
/// deflated members are inflated incrementally by `flate2::Decompress` and
/// hashed on the fly.
pub(super) fn stream_payload(
    file: &mut BufReader<File>,
    entry: &Entry,
    mut out: Option<&mut OutputZip>,
) -> Result<PayloadDigest> {
    let mut hasher = PayloadHasher::new();
    match entry.method {
        0 => {
            if entry.comp_size != entry.uncomp_size {
                bail!(
                    "stored member {:?} has compressed size {} but uncompressed size {}",
                    entry.name,
                    entry.comp_size,
                    entry.uncomp_size
                );
            }
            let mut remaining = entry.comp_size;
            let mut buffer = vec![0u8; CHUNK_SIZE];
            while remaining > 0 {
                let want = remaining.min(buffer.len() as u64) as usize;
                file.read_exact(&mut buffer[..want])
                    .with_context(|| format!("read stored member {:?}", entry.name))?;
                hasher.feed(&buffer[..want]);
                if let Some(out) = out.as_mut() {
                    out.write_bytes(&buffer[..want])?;
                }
                remaining -= want as u64;
            }
        }
        8 => inflate_stream(file, entry, &mut hasher, out.as_deref_mut())
            .with_context(|| format!("member {:?}", entry.name))?,
        other => bail!(
            "member {:?} uses unsupported compression method {other} (only stored and deflate are supported)",
            entry.name
        ),
    }
    Ok(hasher.finish())
}

/// Incrementally inflate one raw-deflate member: every compressed chunk read is
/// mirrored into `out` (when present) and the uncompressed bytes are fed to
/// `hasher`. Compressed input is consumed exactly once, streaming.
fn inflate_stream(
    file: &mut BufReader<File>,
    entry: &Entry,
    hasher: &mut PayloadHasher,
    mut out: Option<&mut OutputZip>,
) -> Result<()> {
    let mut decompressor = Decompress::new(false);
    let mut in_buffer = vec![0u8; CHUNK_SIZE];
    let mut out_buffer = vec![0u8; CHUNK_SIZE];
    let mut remaining = entry.comp_size;
    let mut ended = false;
    while remaining > 0 {
        let want = remaining.min(in_buffer.len() as u64) as usize;
        file.read_exact(&mut in_buffer[..want])?;
        if let Some(out) = out.as_mut() {
            out.write_bytes(&in_buffer[..want])?;
        }
        remaining -= want as u64;
        let mut consumed_total = 0usize;
        while consumed_total < want && !ended {
            let before_in = decompressor.total_in();
            let before_out = decompressor.total_out();
            let status = decompressor
                .decompress(
                    &in_buffer[consumed_total..want],
                    &mut out_buffer,
                    FlushDecompress::None,
                )
                .with_context(|| "inflate deflate stream")?;
            let consumed = (decompressor.total_in() - before_in) as usize;
            let produced = (decompressor.total_out() - before_out) as usize;
            hasher.feed(&out_buffer[..produced]);
            consumed_total += consumed;
            match status {
                Status::StreamEnd => ended = true,
                Status::Ok => {
                    if consumed == 0 && produced == 0 {
                        bail!("deflate decoder stalled");
                    }
                }
                Status::BufError => bail!("deflate decoder reported a buffer error"),
            }
        }
    }
    if !ended {
        // The stream did not report its end marker while consuming the input;
        // a final flush with no input must. (A truncated stream reports Ok.)
        loop {
            let before_out = decompressor.total_out();
            let status = decompressor
                .decompress(&[], &mut out_buffer, FlushDecompress::Finish)
                .with_context(|| "finish deflate stream")?;
            let produced = (decompressor.total_out() - before_out) as usize;
            hasher.feed(&out_buffer[..produced]);
            match status {
                Status::StreamEnd => {
                    ended = true;
                    break;
                }
                Status::Ok if produced > 0 => continue,
                _ => break,
            }
        }
    }
    if !ended {
        bail!("deflate stream is truncated");
    }
    Ok(())
}

pub(super) fn copy_raw(file: &mut BufReader<File>, offset: u64, size: u64, out: &mut OutputZip) -> Result<()> {
    file.seek(SeekFrom::Start(offset))?;
    let mut remaining = size;
    let mut buffer = vec![0u8; CHUNK_SIZE];
    while remaining > 0 {
        let want = remaining.min(buffer.len() as u64) as usize;
        file.read_exact(&mut buffer[..want])?;
        out.write_bytes(&buffer[..want])?;
        remaining -= want as u64;
    }
    Ok(())
}

pub(super) fn encode_payload(method: u16, payload: &[u8]) -> Result<(Vec<u8>, u32)> {
    let mut crc = Crc32Hasher::new();
    crc.update(payload);
    let crc32 = crc.finalize();
    let encoded = match method {
        0 => payload.to_vec(),
        8 => deflate_to_vec(payload)?,
        other => bail!(
            "cannot write a member using unsupported compression method {other} (only stored and deflate are supported)"
        ),
    };
    Ok((encoded, crc32))
}

fn deflate_to_vec(payload: &[u8]) -> Result<Vec<u8>> {
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(payload)?;
    Ok(encoder.finish()?)
}

pub(super) fn sha256_hex(payload: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(payload);
    hex::encode(hasher.finalize())
}
