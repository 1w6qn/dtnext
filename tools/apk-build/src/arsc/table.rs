use super::*;

pub(super) fn split_table(raw: &[u8]) -> Result<(Vec<u8>, Vec<(u16, Vec<u8>)>)> {
    if raw.len() < 12 {
        bail!("resources.arsc is too short: {} bytes", raw.len());
    }
    let kind = u16_at(raw, 0)?;
    if kind != RES_TABLE_TYPE {
        bail!("not a resource table: chunk type {kind:#06x}, expected {RES_TABLE_TYPE:#06x}");
    }
    let header_size = u16_at(raw, 2)? as usize;
    let total = u32_at(raw, 4)? as usize;
    if total != raw.len() {
        bail!(
            "resource table declares {total} bytes but has {} (truncated or trailing data)",
            raw.len()
        );
    }
    if header_size < 8 || header_size > raw.len() {
        bail!(
            "resource table header size {header_size} out of range ({} bytes)",
            raw.len()
        );
    }
    let mut chunks = Vec::new();
    let mut pos = header_size;
    while pos < raw.len() {
        let typ = u16_at(raw, pos)?;
        let chunk_header = u16_at(raw, pos + 2)? as usize;
        let size = u32_at(raw, pos + 4)? as usize;
        if size < chunk_header || size == 0 || pos + size > raw.len() {
            bail!(
                "invalid top-level chunk at {pos}: type {typ:#06x} header {chunk_header} \
                 size {size} (table length {})",
                raw.len()
            );
        }
        chunks.push((typ, raw[pos..pos + size].to_vec()));
        pos += size;
    }
    if pos != raw.len() {
        bail!("top-level chunks do not tile resources.arsc exactly");
    }
    Ok((raw[..header_size].to_vec(), chunks))
}

pub(super) fn join_table(mut header: Vec<u8>, chunks: &[(u16, Vec<u8>)]) -> Result<Vec<u8>> {
    let body: usize = chunks.iter().map(|(_, bytes)| bytes.len()).sum();
    let total = header
        .len()
        .checked_add(body)
        .filter(|total| *total <= u32::MAX as usize)
        .context("resource table would exceed 4 GiB")?;
    write_u32_at(&mut header, 4, total as u32)?;
    let mut out = header;
    out.reserve(body);
    for (_, bytes) in chunks {
        out.extend_from_slice(bytes);
    }
    Ok(out)
}

pub(super) fn subchunks(package: &[u8]) -> Result<Vec<(usize, u16, usize)>> {
    if package.len() < 8 {
        bail!("package chunk is too short: {} bytes", package.len());
    }
    let header_size = u16_at(package, 2)? as usize;
    if header_size < 8 || header_size > package.len() {
        bail!(
            "package header size {header_size} out of range ({} bytes)",
            package.len()
        );
    }
    let mut out = Vec::new();
    let mut pos = header_size;
    while pos < package.len() {
        let typ = u16_at(package, pos)?;
        let chunk_header = u16_at(package, pos + 2)? as usize;
        let size = u32_at(package, pos + 4)? as usize;
        if size < chunk_header || size == 0 || pos + size > package.len() {
            bail!(
                "invalid package sub-chunk at {pos}: type {typ:#06x} header {chunk_header} \
                 size {size} (package length {})",
                package.len()
            );
        }
        out.push((pos, typ, size));
        pos += size;
    }
    if pos != package.len() {
        bail!("package sub-chunks do not tile the package chunk exactly");
    }
    Ok(out)
}

pub(super) fn package_id(package: &[u8]) -> Result<u32> {
    if package.len() < 12 {
        bail!("package chunk is too short: {} bytes", package.len());
    }
    u32_at(package, 8)
}

pub(super) fn package_name(package: &[u8]) -> Result<String> {
    let field = package
        .get(12..12 + 256)
        .context("package chunk is too short for its 128-unit name field")?;
    let mut units = Vec::new();
    for chunk in field.chunks_exact(2) {
        let unit = u16::from_le_bytes([chunk[0], chunk[1]]);
        if unit == 0 {
            break;
        }
        units.push(unit);
    }
    String::from_utf16(&units).context("package name is not valid UTF-16")
}

pub(super) fn type_id(chunk: &[u8]) -> Result<u8> {
    chunk
        .get(8)
        .copied()
        .context("type chunk is too short for its id")
}

/// Fail closed when a type chunk uses a layout the reference does not support.
pub(super) fn ensure_supported_type_chunk(chunk: &[u8], what: &str) -> Result<()> {
    let flags = *chunk
        .get(9)
        .with_context(|| format!("{what}: type chunk is too short for its flags byte"))?;
    if flags & TYPE_FLAG_MASK != 0 {
        let names = match flags & TYPE_FLAG_MASK {
            FLAG_SPARSE => "FLAG_SPARSE",
            FLAG_OFFSET16 => "FLAG_OFFSET16",
            _ => "FLAG_SPARSE|FLAG_OFFSET16",
        };
        bail!(
            "{what}: type chunk uses {names} (flags 0x{flags:02x}); entry offsets are not dense \
             32-bit values, so the reference implementation's byte layout cannot be reproduced \
             (failing closed instead of guessing)"
        );
    }
    Ok(())
}

pub(super) fn check_offset_table(
    chunk: &[u8],
    header_size: usize,
    count: u32,
    chunk_size: usize,
) -> Result<()> {
    if header_size < 20 || header_size > chunk_size {
        bail!("type chunk header size {header_size} out of range (chunk size {chunk_size})");
    }
    let end = header_size
        .checked_add(count as usize * 4)
        .context("entry count overflows usize")?;
    if end > chunk.len() {
        bail!(
            "type chunk offset table ({count} entries at {header_size}) overruns the chunk \
             ({} bytes)",
            chunk.len()
        );
    }
    Ok(())
}

/// Resolve one dense entry offset to the absolute offset of its `Res_value`.
///
/// Returns `None` for the `NO_ENTRY` sentinel and for complex (bag) entries,
/// matching the reference implementation which skips them.
pub(super) fn entry_value_offset(chunk: &[u8], entries_start: usize, offset: u32) -> Result<Option<usize>> {
    if offset == NO_ENTRY {
        return Ok(None);
    }
    let entry = entries_start
        .checked_add(offset as usize)
        .context("entry offset overflows usize")?;
    if entry + 4 > chunk.len() {
        bail!(
            "entry offset {offset} resolves to {entry}, beyond the type chunk ({} bytes)",
            chunk.len()
        );
    }
    let entry_size = u16_at(chunk, entry)? as usize;
    let flags = u16_at(chunk, entry + 2)?;
    if flags & 1 != 0 {
        return Ok(None);
    }
    let value = entry
        .checked_add(entry_size)
        .context("entry size overflows usize")?;
    if value + 8 > chunk.len() {
        bail!(
            "Res_value for entry at {entry} overruns the type chunk ({} bytes)",
            chunk.len()
        );
    }
    Ok(Some(value))
}
