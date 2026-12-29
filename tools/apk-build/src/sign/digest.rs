use super::*;

fn hash_chunk(chunk: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update([0xa5]);
    hasher.update((chunk.len() as u32).to_le_bytes());
    hasher.update(chunk);
    hasher.finalize().into()
}

fn feed_reader_chunks(
    reader: &mut impl Read,
    mut len: u64,
    chunk_buf: &mut [u8],
    chunks: &mut Vec<[u8; 32]>,
) -> Result<()> {
    while len > 0 {
        let want = usize::try_from(len.min(CHUNK_SIZE as u64)).expect("chunk fits in usize");
        reader
            .read_exact(&mut chunk_buf[..want])
            .context("read APK bytes for content digest")?;
        chunks.push(hash_chunk(&chunk_buf[..want]));
        len -= want as u64;
    }
    Ok(())
}

fn feed_slice_chunks(data: &[u8], chunks: &mut Vec<[u8; 32]>) {
    for chunk in data.chunks(CHUNK_SIZE) {
        chunks.push(hash_chunk(chunk));
    }
}

pub(super) fn compute_chunked_digest(
    path: &Path,
    content_len: u64,
    cd_offset: u64,
    cd_size: u64,
    eocd: &[u8],
) -> Result<[u8; 32]> {
    let mut file = File::open(path).with_context(|| format!("open APK {}", path.display()))?;
    let mut chunk_buf = vec![0u8; CHUNK_SIZE];
    let mut chunks: Vec<[u8; 32]> = Vec::new();

    file.seek(SeekFrom::Start(0))
        .context("seek to APK content")?;
    feed_reader_chunks(&mut file, content_len, &mut chunk_buf, &mut chunks)
        .context("digest APK content")?;
    file.seek(SeekFrom::Start(cd_offset))
        .context("seek to central directory")?;
    feed_reader_chunks(&mut file, cd_size, &mut chunk_buf, &mut chunks)
        .context("digest central directory")?;
    feed_slice_chunks(eocd, &mut chunks);

    let chunk_count = u32::try_from(chunks.len()).context("too many 1 MiB chunks in APK")?;
    let mut hasher = Sha256::new();
    hasher.update([0x5a]);
    hasher.update(chunk_count.to_le_bytes());
    for chunk_digest in &chunks {
        hasher.update(chunk_digest);
    }
    Ok(hasher.finalize().into())
}

/// Writer that hashes everything it forwards, so the signed APK's SHA-256 is
/// computed without a second pass over the output file.
pub(super) struct HashingWriter<W: Write> {
    pub(super) inner: W,
    hasher: Sha256,
}

impl<W: Write> HashingWriter<W> {
    pub(super) fn new(inner: W) -> Self {
        Self {
            inner,
            hasher: Sha256::new(),
        }
    }

    pub(super) fn finish(self) -> [u8; 32] {
        self.hasher.finalize().into()
    }
}

impl<W: Write> Write for HashingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let written = self.inner.write(buf)?;
        self.hasher.update(&buf[..written]);
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

pub(super) fn copy_exact(
    reader: &mut (impl Read + Seek),
    writer: &mut impl Write,
    offset: u64,
    len: u64,
    buf: &mut [u8],
) -> Result<()> {
    if len == 0 {
        return Ok(());
    }
    reader
        .seek(SeekFrom::Start(offset))
        .with_context(|| format!("seek to offset {offset}"))?;
    let mut remaining = len;
    while remaining > 0 {
        let want = usize::try_from(remaining.min(buf.len() as u64)).expect("bounded by buf");
        reader
            .read_exact(&mut buf[..want])
            .with_context(|| format!("read {want} bytes at offset {offset}"))?;
        writer.write_all(&buf[..want])?;
        remaining -= want as u64;
    }
    Ok(())
}
