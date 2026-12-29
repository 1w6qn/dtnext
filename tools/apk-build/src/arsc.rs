//! Reference implementation: LocalArk `tools/packaging/append_raw_certificate.py`
//! (GPL-3.0).
//! * `FLAG_SPARSE` (0x01 in the type chunk's `flags` byte at +9) renumbers
//!   entries; the reference asserts it is 0 (fail closed instead of guessing).
//! * `FLAG_OFFSET16` (0x02) stores 16-bit entry offsets.
//! * Existing resource ids must not shift: new ids are
//!   `(package_id << 24) | (type_id << 16) | entry_index` where `entry_index`
//!   is the previous `entryCount`.

mod package;
mod pool;
mod table;

use package::add_to_package;
use pool::{append_pool_string, file_type_name, global_pool, Pool};
use table::{
    check_offset_table, ensure_supported_type_chunk, entry_value_offset, join_table, package_id,
    package_name, split_table, subchunks, type_id,
};

use anyhow::{bail, Context, Result};

pub const RES_TABLE_TYPE: u16 = 0x0002;
pub const RES_STRING_POOL_TYPE: u16 = 0x0001;
pub const RES_TABLE_PACKAGE_TYPE: u16 = 0x0200;
pub const RES_TABLE_TYPE_SPEC_TYPE: u16 = 0x0202;
pub const RES_TABLE_TYPE_TYPE: u16 = 0x0201;

const TYPE_STRING: u8 = 0x03;
/// Sentinel entry offset (`NO_ENTRY`).
const NO_ENTRY: u32 = 0xFFFF_FFFF;
/// `ResTable_type::FLAG_SPARSE`: entries are index/offset pairs.
const FLAG_SPARSE: u8 = 0x01;
/// `ResTable_type::FLAG_OFFSET16`: dense offsets are 16-bit, in 4-byte units.
const FLAG_OFFSET16: u8 = 0x02;
/// Both layout-changing flags; the reference implementation supports neither.
const TYPE_FLAG_MASK: u8 = FLAG_SPARSE | FLAG_OFFSET16;

/// `ResTable_package` is the only header size the reference implementation
/// supports (its type/key string offsets are at +268/+276).
const PACKAGE_HEADER_SIZE: usize = 288;

pub fn package_names(raw: &[u8]) -> Result<Vec<String>> {
    let (_, chunks) = split_table(raw)?;
    let mut names = Vec::new();
    for (typ, bytes) in &chunks {
        if *typ == RES_TABLE_PACKAGE_TYPE {
            names.push(package_name(bytes)?);
        }
    }
    Ok(names)
}

pub fn rename_package(raw: &[u8], old: &str, new: &str) -> Result<Vec<u8>> {
    let (header, mut chunks) = split_table(raw)?;
    if new.contains('\0') {
        bail!("new package name must not contain NUL: {new:?}");
    }
    let replacement: Vec<u8> = new.encode_utf16().flat_map(u16::to_le_bytes).collect();
    // The reference implementation asserts `len(replacement) < 256`.
    if replacement.len() >= 256 {
        bail!(
            "new package name {new:?} is too long: {} bytes of UTF-16, the 128-unit field \
             accepts at most 255 bytes",
            replacement.len()
        );
    }
    let mut changed = 0usize;
    for (typ, bytes) in &mut chunks {
        if *typ != RES_TABLE_PACKAGE_TYPE {
            continue;
        }
        if package_name(bytes)? == old {
            let field = bytes
                .get_mut(12..12 + 256)
                .context("package chunk is too short for its 128-unit name field")?;
            field.fill(0);
            field[..replacement.len()].copy_from_slice(&replacement);
            changed += 1;
        }
    }
    if changed != 1 {
        bail!("expected exactly one package named {old:?}, found {changed}");
    }
    join_table(header, &chunks)
}

