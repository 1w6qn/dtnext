use super::*;

pub(super) fn parse_zip_layout(path: &Path) -> Result<ZipLayout> {
    let mut file = File::open(path).with_context(|| format!("open APK {}", path.display()))?;
    let file_len = file
        .metadata()
        .with_context(|| format!("stat APK {}", path.display()))?
        .len();
    ensure!(
        file_len >= EOCD_LEN as u64,
        "not a zip archive (file is only {file_len} bytes): {}",
        path.display()
    );

    // The EOCD record is the last thing in the file (after its comment); scan
    // the tail backwards for a record whose declared comment length reaches EOF.
    let tail_len = file_len.min((EOCD_LEN + EOCD_MAX_COMMENT) as u64);
    let tail_offset = file_len - tail_len;
    let mut tail = vec![0u8; tail_len as usize];
    file.seek(SeekFrom::Start(tail_offset))
        .with_context(|| format!("seek to EOCD in {}", path.display()))?;
    file.read_exact(&mut tail)
        .with_context(|| format!("read EOCD tail of {}", path.display()))?;
    let mut eocd_rel = None;
    for index in (0..=tail.len().saturating_sub(EOCD_LEN)).rev() {
        if tail[index..index + 4] != EOCD_SIGNATURE {
            continue;
        }
        let comment_len = u16::from_le_bytes([tail[index + 20], tail[index + 21]]) as usize;
        if index + EOCD_LEN + comment_len == tail.len() {
            eocd_rel = Some(index);
            break;
        }
    }
    let eocd_rel = eocd_rel.ok_or_else(|| {
        anyhow!(
            "zip end-of-central-directory record not found: {}",
            path.display()
        )
    })?;
    let eocd_offset = tail_offset + eocd_rel as u64;
    let eocd = tail[eocd_rel..].to_vec();
    ensure!(
        eocd_offset + eocd.len() as u64 == file_len,
        "invalid zip: end-of-central-directory record at {eocd_offset} does not end at EOF: {}",
        path.display()
    );

    let cd_size = read_u32_le(&eocd, 12)? as u64;
    let cd_offset = read_u32_le(&eocd, 16)? as u64;
    ensure!(
        cd_size != u32::MAX as u64 && cd_offset != u32::MAX as u64,
        "zip64 archives are not supported: {}",
        path.display()
    );
    ensure!(
        cd_offset
            .checked_add(cd_size)
            .map(|end| end == eocd_offset)
            .unwrap_or(false),
        "invalid zip: central directory (offset {cd_offset}, size {cd_size}) is not immediately \
         followed by the end-of-central-directory record at {eocd_offset}: {}",
        path.display()
    );

    let mut block = None;
    let mut content_end = cd_offset;
    if cd_offset >= 24 {
        let mut footer = [0u8; 24];
        file.seek(SeekFrom::Start(cd_offset - 24))
            .with_context(|| format!("seek to APK signing block footer in {}", path.display()))?;
        file.read_exact(&mut footer)
            .with_context(|| format!("read APK signing block footer in {}", path.display()))?;
        if footer[8..24] == APK_SIG_BLOCK_MAGIC[..] {
            let footer_size = read_u64_le(&footer, 0)?;
            ensure!(
                (24..=i32::MAX as u64 - 8).contains(&footer_size),
                "APK Signing Block footer size out of range: {footer_size}"
            );
            let total_len = footer_size + 8;
            ensure!(
                total_len <= cd_offset,
                "APK Signing Block ({} bytes) does not fit before the central directory at \
                 offset {cd_offset}",
                total_len
            );
            let start = cd_offset - total_len;
            let mut header = [0u8; 8];
            file.seek(SeekFrom::Start(start)).with_context(|| {
                format!("seek to APK signing block header in {}", path.display())
            })?;
            file.read_exact(&mut header)
                .with_context(|| format!("read APK signing block header in {}", path.display()))?;
            let header_size = read_u64_le(&header, 0)?;
            ensure!(
                header_size == footer_size,
                "APK Signing Block header size ({header_size}) does not match footer size \
                 ({footer_size})"
            );
            block = Some(BlockLocation {
                start,
                len: total_len,
            });
            content_end = start;
        }
    }

    Ok(ZipLayout {
        eocd,
        cd_offset,
        cd_size,
        content_end,
        block,
    })
}

pub(super) fn read_signing_block(path: &Path, location: BlockLocation) -> Result<Vec<u8>> {
    ensure!(
        location.len <= MAX_SIGNING_BLOCK_LEN,
        "APK Signing Block is too large ({} bytes)",
        location.len
    );
    let mut file = File::open(path).with_context(|| format!("open APK {}", path.display()))?;
    file.seek(SeekFrom::Start(location.start))
        .context("seek to APK Signing Block")?;
    let mut block = vec![0u8; location.len as usize];
    file.read_exact(&mut block)
        .context("read APK Signing Block")?;
    Ok(block)
}

pub(super) fn parse_signing_block_pairs(block: &[u8]) -> Result<Vec<(u32, Vec<u8>)>> {
    ensure!(
        block.len() >= 8 + 24,
        "APK Signing Block is too short ({} bytes)",
        block.len()
    );
    let header_size = read_u64_le(block, 0)?;
    ensure!(
        header_size as usize + 8 == block.len(),
        "APK Signing Block size mismatch: header says {header_size}, block is {} bytes",
        block.len()
    );
    let footer_size = read_u64_le(block, block.len() - 24)?;
    ensure!(
        footer_size == header_size,
        "APK Signing Block size mismatch between header ({header_size}) and footer ({footer_size})"
    );
    ensure!(
        block[block.len() - 16..] == APK_SIG_BLOCK_MAGIC[..],
        "APK Signing Block magic is missing"
    );

    let payload = &block[8..block.len() - 24];
    let mut pairs = Vec::new();
    let mut pos = 0usize;
    while pos < payload.len() {
        let pair_len = read_u64_le(payload, pos)?;
        ensure!(
            pair_len >= 4 && pair_len <= i32::MAX as u64,
            "APK Signing Block pair length out of range: {pair_len}"
        );
        let pair_len = pair_len as usize;
        pos += 8;
        ensure!(
            pos + pair_len <= payload.len(),
            "APK Signing Block pair extends past the end of the block"
        );
        let id = read_u32_le(payload, pos)?;
        let value = payload[pos + 4..pos + pair_len].to_vec();
        pairs.push((id, value));
        pos += pair_len;
    }
    Ok(pairs)
}
