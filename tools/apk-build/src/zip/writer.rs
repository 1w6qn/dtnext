use super::reader::Entry;
use super::*;

/// Everything the writer needs to emit a local header and a central directory
/// record for one member.
#[derive(Debug, Clone)]
pub(super) struct EntryMeta {
    pub(super) name: Vec<u8>,
    pub(super) comment: Vec<u8>,
    pub(super) flags: u16,
    pub(super) method: u16,
    pub(super) mod_time: u16,
    pub(super) mod_date: u16,
    pub(super) version_made_by: u16,
    pub(super) version_needed: u16,
    pub(super) crc32: u32,
    pub(super) comp_size: u64,
    pub(super) uncomp_size: u64,
    pub(super) internal_attrs: u16,
    pub(super) external_attrs: u32,
}

impl EntryMeta {
    pub(super) fn from_entry(entry: &Entry) -> Self {
        Self {
            name: entry.name_raw.clone(),
            comment: entry.comment.clone(),
            flags: entry.flags,
            method: entry.method,
            mod_time: entry.mod_time,
            mod_date: entry.mod_date,
            version_made_by: entry.version_made_by,
            version_needed: entry.version_needed,
            crc32: entry.crc32,
            comp_size: entry.comp_size,
            uncomp_size: entry.uncomp_size,
            internal_attrs: entry.internal_attrs,
            external_attrs: entry.external_attrs,
        }
    }
}

struct CdRecord {
    meta: EntryMeta,
    local_offset: u64,
}

pub(super) struct OutputZip {
    pub(super) out: BufWriter<File>,
    pos: u64,
    records: Vec<CdRecord>,
}

impl OutputZip {
    pub(super) fn create(path: &Path) -> Result<Self> {
        let file = File::create(path).with_context(|| format!("create {}", path.display()))?;
        Ok(Self {
            out: BufWriter::with_capacity(CHUNK_SIZE, file),
            pos: 0,
            records: Vec::new(),
        })
    }

    pub(super) fn write_bytes(&mut self, bytes: &[u8]) -> Result<()> {
        self.out.write_all(bytes)?;
        self.pos += bytes.len() as u64;
        Ok(())
    }

    fn write_u16(&mut self, value: u16) -> Result<()> {
        self.write_bytes(&value.to_le_bytes())
    }

    fn write_u32(&mut self, value: u32) -> Result<()> {
        self.write_bytes(&value.to_le_bytes())
    }

    fn write_u64(&mut self, value: u64) -> Result<()> {
        self.write_bytes(&value.to_le_bytes())
    }

    /// Emit a local header. When `align` is set, zero padding is appended to the
    /// local extra field until the member payload starts on an aligned offset
    /// (`zipalign` style; the padding bytes are not a structured extra field).
    pub(super) fn write_local_header(&mut self, meta: &EntryMeta, align: Option<u32>) -> Result<u64> {
        if meta.name.len() > u16::MAX as usize {
            bail!("member name is too long ({} bytes)", meta.name.len());
        }
        let sizes_zip64 =
            meta.comp_size >= u64::from(u32::MAX) || meta.uncomp_size >= u64::from(u32::MAX);
        let mut extra: Vec<u8> = Vec::new();
        if sizes_zip64 {
            extra.extend_from_slice(&ZIP64_EXTRA_ID.to_le_bytes());
            extra.extend_from_slice(&16u16.to_le_bytes());
            extra.extend_from_slice(&meta.uncomp_size.to_le_bytes());
            extra.extend_from_slice(&meta.comp_size.to_le_bytes());
        }
        if let Some(alignment) = align {
            if alignment > 1 {
                let payload_start =
                    self.pos + LOCAL_HEADER_LEN + meta.name.len() as u64 + extra.len() as u64;
                let remainder = payload_start % u64::from(alignment);
                if remainder != 0 {
                    let padding = u64::from(alignment) - remainder;
                    extra.resize(extra.len() + padding as usize, 0);
                }
            }
        }
        if extra.len() > u16::MAX as usize {
            bail!(
                "member {:?}: extra field would exceed 65535 bytes",
                String::from_utf8_lossy(&meta.name)
            );
        }
        let version_needed = if sizes_zip64 {
            45
        } else {
            meta.version_needed
                .max(if meta.method == 8 { 20 } else { 10 })
        };
        let local_offset = self.pos;
        self.write_u32(LOCAL_HEADER_SIG)?;
        self.write_u16(version_needed)?;
        self.write_u16(meta.flags & !FLAG_DATA_DESCRIPTOR)?;
        self.write_u16(meta.method)?;
        self.write_u16(meta.mod_time)?;
        self.write_u16(meta.mod_date)?;
        self.write_u32(meta.crc32)?;
        if sizes_zip64 {
            self.write_u32(u32::MAX)?;
            self.write_u32(u32::MAX)?;
        } else {
            self.write_u32(meta.comp_size as u32)?;
            self.write_u32(meta.uncomp_size as u32)?;
        }
        self.write_u16(meta.name.len() as u16)?;
        self.write_u16(extra.len() as u16)?;
        self.write_bytes(&meta.name)?;
        self.write_bytes(&extra)?;
        self.records.push(CdRecord {
            meta: meta.clone(),
            local_offset,
        });
        Ok(local_offset)
    }