/// Resolve a file path (`res/xml/network_security_config.xml`) to its resource id.
pub fn find_file_resource(raw: &[u8], path: &str) -> Result<Option<u32>> {
    let (_, chunks) = split_table(raw)?;
    let pool = Pool::parse(global_pool(&chunks)?)?;
    let mut target = None;
    for index in 0..pool.count {
        if pool.string(index)? == path {
            target = Some(index);
            break;
        }
    }
    let Some(target) = target else {
        return Ok(None);
    };

    for (typ, bytes) in &chunks {
        if *typ != RES_TABLE_PACKAGE_TYPE {
            continue;
        }
        let package_id = package_id(bytes)?;
        for (pos, sub_type, size) in subchunks(bytes)? {
            if sub_type != RES_TABLE_TYPE_TYPE {
                continue;
            }
            let chunk = &bytes[pos..pos + size];
            ensure_supported_type_chunk(chunk, "find_file_resource")?;
            let type_id = type_id(chunk)?;
            let count = u32_at(chunk, 12)?;
            let entries_start = u32_at(chunk, 16)? as usize;
            let header_size = u16_at(chunk, 2)? as usize;
            check_offset_table(chunk, header_size, count, size)?;
            for index in 0..count {
                let offset = u32_at(chunk, header_size + index as usize * 4)?;
                let Some(value) = entry_value_offset(chunk, entries_start, offset)? else {
                    continue;
                };
                if chunk[value + 3] == TYPE_STRING && u32_at(chunk, value + 4)? == target {
                    return Ok(Some((package_id << 24) | ((type_id as u32) << 16) | index));
                }
            }
        }
    }
    Ok(None)
}

pub fn add_file_resource(raw: &[u8], path: &str, key_name: &str) -> Result<(Vec<u8>, u32)> {
    let type_name = file_type_name(path)?;
    let (header, mut chunks) = split_table(raw)?;

    let mut pool_index = None;
    for (index, (typ, _)) in chunks.iter().enumerate() {
        if *typ == RES_STRING_POOL_TYPE {
            if pool_index.replace(index).is_some() {
                bail!("resources.arsc has more than one top-level string pool");
            }
        }
    }
    let pool_index = pool_index.context("resources.arsc has no global string pool")?;
    let (new_pool, file_index) = append_pool_string(&chunks[pool_index].1, path)?;
    chunks[pool_index].1 = new_pool;

    let mut resource_id = None;
    for (typ, bytes) in &mut chunks {
        if *typ != RES_TABLE_PACKAGE_TYPE {
            continue;
        }
        if package_id(bytes)? != 0x7f {
            continue;
        }
        let (new_package, id) = add_to_package(bytes, type_name, key_name, file_index)?;
        *bytes = new_package;
        resource_id = Some(id);
    }
    let resource_id = resource_id.with_context(|| {
        format!(
            "cannot add {path:?}: no package with id 0x7f (the reference implementation only \
             extends the application package)"
        )
    })?;
    Ok((join_table(header, &chunks)?, resource_id))
}

pub fn redirect_file_resource(
    raw: &[u8],
    old_path: &str,
    new_path: &str,
) -> Result<(Vec<u8>, u32)> {
    let (header, mut chunks) = split_table(raw)?;

    let mut old_index = None;
    let mut new_index = None;
    for (typ, bytes) in &mut chunks {
        if *typ != RES_STRING_POOL_TYPE {
            continue;
        }
        let pool = Pool::parse(bytes)?;
        let mut found = None;
        for index in 0..pool.count {
            if pool.string(index)? == old_path {
                found = Some(index);
                break;
            }
        }
        let found = found.with_context(|| {
            format!("path {old_path:?} is not present in the global string pool")
        })?;
        old_index = Some(found);
        let (new_pool, index) = append_pool_string(bytes, new_path)?;
        *bytes = new_pool;
        new_index = Some(index);
    }
    let old_index = old_index.context("resources.arsc has no global string pool")?;
    let new_index = new_index.context("resources.arsc has no global string pool")?;

    let mut changed = 0u32;
    let mut changed_id = None;
    for (typ, bytes) in &mut chunks {
        if *typ != RES_TABLE_PACKAGE_TYPE {
            continue;
        }
        let package_id = package_id(bytes)?;
        for (pos, sub_type, size) in subchunks(bytes)? {
            if sub_type != RES_TABLE_TYPE_TYPE {
                continue;
            }
            let chunk = &mut bytes[pos..pos + size];
            ensure_supported_type_chunk(chunk, "redirect_file_resource")?;
            let type_id = type_id(chunk)?;
            let count = u32_at(chunk, 12)?;
            let entries_start = u32_at(chunk, 16)? as usize;
            let header_size = u16_at(chunk, 2)? as usize;
            check_offset_table(chunk, header_size, count, size)?;
            for index in 0..count {
                let offset = u32_at(chunk, header_size + index as usize * 4)?;
                let Some(value) = entry_value_offset(chunk, entries_start, offset)? else {
                    continue;
                };
                if chunk[value + 3] == TYPE_STRING && u32_at(chunk, value + 4)? == old_index {
                    write_u32_at(chunk, value + 4, new_index)?;
                    changed += 1;
                    changed_id = Some((package_id << 24) | ((type_id as u32) << 16) | index);
                }
            }
        }
    }
    if changed != 1 {
        bail!("expected exactly one file entry pointing at {old_path:?}, rewrote {changed}");
    }
    let changed_id = changed_id.context(
        "internal error: a file entry was rewritten but its resource id was not recorded",
    )?;
    Ok((join_table(header, &chunks)?, changed_id))
}

