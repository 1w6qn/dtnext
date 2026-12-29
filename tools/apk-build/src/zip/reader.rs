use super::payload::{PayloadDigest, stream_payload};
use super::*;

#[derive(Debug, Clone)]
pub(super) struct Entry {
    pub(super) version_made_by: u16,
    pub(super) version_needed: u16,
    pub(super) flags: u16,
    pub(super) method: u16,
    pub(super) mod_time: u16,
    pub(super) mod_date: u16,
    pub(super) crc32: u32,
    pub(super) comp_size: u64,
    pub(super) uncomp_size: u64,
    pub(super) name: String,
    pub(super) name_raw: Vec<u8>,
    pub(super) comment: Vec<u8>,
    pub(super) internal_attrs: u16,
    pub(super) external_attrs: u32,
    pub(super) local_offset: u64,
}

pub(super) struct Archive {
    pub(super) file: BufReader<File>,
    pub(super) len: u64,
    pub(super) comment: Vec<u8>,
    pub(super) entries: Vec<Entry>,
}

impl Archive {
    pub(super) fn open(path: &Path) -> Result<Self> {
        let file =
            File::open(path).with_context(|| format!("open zip archive {}", path.display()))?;
        let len = file
            .metadata()
            .with_context(|| format!("stat {}", path.display()))?
            .len();
        if len < EOCD_LEN as u64 {
            bail!(
                "{} is only {len} bytes, too small to be a zip archive",
                path.display()
            );
        }
        let mut file = BufReader::with_capacity(CHUNK_SIZE, file);

        // The end-of-central-directory record sits at the very end of the file,
        // optionally followed by a comment of at most 64 KiB.
        let tail_len = len.min(MAX_EOCD_SEARCH);
        file.seek(SeekFrom::Start(len - tail_len))?;
        let mut tail = vec![0u8; usize_of(tail_len, "file size")?];
        file.read_exact(&mut tail)?;
        let mut eocd_at = None;
        for offset in (0..=tail.len() - EOCD_LEN).rev() {
            if u32_at(&tail, offset) == Some(EOCD_SIG) {
                eocd_at = Some(offset);
                break;
            }
        }
        let eocd_at = eocd_at.ok_or_else(|| {
            anyhow!(
                "{}: end of central directory record not found (not a zip archive?)",
                path.display()
            )
        })?;
        let eocd_abs = len - tail_len + eocd_at as u64;
        let eocd = &tail[eocd_at..];

        let disk_number = u16_at(eocd, 4).unwrap();
        let central_dir_disk = u16_at(eocd, 6).unwrap();
        let entries_on_disk = u16_at(eocd, 8).unwrap();
        let entries_total = u16_at(eocd, 10).unwrap();
        let central_dir_size = u32_at(eocd, 12).unwrap();
        let central_dir_offset = u32_at(eocd, 16).unwrap();
        let comment_len = u16_at(eocd, 20).unwrap() as usize;
        if disk_number != 0 || central_dir_disk != 0 {
            bail!(
                "{}: multi-disk zip archives are not supported",
                path.display()
            );
        }
        if EOCD_LEN + comment_len > eocd.len() {
            bail!(
                "{}: truncated end of central directory comment",
                path.display()
            );
        }

        let mut cd_offset = u64::from(central_dir_offset);
        let mut cd_size = u64::from(central_dir_size);
        let mut entry_count = u64::from(entries_total);
        let zip64_sentinel = central_dir_offset == u32::MAX
            || central_dir_size == u32::MAX
            || entries_total == u16::MAX
            || entries_on_disk == u16::MAX;
        if zip64_sentinel {
            if eocd_abs < 20 {
                bail!("{}: ZIP64 locator missing", path.display());
            }
            file.seek(SeekFrom::Start(eocd_abs - 20))?;
            let mut locator = [0u8; 20];
            file.read_exact(&mut locator)?;
            if u32_at(&locator, 0) != Some(ZIP64_EOCD_LOCATOR_SIG) {
                bail!(
                    "{}: ZIP64 end of central directory locator missing",
                    path.display()
                );
            }
            let zip64_eocd_offset = u64_at(&locator, 8).unwrap();
            file.seek(SeekFrom::Start(zip64_eocd_offset))?;
            let mut record = [0u8; 56];
            file.read_exact(&mut record)?;
            if u32_at(&record, 0) != Some(ZIP64_EOCD_SIG) {
                bail!(
                    "{}: ZIP64 end of central directory record missing",
                    path.display()
                );
            }
            entry_count = u64_at(&record, 32).unwrap();
            cd_size = u64_at(&record, 40).unwrap();
            cd_offset = u64_at(&record, 48).unwrap();
        }
        if entry_count > 1_000_000 {
            bail!(
                "{}: refusing to parse a zip with {entry_count} entries",
                path.display()
            );
        }
        if cd_offset > len || cd_size > len {
            bail!("{}: central directory out of bounds", path.display());
        }
        let comment = tail[eocd_at + EOCD_LEN..eocd_at + EOCD_LEN + comment_len].to_vec();

        file.seek(SeekFrom::Start(cd_offset))?;
        let mut entries = Vec::with_capacity(entry_count.min(65_536) as usize);
        let mut seen: HashSet<String> = HashSet::with_capacity(entry_count.min(65_536) as usize);
        for index in 0..entry_count {
            let mut header = [0u8; CENTRAL_HEADER_LEN];
            file.read_exact(&mut header)
                .with_context(|| format!("read central directory entry {index}"))?;
            if u32_at(&header, 0) != Some(CENTRAL_HEADER_SIG) {
                bail!(
                    "{}: central directory entry {index} has a bad signature",
                    path.display()
                );
            }
            let version_made_by = u16_at(&header, 4).unwrap();
            let version_needed = u16_at(&header, 6).unwrap();
            let flags = u16_at(&header, 8).unwrap();
            let method = u16_at(&header, 10).unwrap();
            let mod_time = u16_at(&header, 12).unwrap();
            let mod_date = u16_at(&header, 14).unwrap();
            let crc32 = u32_at(&header, 16).unwrap();
            let mut comp_size = u64::from(u32_at(&header, 20).unwrap());
            let mut uncomp_size = u64::from(u32_at(&header, 24).unwrap());
            let name_len = u16_at(&header, 28).unwrap() as usize;
            let extra_len = u16_at(&header, 30).unwrap() as usize;
            let entry_comment_len = u16_at(&header, 32).unwrap() as usize;
            let mut disk_start = u16_at(&header, 34).unwrap();
            let internal_attrs = u16_at(&header, 36).unwrap();
            let external_attrs = u32_at(&header, 38).unwrap();
            let mut local_offset = u64::from(u32_at(&header, 42).unwrap());

            let mut name_raw = vec![0u8; name_len];
            file.read_exact(&mut name_raw)?;
            let mut extra = vec![0u8; extra_len];
            file.read_exact(&mut extra)?;
            let mut entry_comment = vec![0u8; entry_comment_len];
            file.read_exact(&mut entry_comment)?;

            apply_zip64_extra(
                &extra,
                &mut uncomp_size,
                &mut comp_size,
                &mut local_offset,
                &mut disk_start,
            )?;
            let name = String::from_utf8(name_raw.clone())
                .with_context(|| format!("central directory entry {index} has a non-UTF-8 name"))?;
            if !seen.insert(name.clone()) {
                bail!("{}: duplicate member name {name:?}", path.display());
            }
            if disk_start != 0 {
                bail!(
                    "{}: multi-disk member {name:?} is not supported",
                    path.display()
                );
            }
            entries.push(Entry {
                version_made_by,
                version_needed,
                flags,
                method,
                mod_time,
                mod_date,
                crc32,
                comp_size,
                uncomp_size,
                name,
                name_raw,
                comment: entry_comment,
                internal_attrs,
                external_attrs,
                local_offset,
            });
        }

        Ok(Self {
            file,
            len,
            comment,
            entries,
        })
    }

