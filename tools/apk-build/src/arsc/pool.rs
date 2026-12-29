use super::*;

/// The single global string pool.
pub(super) fn global_pool<'a>(chunks: &'a [(u16, Vec<u8>)]) -> Result<&'a [u8]> {
    let mut found = None;
    for (typ, bytes) in chunks {
        if *typ == RES_STRING_POOL_TYPE {
            if found.replace(bytes.as_slice()).is_some() {
                bail!("resources.arsc has more than one top-level string pool");
            }
        }
    }
    found.context("resources.arsc has no global string pool")
}

/// Derive the resource type name from a zip member path (`res/xml/foo.xml` -> `xml`).
pub(super) fn file_type_name(path: &str) -> Result<&str> {
    let mut parts = path.split('/');
    match (parts.next(), parts.next(), parts.next()) {
        (Some("res"), Some(ty), Some(name)) if !ty.is_empty() && !name.is_empty() => Ok(ty),
        _ => bail!("file resource path {path:?} must look like res/<type>/<name>"),
    }
}

pub(super) struct Pool<'a> {
    pub(super) bytes: &'a [u8],
    pub(super) count: u32,
    styles: u32,
    pub(super) flags: u32,
    start: usize,
    style_start: usize,
}

impl<'a> Pool<'a> {
    pub(super) fn parse(bytes: &'a [u8]) -> Result<Self> {
        if bytes.len() < 28 {
            bail!("string pool is too short: {} bytes", bytes.len());
        }
        let kind = u16_at(bytes, 0)?;
        if kind != RES_STRING_POOL_TYPE {
            bail!("chunk is not a string pool: type {kind:#06x}");
        }
        let header_size = u16_at(bytes, 2)? as usize;
        if header_size != 28 {
            bail!("unsupported string pool header size {header_size} (expected 28)");
        }
        let size = u32_at(bytes, 4)? as usize;
        if size != bytes.len() {
            bail!(
                "string pool declares {size} bytes but chunk has {}",
                bytes.len()
            );
        }
        let count = u32_at(bytes, 8)?;
        let styles = u32_at(bytes, 12)?;
        let flags = u32_at(bytes, 16)?;
        let start = u32_at(bytes, 20)? as usize;
        let style_start = u32_at(bytes, 24)? as usize;
        let offsets_end = 28usize
            .checked_add(count as usize * 4)
            .and_then(|value| value.checked_add(styles as usize * 4))
            .context("string pool offset table overflows usize")?;
        if offsets_end > bytes.len() {
            bail!(
                "string pool offset table overruns the chunk ({count} strings, {styles} styles, \
                 {} bytes)",
                bytes.len()
            );
        }
        if start < 28 + count as usize * 4 || start > bytes.len() {
            bail!(
                "string pool data start {start} out of range ({} bytes, {count} strings)",
                bytes.len()
            );
        }
        if styles > 0 && (style_start < start || style_start > bytes.len()) {
            bail!(
                "string pool style start {style_start} out of range (data start {start}, {} bytes)",
                bytes.len()
            );
        }
        Ok(Self {
            bytes,
            count,
            styles,
            flags,
            start,
            style_start,
        })
    }

    /// Decode string `index`. Invalid UTF-8/UTF-16 is replaced rather than
    /// rejected: real tables (fixtures included) contain lone surrogates that
    /// Android tolerates, and path comparisons are byte-meaningful for ASCII.
    pub(super) fn string(&self, index: u32) -> Result<String> {
        if index >= self.count {
            bail!(
                "string index {index} out of range (pool has {} strings)",
                self.count
            );
        }
        let offset = u32_at(self.bytes, 28 + index as usize * 4)? as usize;
        let mut pos = self
            .start
            .checked_add(offset)
            .context("string data offset overflows usize")?;
        if self.flags & 0x100 != 0 {
            let (_, next) = read_length8(self.bytes, pos)?;
            pos = next;
            let (length, next) = read_length8(self.bytes, pos)?;
            pos = next;
            let end = pos
                .checked_add(length as usize)
                .context("string length overflows usize")?;
            let content = self
                .bytes
                .get(pos..end)
                .context("UTF-8 string data out of range")?;
            Ok(String::from_utf8_lossy(content).into_owned())
        } else {
            let (units, next) = read_length16(self.bytes, pos)?;
            pos = next;
            let end = pos
                .checked_add(units as usize * 2)
                .context("string length overflows usize")?;
            let content = self
                .bytes
                .get(pos..end)
                .context("UTF-16 string data out of range")?;
            let units: Vec<u16> = content
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            Ok(String::from_utf16_lossy(&units))
        }
    }
}

