//! `resources.arsc` (ResTable) reader and editor.
//!
//! Chunk layout: `RES_TABLE_TYPE` (0x0002, header_size 12: `packageCount u32`)
//! followed by a global string pool (0x0001) and per-package `RES_TABLE_PACKAGE_TYPE`
//! (0x0200, header_size 288: `id u32` at +8, `name` 128 UTF-16 code units at
//! +12, `typeStrings u32` at +268, `keyStrings u32` at +276). Inside a package
//! come `RES_TABLE_TYPE_SPEC_TYPE` (0x0202, `id u8`, `res0 u8`, `typesCount u16`,
//! `entryCount u32`) and `RES_TABLE_TYPE_TYPE` (0x0201, `id u8`, `res0 u8`,
//! `res1 u16`, `entryCount u32`, `entriesStart u32`, `config` at +20), then
//! `RES_TABLE_ENTRY { u16 size; u16 flags; u32 key }` and a `Res_value`.
//!
//! Reference implementation: LocalArk `tools/packaging/append_raw_certificate.py`
//! (GPL-3.0). It appends one string to the global pool (path) and one to the
//! package key pool (key), extends the `raw` type spec/type entry counts and
//! rewrites exactly one file entry whose value points at the old path.
//!
//! Traps:
//! * `FLAG_SPARSE` (0x01 in the type chunk's `flags` byte at +9) renumbers
//!   entries; the reference asserts it is 0 (fail closed instead of guessing).
//! * `FLAG_OFFSET16` (0x02) stores 16-bit entry offsets.
//! * Only the default config entry must be rewritten; the reference asserts
//!   exactly one non-empty (`not any(config bytes)`) config.
//! * Existing resource ids must not shift: new ids are
//!   `(package_id << 24) | (type_id << 16) | entry_index` where `entry_index`
//!   is the previous `entryCount`.
//! * Package chunks are laid out as `header(288) + typeStrings + keyStrings +
//!   specs/types`; appending a key string shifts the `typeStrings` chunk? No:
//!   typeStrings comes first and keeps its start; only offsets after the key
//!   pool (`type_offset`/`key_offset` fields in the header) need no change, but
//!   the package chunk size must be updated.
//!
//! Return values: [`add_file_resource`] returns the newly assigned id;
//! [`redirect_file_resource`] returns the id of the rewritten entry (the id is
//! unchanged, only its value/path moves), which is what a build report records
//! as the network-security-config resource id.
//!
//! Everything is byte-oriented: inputs are borrowed and never mutated, failures
//! return `Err` before any bytes are handed back, and all offsets are
//! bounds-checked so corrupt input cannot panic.

use anyhow::{bail, Context, Result};

/// `RES_TABLE_TYPE`.
pub const RES_TABLE_TYPE: u16 = 0x0002;
/// `RES_STRING_POOL_TYPE`.
pub const RES_STRING_POOL_TYPE: u16 = 0x0001;
/// `RES_TABLE_PACKAGE_TYPE`.
pub const RES_TABLE_PACKAGE_TYPE: u16 = 0x0200;
/// `RES_TABLE_TYPE_SPEC_TYPE`.
pub const RES_TABLE_TYPE_SPEC_TYPE: u16 = 0x0202;
/// `RES_TABLE_TYPE_TYPE`.
pub const RES_TABLE_TYPE_TYPE: u16 = 0x0201;

/// `Res_value::TYPE_STRING`: the value is an index into the global string pool.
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

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// List the package names declared by the table (usually one, `com.hypergryph.arknights`).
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

/// Rewrite the package name field (128 UTF-16 code units, NUL padded).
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