    pub(super) fn find(&self, name: &str) -> Option<usize> {
        self.entries.iter().position(|entry| entry.name == name)
    }

    /// Offset of the member payload in the file, via its local file header.
    ///
    /// The local header is authoritative: its name/extra lengths locate the
    /// payload, which is what parsers (and `zipalign`) use.
    pub(super) fn data_offset(&mut self, entry: &Entry) -> Result<u64> {
        if entry.local_offset + LOCAL_HEADER_LEN > self.len {
            bail!(
                "member {:?}: local header offset {} is out of bounds",
                entry.name,
                entry.local_offset
            );
        }
        self.file.seek(SeekFrom::Start(entry.local_offset))?;
        let mut header = [0u8; LOCAL_HEADER_LEN as usize];
        self.file
            .read_exact(&mut header)
            .with_context(|| format!("read local header of member {:?}", entry.name))?;
        if u32_at(&header, 0) != Some(LOCAL_HEADER_SIG) {
            bail!(
                "member {:?}: bad local file header signature at offset {}",
                entry.name,
                entry.local_offset
            );
        }
        let local_flags = u16_at(&header, 6).unwrap();
        let local_method = u16_at(&header, 8).unwrap();
        let name_len = u64::from(u16_at(&header, 26).unwrap());
        let extra_len = u64::from(u16_at(&header, 28).unwrap());
        if local_flags & FLAG_ENCRYPTED != 0 || entry.flags & FLAG_ENCRYPTED != 0 {
            bail!(
                "member {:?} is encrypted; encrypted APK members are not supported",
                entry.name
            );
        }
        let mut local_name = vec![0u8; name_len as usize];
        self.file.read_exact(&mut local_name)?;
        if local_name != entry.name_raw {
            bail!(
                "member {:?}: local header name differs from the central directory",
                entry.name
            );
        }
        if local_flags & FLAG_DATA_DESCRIPTOR == 0 && local_method != entry.method {
            bail!(
                "member {:?}: local header compression method {local_method} differs from central directory method {}",
                entry.name,
                entry.method
            );
        }
        let data_offset = entry.local_offset + LOCAL_HEADER_LEN + name_len + extra_len;
        if data_offset > self.len || entry.comp_size > self.len - data_offset {
            bail!(
                "member {:?}: compressed data range {}..{} is out of bounds",
                entry.name,
                data_offset,
                data_offset.saturating_add(entry.comp_size)
            );
        }
        Ok(data_offset)
    }

