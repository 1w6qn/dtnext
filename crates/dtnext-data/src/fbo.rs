pub(crate) fn word<const N: usize>(buf: &[u8], pos: usize) -> Option<[u8; N]> {
    buf.get(pos..)?.get(..N)?.try_into().ok()
}

pub(crate) fn u16le(buf: &[u8], pos: usize) -> Option<u16> {
    Some(u16::from_le_bytes(word(buf, pos)?))
}

pub(crate) fn u32le(buf: &[u8], pos: usize) -> Option<u32> {
    Some(u32::from_le_bytes(word(buf, pos)?))
}

pub(crate) fn vtable(buf: &[u8], table: usize) -> Option<&[u8]> {
    let displacement = i32::from_le_bytes(word(buf, table)?);
    let pos = match displacement.cmp(&0) {
        std::cmp::Ordering::Greater => table.checked_sub(displacement as usize)?,
        std::cmp::Ordering::Less => table.checked_add(displacement.unsigned_abs() as usize)?,
        std::cmp::Ordering::Equal => return None,
    };
    let size = usize::from(u16le(buf, pos)?);
    if size < 4 {
        return None;
    }
    buf.get(pos..)?.get(..size)
}

pub fn root_table(buf: &[u8]) -> Option<usize> {
    let root = usize::try_from(u32le(buf, 0)?).ok()?;
    if root < 4 {
        return None;
    }
    let size = usize::from(u16le(vtable(buf, root)?, 2)?);
    (size >= 4 && size <= buf.len().checked_sub(root)?).then_some(root)
}

pub fn field_pos(buf: &[u8], table: usize, slot: usize) -> Option<usize> {
    let entry = usize::from(u16le(vtable(buf, table)?, slot)?);
    if entry == 0 {
        return None;
    }
    table.checked_add(entry).filter(|&pos| pos < buf.len())
}

pub fn read_table(buf: &[u8], offset: usize) -> Option<usize> {
    offset
        .checked_add(u32le(buf, offset)? as usize)
        .filter(|&pos| pos < buf.len())
}

pub(crate) fn vector_layout(buf: &[u8], pos: usize, stride: usize) -> Option<(usize, usize)> {
    let len = u32le(buf, pos)? as usize;
    let start = pos + 4;
    let end = start.checked_add(len.checked_mul(stride)?)?;
    (end <= buf.len()).then_some((len, start))
}

pub fn read_vec(buf: &[u8], offset: usize) -> Option<(usize, usize)> {
    let pos = read_table(buf, offset)?;
    Some((u32le(buf, pos)? as usize, pos.checked_add(4)?))
}

/// 返回原始字符串。运行时要求合法 UTF-8，离线索引沿用替换无效字节的键编码。
pub fn string_bytes(buf: &[u8], offset: usize) -> Option<&[u8]> {
    let (len, start) = read_vec(buf, offset)?;
    buf.get(start..)?.get(..len)
}

pub fn read_int(buf: &[u8], pos: usize, width: u8) -> Option<i64> {
    Some(match width {
        1 => i8::from_le_bytes(word(buf, pos)?) as i64,
        2 => i16::from_le_bytes(word(buf, pos)?) as i64,
        4 => i32::from_le_bytes(word(buf, pos)?) as i64,
        8 => i64::from_le_bytes(word(buf, pos)?),
        _ => return None,
    })
}