/// Append a new file resource under an existing file-typed resource type.
///
/// `path` is the zip member name (`res/raw/arklocal_ca.pem`); the type segment
/// (`raw` / `xml`) selects the type spec to extend. Returns the new table and
/// the resource id assigned to the new entry.
pub fn add_file_resource(raw: &[u8], path: &str, key_name: &str) -> Result<(Vec<u8>, u32)> {
    let type_name = file_type_name(path)?;
    let (header, mut chunks) = split_table(raw)?;

    // 1. Append the path to the single global string pool.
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

    // 2. Extend every package with id 0x7f (the application package; the
    //    reference implementation skips all other ids).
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

/// Point an existing file resource at a different path (adds the new path string).
pub fn redirect_file_resource(
    raw: &[u8],
    old_path: &str,
    new_path: &str,
) -> Result<(Vec<u8>, u32)> {
    let (header, mut chunks) = split_table(raw)?;

    // 1. Append the new path to every top-level string pool and remember the
    //    index of the old path there.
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

    // 2. Rewrite every file entry in every package that points at the old path.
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

/// Read back the file path of a `TYPE_STRING` file entry, for verification.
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

/// Count packages/chunks, used by the verifier for structural sanity.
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

/// Structural summary of a resource table.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TableSummary {
    pub packages: Vec<String>,
    pub global_strings: u32,
    pub type_specs: u32,
    pub type_chunks: u32,
}

// ---------------------------------------------------------------------------
// Table / chunk scaffolding
// ---------------------------------------------------------------------------

/// Split a resource table into its header bytes and owned top-level chunks.
fn split_table(raw: &[u8]) -> Result<(Vec<u8>, Vec<(u16, Vec<u8>)>)> {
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

/// Reassemble a table, updating the table header's total-size field.
fn join_table(mut header: Vec<u8>, chunks: &[(u16, Vec<u8>)]) -> Result<Vec<u8>> {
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

/// Positions/types/sizes of a package's sub-chunks.
fn subchunks(package: &[u8]) -> Result<Vec<(usize, u16, usize)>> {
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

/// Package id (`ResTable_package::id`, u32 at +8).
fn package_id(package: &[u8]) -> Result<u32> {
    if package.len() < 12 {
        bail!("package chunk is too short: {} bytes", package.len());
    }
    u32_at(package, 8)
}

/// Package name (`ResTable_package::name`, 128 UTF-16 code units at +12).
fn package_name(package: &[u8]) -> Result<String> {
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

/// `ResTable_type::id` (u8 at +8).
fn type_id(chunk: &[u8]) -> Result<u8> {
    chunk
        .get(8)
        .copied()
        .context("type chunk is too short for its id")
}

/// Fail closed when a type chunk uses a layout the reference does not support.
fn ensure_supported_type_chunk(chunk: &[u8], what: &str) -> Result<()> {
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

/// Validate that the dense 32-bit entry-offset table of a type chunk fits.
fn check_offset_table(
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
fn entry_value_offset(chunk: &[u8], entries_start: usize, offset: u32) -> Result<Option<usize>> {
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

/// The single global string pool.
fn global_pool<'a>(chunks: &'a [(u16, Vec<u8>)]) -> Result<&'a [u8]> {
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
fn file_type_name(path: &str) -> Result<&str> {
    let mut parts = path.split('/');
    match (parts.next(), parts.next(), parts.next()) {
        (Some("res"), Some(ty), Some(name)) if !ty.is_empty() && !name.is_empty() => Ok(ty),
        _ => bail!("file resource path {path:?} must look like res/<type>/<name>"),
    }
}

// ---------------------------------------------------------------------------
// String pools
// ---------------------------------------------------------------------------

/// A parsed `ResStringPool` header (borrowing the chunk bytes).
struct Pool<'a> {
    bytes: &'a [u8],
    count: u32,
    styles: u32,
    flags: u32,
    start: usize,
    style_start: usize,
}

impl<'a> Pool<'a> {
    fn parse(bytes: &'a [u8]) -> Result<Self> {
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
    fn string(&self, index: u32) -> Result<String> {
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
fn append_pool_string(pool: &[u8], value: &str) -> Result<(Vec<u8>, u32)> {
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

// ---------------------------------------------------------------------------
// Package extension (add_file_resource)
// ---------------------------------------------------------------------------

fn add_to_package(
    package: &[u8],
    type_name: &str,
    key_name: &str,
    file_index: u32,
) -> Result<(Vec<u8>, u32)> {
    let package_id = package_id(package)?;
    if package.len() < PACKAGE_HEADER_SIZE {
        bail!(
            "package chunk is {} bytes, smaller than the {PACKAGE_HEADER_SIZE}-byte header",
            package.len()
        );
    }
    let package_header = u16_at(package, 2)? as usize;
    if package_header < PACKAGE_HEADER_SIZE || package_header > package.len() {
        bail!(
            "package header size {package_header} is unsupported (expected >= \
             {PACKAGE_HEADER_SIZE}, chunk {} bytes)",
            package.len()
        );
    }
    let type_offset = u32_at(package, 268)? as usize;
    let key_offset = u32_at(package, 276)? as usize;
    if type_offset >= key_offset {
        bail!(
            "package header typeStrings offset {type_offset} must be below keyStrings offset \
             {key_offset} (reference layout assumption)"
        );
    }
    let type_pool_size = u32_at(package, type_offset + 4)? as usize;
    let type_pool_bytes = package
        .get(type_offset..type_offset + type_pool_size)
        .context("package typeStrings chunk lies outside the package")?;
    let type_pool = Pool::parse(type_pool_bytes)?;

    let mut found_type = None;
    for index in 0..type_pool.count {
        if type_pool.string(index)? == type_name {
            found_type = Some(index);
            break;
        }
    }
    let Some(type_index) = found_type else {
        let mut available = Vec::new();
        for index in 0..type_pool.count.min(16) {
            available.push(type_pool.string(index)?);
        }
        bail!(
            "resource type {type_name:?} is not present in package {package_id:#04x}; cannot \
             append a file resource of that type (available: {})",
            available.join(", ")
        );
    };
    let type_id = u8::try_from(type_index + 1)
        .ok()
        .filter(|id| *id != 0)
        .context("resource type index does not fit in a type id")?;

    // Copy every sub-chunk so the package can be rebuilt.
    let mut sub: Vec<(usize, u16, Vec<u8>)> = subchunks(package)?
        .into_iter()
        .map(|(pos, typ, size)| (pos, typ, package[pos..pos + size].to_vec()))
        .collect();

    // Locate the single typeSpec for this type; its entryCount is the next id.
    let mut specs = 0usize;
    let mut count = None;
    for (_, typ, bytes) in &sub {
        if *typ == RES_TABLE_TYPE_SPEC_TYPE && bytes.get(8) == Some(&type_id) {
            specs += 1;
            count = Some(u32_at(bytes, 12)?);
        }
    }
    if specs != 1 {
        bail!(
            "expected exactly one typeSpec for resource type {type_name:?} (id {type_id}), \
             found {specs}"
        );
    }
    let count = count.context("internal error: typeSpec count not recorded")?;
    if count >= 65_535 {
        bail!(
            "resource type {type_name:?} already has {count} entries; ids would overflow the \
             16-bit entry index"
        );
    }
    let resource_id = (package_id << 24) | ((type_id as u32) << 16) | count;

    // Append the key string to the package key pool (chunk starting at key_offset).
    let mut key_index = None;
    for (pos, _, bytes) in &mut sub {
        if *pos == key_offset {
            let (new_pool, index) = append_pool_string(bytes, key_name)?;
            *bytes = new_pool;
            key_index = Some(index);
        }
    }
    let key_index = key_index.with_context(|| {
        format!("package header keyStrings offset {key_offset} does not point at a sub-chunk")
    })?;

    // Extend the typeSpec and every type chunk of this type.
    let mut default_configs = 0u32;
    for (_, typ, bytes) in &mut sub {
        if *typ == RES_TABLE_TYPE_SPEC_TYPE && bytes.get(8) == Some(&type_id) {
            write_u32_at(bytes, 12, count + 1)?;
            bytes.extend_from_slice(&0u32.to_le_bytes());
            let size = bytes.len();
            write_u32_at(
                bytes,
                4,
                u32::try_from(size).context("typeSpec chunk too large")?,
            )?;
        } else if *typ == RES_TABLE_TYPE_TYPE && bytes.get(8) == Some(&type_id) {
            let header_size = u16_at(bytes, 2)? as usize;
            ensure_supported_type_chunk(bytes, "add_file_resource")?;
            let entry_count = u32_at(bytes, 12)?;
            let entries_start = u32_at(bytes, 16)? as usize;
            if entry_count != count {
                bail!(
                    "resource type {type_name:?} has inconsistent entry counts: typeSpec says \
                     {count}, type chunk says {entry_count}"
                );
            }
            check_offset_table(bytes, header_size, entry_count, bytes.len())?;
            let config_size = u32_at(bytes, 20)? as usize;
            let config_end = 20usize
                .checked_add(config_size)
                .context("config size overflows usize")?;
            if config_end > bytes.len() {
                bail!(
                    "type chunk config declares {config_size} bytes, beyond the chunk ({} bytes)",
                    bytes.len()
                );
            }
            // The reference computes `default = not any(config bytes after the
            // size field)`, i.e. a purely default config.
            let is_default =
                config_end <= 24 || bytes[24..config_end].iter().all(|byte| *byte == 0);

            // The new entry is appended after the existing entry data.
            let offset = if is_default {
                u32::try_from(bytes.len() - entries_start)
                    .context("entry offset does not fit in 32 bits")?
            } else {
                NO_ENTRY
            };
            let mut updated = Vec::with_capacity(bytes.len() + 4 + 16);
            let offsets_end = header_size + entry_count as usize * 4;
            updated.extend_from_slice(&bytes[..offsets_end]);
            updated.extend_from_slice(&offset.to_le_bytes());
            updated.extend_from_slice(&bytes[offsets_end..]);
            if is_default {
                // ResTable_entry { size: 8, flags: 0, key } +
                // Res_value { size: 8, res0: 0, dataType: TYPE_STRING, data: file_index }.
                updated.extend_from_slice(&8u16.to_le_bytes());
                updated.extend_from_slice(&0u16.to_le_bytes());
                updated.extend_from_slice(&key_index.to_le_bytes());
                updated.extend_from_slice(&8u16.to_le_bytes());
                updated.push(0);
                updated.push(TYPE_STRING);
                updated.extend_from_slice(&file_index.to_le_bytes());
            }
            let size = u32::try_from(updated.len()).context("type chunk too large")?;
            write_u32_at(&mut updated, 4, size)?;
            write_u32_at(&mut updated, 12, count + 1)?;
            write_u32_at(
                &mut updated,
                16,
                u32::try_from(entries_start + 4).context("entriesStart overflows 32 bits")?,
            )?;
            *bytes = updated;
            if is_default {
                default_configs += 1;
            }
        }
    }
    if default_configs != 1 {
        bail!(
            "expected exactly one default config chunk for resource type {type_name:?}, found \
             {default_configs} (the reference implementation cannot guess which config to extend)"
        );
    }

    // Rebuild the package body: header + typeStrings + keyStrings + sub-chunks.
    let body: Vec<u8> = sub
        .iter()
        .flat_map(|(_, _, bytes)| bytes.iter().copied())
        .collect();
    let mut new_header = package[..package_header].to_vec();
    let size = package_header
        .checked_add(body.len())
        .filter(|size| *size <= u32::MAX as usize)
        .context("package chunk would exceed 4 GiB")?;
    write_u32_at(&mut new_header, 4, size as u32)?;
    new_header.extend_from_slice(&body);
    Ok((new_header, resource_id))
}

// ---------------------------------------------------------------------------
// Bounds-checked little-endian accessors
// ---------------------------------------------------------------------------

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