    /// Stream one member into `digest` (and optionally into `out`), validating
    /// the payload size and CRC against the central directory.
    pub(super) fn stream_member(
        &mut self,
        entry: &Entry,
        out: Option<&mut OutputZip>,
    ) -> Result<PayloadDigest> {
        let data_offset = self.data_offset(entry)?;
        self.file.seek(SeekFrom::Start(data_offset))?;
        let digest = stream_payload(&mut self.file, entry, out)?;
        if digest.size != entry.uncomp_size {
            bail!(
                "member {:?}: uncompressed size {} does not match central directory {}",
                entry.name,
                digest.size,
                entry.uncomp_size
            );
        }
        if digest.crc32 != entry.crc32 {
            bail!(
                "member {:?}: crc32 {:08x} does not match central directory {:08x}",
                entry.name,
                digest.crc32,
                entry.crc32
            );
        }
        Ok(digest)
    }
}

/// Parse the `0x0001` ZIP64 extra field of a central directory entry.
///
/// Fields are present (and in this order) only for the fixed header fields
/// that hold the `0xFFFFFFFF`/`0xFFFF` sentinel.
fn apply_zip64_extra(
    extra: &[u8],
    uncomp_size: &mut u64,
    comp_size: &mut u64,
    local_offset: &mut u64,
    disk_start: &mut u16,
) -> Result<()> {
    let needs_zip64 = *uncomp_size == u64::from(u32::MAX)
        || *comp_size == u64::from(u32::MAX)
        || *local_offset == u64::from(u32::MAX)
        || *disk_start == u16::MAX;
    let mut cursor = 0usize;
    while cursor + 4 <= extra.len() {
        let field_id = u16_at(extra, cursor).unwrap();
        let field_len = u16_at(extra, cursor + 2).unwrap() as usize;
        let data_start = cursor + 4;
        let data_end = data_start + field_len;
        if data_end > extra.len() {
            bail!("truncated extra field {field_id:#06x} in central directory");
        }
        if field_id == ZIP64_EXTRA_ID {
            let data = &extra[data_start..data_end];
            let mut position = 0usize;
            if *uncomp_size == u64::from(u32::MAX) {
                *uncomp_size = u64_at(data, position)
                    .ok_or_else(|| anyhow!("ZIP64 extra field is missing the uncompressed size"))?;
                position += 8;
            }
            if *comp_size == u64::from(u32::MAX) {
                *comp_size = u64_at(data, position)
                    .ok_or_else(|| anyhow!("ZIP64 extra field is missing the compressed size"))?;
                position += 8;
            }
            if *local_offset == u64::from(u32::MAX) {
                *local_offset = u64_at(data, position).ok_or_else(|| {
                    anyhow!("ZIP64 extra field is missing the local header offset")
                })?;
                position += 8;
            }
            if *disk_start == u16::MAX {
                *disk_start = u16::from_le_bytes(
                    data.get(position..position + 4)
                        .and_then(|bytes| bytes.get(..2))
                        .map(|bytes| [bytes[0], bytes[1]])
                        .ok_or_else(|| anyhow!("ZIP64 extra field is missing the disk number"))?,
                );
            }
            return Ok(());
        }
        cursor = data_end;
    }
    if needs_zip64 {
        bail!("central directory entry claims ZIP64 sizes/offset but has no ZIP64 extra field");
    }
    Ok(())
}
