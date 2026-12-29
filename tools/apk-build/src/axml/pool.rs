use super::*;

fn push_len8(buf: &mut Vec<u8>, value: usize) {
    if value < 0x80 {
        buf.push(value as u8);
    } else {
        debug_assert!(
            value < 0x8000,
            "string length {value} exceeds the UTF-8 pool varint"
        );
        buf.push(0x80 | ((value >> 8) as u8));
        buf.push((value & 0xff) as u8);
    }
}

fn push_len16(buf: &mut Vec<u8>, value: usize) {
    if value < 0x8000 {
        buf.extend_from_slice(&(value as u16).to_le_bytes());
    } else {
        buf.extend_from_slice(&(0x8000u16 | ((value >> 16) as u16)).to_le_bytes());
        buf.extend_from_slice(&((value & 0xffff) as u16).to_le_bytes());
    }
}

fn read_len8(buf: &[u8], at: usize) -> Result<(usize, usize)> {
    let first = *buf
        .get(at)
        .ok_or_else(|| truncated("a UTF-8 string length"))?;
    if first & 0x80 != 0 {
        let second = *buf
            .get(at + 1)
            .ok_or_else(|| truncated("a UTF-8 string length"))?;
        Ok(((((first & 0x7f) as usize) << 8) | second as usize, at + 2))
    } else {
        Ok((first as usize, at + 1))
    }
}

fn read_len16(buf: &[u8], at: usize) -> Result<(usize, usize)> {
    let first = read_u16(buf, at)?;
    if first & 0x8000 != 0 {
        let second = read_u16(buf, at + 2)?;
        Ok((
            (((first & 0x7fff) as usize) << 16) | second as usize,
            at + 4,
        ))
    } else {
        Ok((first as usize, at + 2))
    }
}

/// The single string pool of a binary XML document.
///
/// Rebuilding preserves the original encoding (UTF-8 vs UTF-16) but always
/// clears `SORTED_FLAG`, because appended strings are not sorted.
#[derive(Debug, Clone)]
pub(super) struct StringPool {
    utf8: bool,
    flags: u32,
    pub(super) strings: Vec<String>,
}

impl StringPool {
    pub(super) fn parse(chunk: &[u8]) -> Result<Self> {
        let kind = read_u16(chunk, 0)?;
        if kind != RES_STRING_POOL_TYPE {
            bail!("expected a string pool chunk, got chunk type {kind:#06x}");
        }
        let header_size = read_u16(chunk, 2)? as usize;
        let size = read_u32(chunk, 4)? as usize;
        if header_size != 28 {
            bail!("unexpected string pool header size {header_size}");
        }
        if size != chunk.len() {
            bail!(
                "string pool chunk size {size} does not match its bytes ({})",
                chunk.len()
            );
        }
        let count = read_u32(chunk, 8)? as usize;
        let styles = read_u32(chunk, 12)?;
        let flags = read_u32(chunk, 16)?;
        let strings_start = read_u32(chunk, 20)? as usize;
        let styles_start = read_u32(chunk, 24)?;
        if styles != 0 || styles_start != 0 {
            bail!(
                "styled string pools are not supported (styles={styles}, styles_start={styles_start})"
            );
        }
        let table_end = 28usize
            .checked_add(count * 4)
            .ok_or_else(|| anyhow::anyhow!("string pool offset table overflow"))?;
        if table_end > chunk.len() {
            bail!("string pool offset table extends past the chunk");
        }
        if strings_start > chunk.len() {
            bail!("string pool strings start past the chunk");
        }
        let utf8 = flags & 0x100 != 0;
        let mut strings = Vec::with_capacity(count);
        for index in 0..count {
            let offset = read_u32(chunk, 28 + index * 4)? as usize;
            let at = strings_start
                .checked_add(offset)
                .ok_or_else(|| anyhow::anyhow!("string pool offset overflow"))?;
            if at >= chunk.len() {
                bail!("string {index} starts at {at}, past the chunk end");
            }
            if utf8 {
                let (_units, at) = read_len8(chunk, at)?;
                let (length, at) = read_len8(chunk, at)?;
                let bytes = chunk
                    .get(at..at + length)
                    .ok_or_else(|| truncated("a UTF-8 string"))?;
                strings.push(
                    std::str::from_utf8(bytes)
                        .map_err(|err| anyhow::anyhow!("string {index} is not UTF-8: {err}"))?
                        .to_string(),
                );
            } else {
                let (units, at) = read_len16(chunk, at)?;
                let bytes = chunk
                    .get(at..at + units * 2)
                    .ok_or_else(|| truncated("a UTF-16 string"))?;
                let units: Vec<u16> = bytes
                    .chunks_exact(2)
                    .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                    .collect();
                strings.push(
                    String::from_utf16(&units)
                        .map_err(|err| anyhow::anyhow!("string {index} is not UTF-16: {err}"))?,
                );
            }
        }
        Ok(Self {
            utf8,
            flags,
            strings,
        })
    }

    pub(super) fn add(&mut self, value: &str) -> usize {
        if let Some(index) = self.strings.iter().position(|existing| existing == value) {
            return index;
        }
        self.strings.push(value.to_string());
        self.strings.len() - 1
    }

    pub(super) fn get(&self, index: u32) -> Result<&str> {
        self.strings
            .get(index as usize)
            .map(String::as_str)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "string pool index {index} out of range ({} strings)",
                    self.strings.len()
                )
            })
    }

    pub(super) fn encode(&self) -> Vec<u8> {
        let mut offsets = Vec::with_capacity(self.strings.len());
        let mut data: Vec<u8> = Vec::new();
        for value in &self.strings {
            offsets.push(data.len() as u32);
            if self.utf8 {
                let units = value.encode_utf16().count();
                let bytes = value.as_bytes();
                push_len8(&mut data, units);
                push_len8(&mut data, bytes.len());
                data.extend_from_slice(bytes);
                data.push(0);
            } else {
                let units: Vec<u16> = value.encode_utf16().collect();
                push_len16(&mut data, units.len());
                for unit in units {
                    data.extend_from_slice(&unit.to_le_bytes());
                }
                data.extend_from_slice(&[0, 0]);
            }
        }
        while data.len() % 4 != 0 {
            data.push(0);
        }
        let strings_start = 28 + 4 * self.strings.len();
        let mut out = Vec::with_capacity(strings_start + data.len());
        out.extend_from_slice(&RES_STRING_POOL_TYPE.to_le_bytes());
        out.extend_from_slice(&28u16.to_le_bytes());
        out.extend_from_slice(&((strings_start + data.len()) as u32).to_le_bytes());
        out.extend_from_slice(&(self.strings.len() as u32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // style count
        out.extend_from_slice(&(self.flags & !1).to_le_bytes());
        out.extend_from_slice(&(strings_start as u32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // styles start
        for offset in offsets {
            out.extend_from_slice(&offset.to_le_bytes());
        }
        out.extend_from_slice(&data);
        out
    }
}