fn read_length8(buf: &[u8], pos: usize) -> Result<(u32, usize)> {
    let first = *buf.get(pos).with_context(|| {
        format!(
            "string length byte out of range at {pos} (len {})",
            buf.len()
        )
    })? as u32;
    if first & 0x80 == 0 {
        Ok((first, pos + 1))
    } else {
        let second = *buf.get(pos + 1).context("truncated 2-byte string length")? as u32;
        Ok((((first & 0x7F) << 8) | second, pos + 2))
    }
}

fn read_length16(buf: &[u8], pos: usize) -> Result<(u32, usize)> {
    let first = u16_at(buf, pos)? as u32;
    if first & 0x8000 == 0 {
        Ok((first, pos + 2))
    } else {
        let second = u16_at(buf, pos + 2)? as u32;
        Ok((((first & 0x7FFF) << 16) | second, pos + 4))
    }
}

/// Append one string to a string pool exactly like the reference
/// `append_string` (single-byte lengths, strings area grows by one 4-byte
/// offset, `SORTED_FLAG` cleared). Returns the new chunk and the string index.
pub(super) fn append_pool_string(pool: &[u8], value: &str) -> Result<(Vec<u8>, u32)> {
    let parsed = Pool::parse(pool)?;
    let strings_end = if parsed.style_start != 0 {
        parsed.style_start
    } else {
        pool.len()
    };
    if strings_end < parsed.start || strings_end > pool.len() {
        bail!(
            "string pool strings area {}..{strings_end} is inconsistent (data start {})",
            parsed.start,
            parsed.start
        );
    }
    let original = &pool[parsed.start..strings_end];
    let offsets_end = 28 + parsed.count as usize * 4;
    let offsets = pool
        .get(28..offsets_end)
        .context("string pool offset table out of range")?;
    let style_offsets = pool
        .get(offsets_end..parsed.start)
        .context("string pool style-offset table out of range")?;
    if style_offsets.len() != parsed.styles as usize * 4 {
        bail!(
            "string pool style-offset table has {} bytes, expected {} (styles {})",
            style_offsets.len(),
            parsed.styles as usize * 4,
            parsed.styles
        );
    }

    let utf8 = parsed.flags & 0x100 != 0;
    let encoded: Vec<u8> = if utf8 {
        value.as_bytes().to_vec()
    } else {
        value.encode_utf16().flat_map(u16::to_le_bytes).collect()
    };
    let units = value.encode_utf16().count();
    // The reference implementation always writes one-byte lengths.
    if encoded.len() >= 128 || units >= 128 {
        bail!(
            "cannot append string {value:?}: reference string-pool format requires fewer than \
             128 UTF-16 units and bytes (have {units} units, {} bytes)",
            encoded.len()
        );
    }
    let mut extra = Vec::with_capacity(encoded.len() + 5);
    if utf8 {
        extra.push(units as u8);
        extra.push(encoded.len() as u8);
        extra.extend_from_slice(&encoded);
        extra.push(0);
    } else {
        extra.extend_from_slice(&(units as u16).to_le_bytes());
        extra.extend_from_slice(&encoded);
        extra.extend_from_slice(&[0, 0]);
    }
    let mut strings = original.to_vec();
    strings.extend_from_slice(&extra);
    while strings.len() % 4 != 0 {
        strings.push(0);
    }

    let new_start = parsed.start + 4;
    let new_styles = if parsed.styles != 0 {
        new_start + strings.len()
    } else {
        0
    };
    let style_data: &[u8] = if parsed.styles != 0 {
        pool.get(parsed.style_start..)
            .context("string pool style data out of range")?
    } else {
        &[]
    };
    let size = new_start
        .checked_add(strings.len())
        .and_then(|value| value.checked_add(style_data.len()))
        .filter(|size| *size <= u32::MAX as usize)
        .context("string pool would exceed 4 GiB")?;

    let mut out = Vec::with_capacity(size);
    out.extend_from_slice(&RES_STRING_POOL_TYPE.to_le_bytes());
    out.extend_from_slice(&28u16.to_le_bytes());
    out.extend_from_slice(&(size as u32).to_le_bytes());
    out.extend_from_slice(&(parsed.count + 1).to_le_bytes());
    out.extend_from_slice(&parsed.styles.to_le_bytes());
    out.extend_from_slice(&(parsed.flags & !1).to_le_bytes());
    out.extend_from_slice(&(new_start as u32).to_le_bytes());
    out.extend_from_slice(&(new_styles as u32).to_le_bytes());
    out.extend_from_slice(offsets);
    out.extend_from_slice(&(original.len() as u32).to_le_bytes());
    out.extend_from_slice(style_offsets);
    out.extend_from_slice(&strings);
    out.extend_from_slice(style_data);
    Ok((out, parsed.count))
}