    fn write_central_header(&mut self, record: &CdRecord) -> Result<()> {
        let meta = &record.meta;
        if meta.name.len() > u16::MAX as usize || meta.comment.len() > u16::MAX as usize {
            bail!("member name/comment is too long");
        }
        let u32_max = u64::from(u32::MAX);
        let uncomp_sentinel = meta.uncomp_size >= u32_max;
        let comp_sentinel = meta.comp_size >= u32_max;
        let offset_sentinel = record.local_offset >= u32_max;
        let mut extra: Vec<u8> = Vec::new();
        if uncomp_sentinel || comp_sentinel || offset_sentinel {
            let mut data: Vec<u8> = Vec::new();
            if uncomp_sentinel {
                data.extend_from_slice(&meta.uncomp_size.to_le_bytes());
            }
            if comp_sentinel {
                data.extend_from_slice(&meta.comp_size.to_le_bytes());
            }
            if offset_sentinel {
                data.extend_from_slice(&record.local_offset.to_le_bytes());
            }
            extra.extend_from_slice(&ZIP64_EXTRA_ID.to_le_bytes());
            extra.extend_from_slice(&(data.len() as u16).to_le_bytes());
            extra.extend_from_slice(&data);
        }
        let version_needed = if uncomp_sentinel || comp_sentinel || offset_sentinel {
            45
        } else {
            meta.version_needed
                .max(if meta.method == 8 { 20 } else { 10 })
        };
        self.write_u32(CENTRAL_HEADER_SIG)?;
        self.write_u16(meta.version_made_by)?;
        self.write_u16(version_needed)?;
        self.write_u16(meta.flags & !FLAG_DATA_DESCRIPTOR)?;
        self.write_u16(meta.method)?;
        self.write_u16(meta.mod_time)?;
        self.write_u16(meta.mod_date)?;
        self.write_u32(meta.crc32)?;
        self.write_u32(if comp_sentinel {
            u32::MAX
        } else {
            meta.comp_size as u32
        })?;
        self.write_u32(if uncomp_sentinel {
            u32::MAX
        } else {
            meta.uncomp_size as u32
        })?;
        self.write_u16(meta.name.len() as u16)?;
        self.write_u16(extra.len() as u16)?;
        self.write_u16(meta.comment.len() as u16)?;
        self.write_u16(0)?; // disk number start
        self.write_u16(meta.internal_attrs)?;
        self.write_u32(meta.external_attrs)?;
        self.write_u32(if offset_sentinel {
            u32::MAX
        } else {
            record.local_offset as u32
        })?;
        self.write_bytes(&meta.name)?;
        self.write_bytes(&extra)?;
        self.write_bytes(&meta.comment)?;
        Ok(())
    }

    pub(super) fn finish(&mut self, archive_comment: &[u8]) -> Result<()> {
        if archive_comment.len() > u16::MAX as usize {
            bail!(
                "archive comment is too long ({} bytes)",
                archive_comment.len()
            );
        }
        let cd_offset = self.pos;
        let records = std::mem::take(&mut self.records);
        for record in &records {
            self.write_central_header(record)?;
        }
        let cd_size = self.pos - cd_offset;
        let count = records.len() as u64;
        let need_zip64 = count > u64::from(u16::MAX)
            || cd_size > u64::from(u32::MAX)
            || cd_offset > u64::from(u32::MAX);
        if need_zip64 {
            let zip64_eocd_offset = self.pos;
            self.write_u32(ZIP64_EOCD_SIG)?;
            self.write_u64(44)?; // size of the remaining record
            self.write_u16(45)?;
            self.write_u16(45)?;
            self.write_u32(0)?; // this disk
            self.write_u32(0)?; // disk with central directory
            self.write_u64(count)?;
            self.write_u64(count)?;
            self.write_u64(cd_size)?;
            self.write_u64(cd_offset)?;
            self.write_u32(ZIP64_EOCD_LOCATOR_SIG)?;
            self.write_u32(0)?;
            self.write_u64(zip64_eocd_offset)?;
            self.write_u32(1)?; // total number of disks
        }
        self.write_u32(EOCD_SIG)?;
        self.write_u16(0)?;
        self.write_u16(0)?;
        if need_zip64 {
            self.write_u16(u16::MAX)?;
            self.write_u16(u16::MAX)?;
            self.write_u32(u32::MAX)?;
            self.write_u32(u32::MAX)?;
        } else {
            self.write_u16(count as u16)?;
            self.write_u16(count as u16)?;
            self.write_u32(cd_size as u32)?;
            self.write_u32(cd_offset as u32)?;
        }
        self.write_u16(archive_comment.len() as u16)?;
        self.write_bytes(archive_comment)?;
        self.out.flush()?;
        Ok(())
    }
}

/// Write `dst` through a sibling temporary file so a failed build never leaves
/// a half-written APK at the destination path.
pub(super) fn write_atomically<T>(dst: &Path, write: impl FnOnce(&Path) -> Result<T>) -> Result<T> {
    let parent = dst
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    fs::create_dir_all(&parent)
        .with_context(|| format!("create output directory {}", parent.display()))?;
    let file_name = dst
        .file_name()
        .ok_or_else(|| anyhow!("output path {} has no file name", dst.display()))?;
    let temp = parent.join(format!(
        ".{}.{}.tmp",
        file_name.to_string_lossy(),
        std::process::id()
    ));
    match write(&temp) {
        Ok(value) => {
            fs::rename(&temp, dst)
                .with_context(|| format!("rename {} to {}", temp.display(), dst.display()))?;
            Ok(value)
        }
        Err(err) => {
            let _ = fs::remove_file(&temp);
            Err(err)
        }
    }
}