pub fn file_resource_path(raw: &[u8], resource_id: u32) -> Result<Option<String>> {
    let package_wanted = resource_id >> 24;
    let type_wanted = ((resource_id >> 16) & 0xFF) as u8;
    let entry_wanted = resource_id & 0xFFFF;

    let (_, chunks) = split_table(raw)?;
    let pool = Pool::parse(global_pool(&chunks)?)?;
    for (typ, bytes) in &chunks {
        if *typ != RES_TABLE_PACKAGE_TYPE {
            continue;
        }
        if package_id(bytes)? != package_wanted {
            continue;
        }
        for (pos, sub_type, size) in subchunks(bytes)? {
            if sub_type != RES_TABLE_TYPE_TYPE {
                continue;
            }
            let chunk = &bytes[pos..pos + size];
            if type_id(chunk)? != type_wanted {
                continue;
            }
            ensure_supported_type_chunk(chunk, "file_resource_path")?;
            let count = u32_at(chunk, 12)?;
            if entry_wanted >= count {
                continue;
            }
            let entries_start = u32_at(chunk, 16)? as usize;
            let header_size = u16_at(chunk, 2)? as usize;
            check_offset_table(chunk, header_size, count, size)?;
            let offset = u32_at(chunk, header_size + entry_wanted as usize * 4)?;
            let Some(value) = entry_value_offset(chunk, entries_start, offset)? else {
                continue;
            };
            if chunk[value + 3] == TYPE_STRING {
                return Ok(Some(pool.string(u32_at(chunk, value + 4)?)?));
            }
            return Ok(None);
        }
    }
    Ok(None)
}

pub fn describe(raw: &[u8]) -> Result<TableSummary> {
    let (_, chunks) = split_table(raw)?;
    let mut summary = TableSummary::default();
    for (typ, bytes) in &chunks {
        match *typ {
            RES_STRING_POOL_TYPE => {
                let pool = Pool::parse(bytes)?;
                summary.global_strings = summary.global_strings.saturating_add(pool.count);
            }
            RES_TABLE_PACKAGE_TYPE => {
                summary.packages.push(package_name(bytes)?);
                for (_, sub_type, _) in subchunks(bytes)? {
                    match sub_type {
                        RES_TABLE_TYPE_SPEC_TYPE => summary.type_specs += 1,
                        RES_TABLE_TYPE_TYPE => summary.type_chunks += 1,
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    Ok(summary)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TableSummary {
    pub packages: Vec<String>,
    pub global_strings: u32,
    pub type_specs: u32,
    pub type_chunks: u32,
}

fn u16_at(buf: &[u8], offset: usize) -> Result<u16> {
    let bytes = buf
        .get(offset..offset + 2)
        .with_context(|| format!("truncated u16 at offset {offset} (length {})", buf.len()))?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn u32_at(buf: &[u8], offset: usize) -> Result<u32> {
    let bytes = buf
        .get(offset..offset + 4)
        .with_context(|| format!("truncated u32 at offset {offset} (length {})", buf.len()))?;
    Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn write_u32_at(buf: &mut [u8], offset: usize, value: u32) -> Result<()> {
    let length = buf.len();
    let bytes = buf
        .get_mut(offset..offset + 4)
        .with_context(|| format!("write u32 out of range at offset {offset} (length {length})"))?;
    bytes.copy_from_slice(&value.to_le_bytes());
    Ok(())
}
