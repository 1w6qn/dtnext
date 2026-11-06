//! APK zip container rewriting, alignment and hashing.
//!
//! The official APK is ~1.5 GB and contains entries with `ZIP64`, stored
//! (already compressed assets) and deflated members. We must not recompress
//! stored members (their digest and size are part of the game's own integrity
//! checks) and must preserve every member byte-for-byte except the ones we
//! replace, so this module copies entries one at a time and hashes the copied
//! payload while streaming.
//!
//! Reference behaviour (`build.py::build_game`):
//! * drop `META-INF/*.SF|*.RSA|*.DSA|*.EC|MANIFEST.MF` — the old signature is
//!   invalid after repacking and must not survive;
//! * patch `AndroidManifest.xml`, `resources.arsc`, add `res/xml/...`,
//!   `res/raw/...`, append `classesN.dex` and `assets/arklocal/module.apk`
//!   (stored, not deflated);
//! * record `sha256` of every member and verify them after the final zip is
//!   written;
//! * run `zipalign -p 4` semantics: the *uncompressed data* of every entry must
//!   be 4-byte aligned (stored entries matter; deflated ones are aligned by
//!   padding the local header extra field).
//!
//! `zip` 2.x's `ZipWriter` writes entries sequentially; for stored entries the
//! local header extra field can be padded to reach the wanted alignment, while
//! the central directory must carry the same extra length. Implement alignment
//! as a second pass over the already-written file (rewrite header extra fields
//! and fix offsets) only if the single-pass approach cannot express it.
//!
//! ## Implementation notes
//!
//! The container is handled by a small hand-written ZIP parser/writer instead
//! of `zip`'s streaming API for three reasons:
//!
//! * the repacker needs exact control over the local header extra field, which
//!   is where `zipalign` puts its padding, and over the central directory
//!   values that must stay in sync with it;
//! * the source APK may use `ZIP64` records (`0xFFFFFFFF`/`0xFFFF` sentinels
//!   plus the `0x0001` extra field and the ZIP64 end-of-central-directory
//!   record) for members/offsets above the 32-bit limits;
//! * copying compressed member bytes verbatim (never recompressing stored
//!   assets) has to be observable, so the writer emits local headers itself.
//!
//! Alignment is a *second, independent pass* (`align`) that re-emits the
//! archive with padding bytes appended to each local header extra field. This
//! matches `zipalign`: it never deflates/recompresses and never touches member
//! payloads, so its output is a valid unsigned APK that can go straight to the
//! signer. Like `zipalign -p 4` this module aligns the data offset of *every*
//! entry (including deflated ones, which keeps `data_offset % 4 == 0`
//! verifiable for the whole archive) but it deliberately does not implement the
//! `-p` page (4096-byte) alignment of stored `.so` files.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use crc32fast::Hasher as Crc32Hasher;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use flate2::{Compression, Decompress, FlushDecompress, Status};
use sha2::{Digest, Sha256};

/// How a member added by the repacker is stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddEntry {
    /// Deflate like a normal asset.
    Deflated { name: String, data: Vec<u8> },
    /// Store uncompressed (APKs need this for nested `.apk`/already-compressed
    /// payloads so the game can mmap them; also what `build.py` does for
    /// `assets/arklocal/module.apk` and `payload.zip`).
    Stored { name: String, data: Vec<u8> },
}

impl AddEntry {
    pub fn name(&self) -> &str {
        match self {
            AddEntry::Deflated { name, .. } => name,
            AddEntry::Stored { name, .. } => name,
        }
    }
}

/// What to change while rewriting the source zip.
#[derive(Debug, Default, Clone)]
pub struct RewriteSpec {
    /// Remove `META-INF/MANIFEST.MF`, `META-INF/*.SF`, `*.RSA`, `*.DSA`, `*.EC`.
    pub drop_signatures: bool,
    /// Replace the payload of existing members (missing names are an error).
    pub replacements: BTreeMap<String, Vec<u8>>,
    /// Append new members after the copied ones, in this order.
    pub additions: Vec<AddEntry>,
}

/// sha256 of one member payload, recorded for post-build verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberDigest {
    pub name: String,
    /// Lowercase hex.
    pub sha256: String,
    pub size: u64,
    /// Whether the member is stored (uncompressed) in the output.
    pub stored: bool,
}

// ---------------------------------------------------------------------------
// ZIP on-disk constants
// ---------------------------------------------------------------------------

const LOCAL_HEADER_SIG: u32 = 0x0403_4b50;
const CENTRAL_HEADER_SIG: u32 = 0x0201_4b50;
const EOCD_SIG: u32 = 0x0605_4b50;
const ZIP64_EOCD_SIG: u32 = 0x0606_4b50;
const ZIP64_EOCD_LOCATOR_SIG: u32 = 0x0706_4b50;

const ZIP64_EXTRA_ID: u16 = 0x0001;

const FLAG_ENCRYPTED: u16 = 0x0001;
const FLAG_DATA_DESCRIPTOR: u16 = 0x0008;
const FLAG_UTF8: u16 = 0x0800;

const LOCAL_HEADER_LEN: u64 = 30;
const CENTRAL_HEADER_LEN: usize = 46;
const EOCD_LEN: usize = 22;
/// `EOCD_LEN + max comment length`.
const MAX_EOCD_SEARCH: u64 = EOCD_LEN as u64 + 65_535;

const CHUNK_SIZE: usize = 256 * 1024;

/// `version made by`: 0x031E = Unix host, ZIP spec 3.0. Used for new members.
const DEFAULT_VERSION_MADE_BY: u16 = 0x031E;
/// 1980-01-01 00:00, the smallest valid DOS timestamp.
const DEFAULT_MOD_DATE: u16 = 0x0021;

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Copy `src` to `dst`, applying the spec, and return the digest of every member.
///
/// Ordering follows the source zip; additions come last so the game's own
/// members keep their offsets where possible.
pub fn rewrite(src: &Path, dst: &Path, spec: &RewriteSpec) -> Result<Vec<MemberDigest>> {
    let mut archive = Archive::open(src)?;

    // Validate the spec up front: a typo in a replacement name must fail the
    // build instead of silently keeping the old member.
    let retained: HashSet<&str> = archive
        .entries
        .iter()
        .filter(|entry| !(spec.drop_signatures && is_signature_member(&entry.name)))
        .map(|entry| entry.name.as_str())
        .collect();
    for name in spec.replacements.keys() {
        if retained.contains(name.as_str()) {
            continue;
        }
        if archive.entries.iter().any(|entry| entry.name == *name) {
            bail!(
                "replacement member {name:?} would be removed by drop_signatures, cannot replace it"
            );
        }
        bail!(
            "replacement member {name:?} does not exist in {}",
            src.display()
        );
    }
    let source_names: HashSet<&str> = archive
        .entries
        .iter()
        .map(|entry| entry.name.as_str())
        .collect();
    let mut addition_names: HashSet<&str> = HashSet::new();
    for addition in &spec.additions {
        let name = addition.name();
        if source_names.contains(name) {
            bail!(
                "addition {name:?} collides with an existing member of {}",
                src.display()
            );
        }
        if !addition_names.insert(name) {
            bail!("duplicate addition member {name:?}");
        }
    }

    let archive_comment = archive.comment.clone();
    write_atomically(dst, |tmp| {
        let mut out = OutputZip::create(tmp)?;
        let mut digests = Vec::with_capacity(archive.entries.len() + spec.additions.len());

        for index in 0..archive.entries.len() {
            let entry = archive.entries[index].clone();
            if spec.drop_signatures && is_signature_member(&entry.name) {
                continue;
            }
            let mut meta = EntryMeta::from_entry(&entry);
            meta.flags &= !(FLAG_DATA_DESCRIPTOR | FLAG_ENCRYPTED);

            if let Some(payload) = spec.replacements.get(entry.name.as_str()) {
                if entry.flags & FLAG_ENCRYPTED != 0 {
                    bail!("cannot replace encrypted member {:?}", entry.name);
                }
                let (encoded, crc32) = encode_payload(entry.method, payload)?;
                meta.crc32 = crc32;
                meta.comp_size = encoded.len() as u64;
                meta.uncomp_size = payload.len() as u64;
                out.write_local_header(&meta, None)?;
                out.write_bytes(&encoded)?;
                digests.push(MemberDigest {
                    name: entry.name.clone(),
                    sha256: sha256_hex(payload),
                    size: payload.len() as u64,
                    stored: entry.method == 0,
                });
            } else {
                // Local header first: crc/sizes come from the central directory
                // and are validated while the payload is streamed below.
                out.write_local_header(&meta, None)?;
                let digest = archive.stream_member(&entry, Some(&mut out))?;
                digests.push(MemberDigest {
                    name: entry.name.clone(),
                    sha256: digest.sha256,
                    size: digest.size,
                    stored: entry.method == 0,
                });
            }
        }

        for addition in &spec.additions {
            let (name, payload, method) = match addition {
                AddEntry::Stored { name, data } => (name, data, 0u16),
                AddEntry::Deflated { name, data } => (name, data, 8u16),
            };
            let (encoded, crc32) = encode_payload(method, payload)?;
            let meta = EntryMeta {
                name: name.as_bytes().to_vec(),
                comment: Vec::new(),
                flags: if name.is_ascii() { 0 } else { FLAG_UTF8 },
                method,
                mod_time: 0,
                mod_date: DEFAULT_MOD_DATE,
                version_made_by: DEFAULT_VERSION_MADE_BY,
                version_needed: if method == 8 { 20 } else { 10 },
                crc32,
                comp_size: encoded.len() as u64,
                uncomp_size: payload.len() as u64,
                internal_attrs: 0,
                external_attrs: 0,
            };
            out.write_local_header(&meta, None)?;
            out.write_bytes(&encoded)?;
            digests.push(MemberDigest {
                name: name.clone(),
                sha256: sha256_hex(payload),
                size: payload.len() as u64,
                stored: method == 0,
            });
        }

        out.finish(&archive_comment)?;
        Ok(digests)
    })
}

/// Align every entry's data to `alignment` bytes, `zipalign -p` semantics.
pub fn align(src: &Path, dst: &Path, alignment: u32) -> Result<()> {
    if alignment == 0 {
        bail!("alignment must be non-zero");
    }
    let mut archive = Archive::open(src)?;
    let archive_comment = archive.comment.clone();
    write_atomically(dst, |tmp| {
        let mut out = OutputZip::create(tmp)?;
        for index in 0..archive.entries.len() {
            let entry = archive.entries[index].clone();
            let data_offset = archive.data_offset(&entry)?;
            let mut meta = EntryMeta::from_entry(&entry);
            meta.flags &= !(FLAG_DATA_DESCRIPTOR | FLAG_ENCRYPTED);
            // Padding is appended to the local header extra field; the central
            // directory records the same local-header offset.
            out.write_local_header(&meta, Some(alignment))?;
            copy_raw(
                &mut archive.file,
                data_offset,
                entry.comp_size,
                &mut out,
            )?;
        }
        out.finish(&archive_comment)
    })
}

/// Return an error unless every entry is aligned to `alignment`.
pub fn check_alignment(apk: &Path, alignment: u32) -> Result<()> {
    if alignment == 0 {
        bail!("alignment must be non-zero");
    }
    let mut archive = Archive::open(apk)?;
    let total = archive.entries.len();
    let mut misaligned: Vec<(String, u64)> = Vec::new();
    for index in 0..total {
        let entry = archive.entries[index].clone();
        let offset = archive.data_offset(&entry)?;
        if offset % u64::from(alignment) != 0 {
            misaligned.push((entry.name, offset));
        }
    }
    if misaligned.is_empty() {
        return Ok(());
    }
    let sample = misaligned
        .iter()
        .take(8)
        .map(|(name, offset)| format!("{name}@{offset} ({} mod {alignment})", offset % u64::from(alignment)))
        .collect::<Vec<_>>()
        .join(", ");
    bail!(
        "{} of {total} entries in {} are not {alignment}-byte aligned: {sample}",
        misaligned.len(),
        apk.display()
    )
}

/// List member names in central-directory order.
pub fn list_members(apk: &Path) -> Result<Vec<String>> {
    let archive = Archive::open(apk)?;
    Ok(archive
        .entries
        .iter()
        .map(|entry| entry.name.clone())
        .collect())
}

/// Read one member payload fully into memory.
pub fn read_member(apk: &Path, name: &str) -> Result<Vec<u8>> {
    let mut archive = Archive::open(apk)?;
    let index = archive
        .find(name)
        .ok_or_else(|| anyhow!("member {name:?} not found in {}", apk.display()))?;
    let entry = archive.entries[index].clone();
    let data_offset = archive.data_offset(&entry)?;
    archive.file.seek(SeekFrom::Start(data_offset))?;
    match entry.method {
        0 => {
            let mut payload = vec![0u8; usize_of(entry.comp_size, "compressed size")?];
            archive.file.read_exact(&mut payload)?;
            if entry.comp_size != entry.uncomp_size {
                bail!(
                    "stored member {name:?} has compressed size {} but uncompressed size {}",
                    entry.comp_size,
                    entry.uncomp_size
                );
            }
            Ok(payload)
        }
        8 => {
            let mut compressed = vec![0u8; usize_of(entry.comp_size, "compressed size")?];
            archive.file.read_exact(&mut compressed)?;
            let mut decoder = DeflateDecoder::new(&compressed[..]);
            let mut payload = Vec::with_capacity(
                usize_of(entry.uncomp_size.min(64 * 1024 * 1024), "uncompressed size")?,
            );
            decoder
                .read_to_end(&mut payload)
                .with_context(|| format!("inflate member {name:?}"))?;
            if payload.len() as u64 != entry.uncomp_size {
                bail!(
                    "member {name:?} inflated to {} bytes but the central directory says {}",
                    payload.len(),
                    entry.uncomp_size
                );
            }
            Ok(payload)
        }
        other => bail!("member {name:?} uses unsupported compression method {other}"),
    }
}

/// Verify that `apk` still contains `expected` (from a previous rewrite).
pub fn verify_members(apk: &Path, expected: &[MemberDigest]) -> Result<()> {
    let mut archive = Archive::open(apk)?;
    let mut index: HashMap<String, usize> = HashMap::with_capacity(archive.entries.len());
    for (position, entry) in archive.entries.iter().enumerate() {
        index.insert(entry.name.clone(), position);
    }
    let mut missing: Vec<&str> = Vec::new();
    for want in expected {
        let Some(&position) = index.get(want.name.as_str()) else {
            missing.push(want.name.as_str());
            continue;
        };
        let entry = archive.entries[position].clone();
        let digest = archive.stream_member(&entry, None)?;
        if digest.size != want.size {
            bail!(
                "member {:?}: uncompressed size {} does not match expected {}",
                want.name,
                digest.size,
                want.size
            );
        }
        if !digest.sha256.eq_ignore_ascii_case(&want.sha256) {
            bail!(
                "member {:?}: sha256 {} does not match expected {}",
                want.name,
                digest.sha256,
                want.sha256
            );
        }
    }
    if !missing.is_empty() {
        bail!(
            "{} expected member(s) missing from {}: {}",
            missing.len(),
            apk.display(),
            missing.iter().take(8).copied().collect::<Vec<_>>().join(", ")
        );
    }
    Ok(())
}

/// Lowercase hex sha256 of a whole file.
pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = BufReader::with_capacity(CHUNK_SIZE, File::open(path).with_context(|| {
        format!("open {} for hashing", path.display())
    })?);
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; CHUNK_SIZE];
    loop {
        let read = file
            .read(&mut buffer)
            .with_context(|| format!("read {}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

// ---------------------------------------------------------------------------
// Parsed representation of an existing archive
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Entry {
    version_made_by: u16,
    version_needed: u16,
    flags: u16,
    method: u16,
    mod_time: u16,
    mod_date: u16,
    crc32: u32,
    comp_size: u64,
    uncomp_size: u64,
    name: String,
    name_raw: Vec<u8>,
    comment: Vec<u8>,
    internal_attrs: u16,
    external_attrs: u32,
    local_offset: u64,
}

struct Archive {
    file: BufReader<File>,
    len: u64,
    comment: Vec<u8>,
    entries: Vec<Entry>,
}

impl Archive {
    fn open(path: &Path) -> Result<Self> {
        let file = File::open(path).with_context(|| format!("open zip archive {}", path.display()))?;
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
            bail!("{}: multi-disk zip archives are not supported", path.display());
        }
        if EOCD_LEN + comment_len > eocd.len() {
            bail!("{}: truncated end of central directory comment", path.display());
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
                bail!("{}: ZIP64 end of central directory locator missing", path.display());
            }
            let zip64_eocd_offset = u64_at(&locator, 8).unwrap();
            file.seek(SeekFrom::Start(zip64_eocd_offset))?;
            let mut record = [0u8; 56];
            file.read_exact(&mut record)?;
            if u32_at(&record, 0) != Some(ZIP64_EOCD_SIG) {
                bail!("{}: ZIP64 end of central directory record missing", path.display());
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
                bail!("{}: multi-disk member {name:?} is not supported", path.display());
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

        Ok(Self { file, len, comment, entries })
    }

    fn find(&self, name: &str) -> Option<usize> {
        self.entries.iter().position(|entry| entry.name == name)
    }

    /// Offset of the member payload in the file, via its local file header.
    ///
    /// The local header is authoritative: its name/extra lengths locate the
    /// payload, which is what parsers (and `zipalign`) use.
    fn data_offset(&mut self, entry: &Entry) -> Result<u64> {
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
            bail!("member {:?} is encrypted; encrypted APK members are not supported", entry.name);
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
    fn stream_member(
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
                *local_offset = u64_at(data, position)
                    .ok_or_else(|| anyhow!("ZIP64 extra field is missing the local header offset"))?;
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

// ---------------------------------------------------------------------------
// Streaming payload hashing
// ---------------------------------------------------------------------------

struct PayloadDigest {
    sha256: String,
    /// Uncompressed size.
    size: u64,
    crc32: u32,
}

struct PayloadHasher {
    hasher: Sha256,
    crc: Crc32Hasher,
    size: u64,
}

impl PayloadHasher {
    fn new() -> Self {
        Self {
            hasher: Sha256::new(),
            crc: Crc32Hasher::new(),
            size: 0,
        }
    }

    fn feed(&mut self, bytes: &[u8]) {
        self.hasher.update(bytes);
        self.crc.update(bytes);
        self.size += bytes.len() as u64;
    }

    fn finish(self) -> PayloadDigest {
        PayloadDigest {
            sha256: hex::encode(self.hasher.finalize()),
            size: self.size,
            crc32: self.crc.finalize(),
        }
    }
}

/// Read one member's compressed bytes, hash the uncompressed payload, and
/// optionally write the compressed bytes through to `out`.
///
/// Nothing is buffered beyond one chunk: stored members are hashed as-is while
/// deflated members are inflated incrementally by `flate2::Decompress` and
/// hashed on the fly.
fn stream_payload(
    file: &mut BufReader<File>,
    entry: &Entry,
    mut out: Option<&mut OutputZip>,
) -> Result<PayloadDigest> {
    let mut hasher = PayloadHasher::new();
    match entry.method {
        0 => {
            if entry.comp_size != entry.uncomp_size {
                bail!(
                    "stored member {:?} has compressed size {} but uncompressed size {}",
                    entry.name,
                    entry.comp_size,
                    entry.uncomp_size
                );
            }
            let mut remaining = entry.comp_size;
            let mut buffer = vec![0u8; CHUNK_SIZE];
            while remaining > 0 {
                let want = remaining.min(buffer.len() as u64) as usize;
                file.read_exact(&mut buffer[..want])
                    .with_context(|| format!("read stored member {:?}", entry.name))?;
                hasher.feed(&buffer[..want]);
                if let Some(out) = out.as_mut() {
                    out.write_bytes(&buffer[..want])?;
                }
                remaining -= want as u64;
            }
        }
        8 => inflate_stream(file, entry, &mut hasher, out.as_deref_mut())
            .with_context(|| format!("member {:?}", entry.name))?,
        other => bail!(
            "member {:?} uses unsupported compression method {other} (only stored and deflate are supported)",
            entry.name
        ),
    }
    Ok(hasher.finish())
}

/// Incrementally inflate one raw-deflate member: every compressed chunk read is
/// mirrored into `out` (when present) and the uncompressed bytes are fed to
/// `hasher`. Compressed input is consumed exactly once, streaming.
fn inflate_stream(
    file: &mut BufReader<File>,
    entry: &Entry,
    hasher: &mut PayloadHasher,
    mut out: Option<&mut OutputZip>,
) -> Result<()> {
    let mut decompressor = Decompress::new(false);
    let mut in_buffer = vec![0u8; CHUNK_SIZE];
    let mut out_buffer = vec![0u8; CHUNK_SIZE];
    let mut remaining = entry.comp_size;
    let mut ended = false;
    while remaining > 0 {
        let want = remaining.min(in_buffer.len() as u64) as usize;
        file.read_exact(&mut in_buffer[..want])?;
        if let Some(out) = out.as_mut() {
            out.write_bytes(&in_buffer[..want])?;
        }
        remaining -= want as u64;
        let mut consumed_total = 0usize;
        while consumed_total < want && !ended {
            let before_in = decompressor.total_in();
            let before_out = decompressor.total_out();
            let status = decompressor
                .decompress(
                    &in_buffer[consumed_total..want],
                    &mut out_buffer,
                    FlushDecompress::None,
                )
                .with_context(|| "inflate deflate stream")?;
            let consumed = (decompressor.total_in() - before_in) as usize;
            let produced = (decompressor.total_out() - before_out) as usize;
            hasher.feed(&out_buffer[..produced]);
            consumed_total += consumed;
            match status {
                Status::StreamEnd => ended = true,
                Status::Ok => {
                    if consumed == 0 && produced == 0 {
                        bail!("deflate decoder stalled");
                    }
                }
                Status::BufError => bail!("deflate decoder reported a buffer error"),
            }
        }
    }
    if !ended {
        // The stream did not report its end marker while consuming the input;
        // a final flush with no input must. (A truncated stream reports Ok.)
        loop {
            let before_out = decompressor.total_out();
            let status = decompressor
                .decompress(&[], &mut out_buffer, FlushDecompress::Finish)
                .with_context(|| "finish deflate stream")?;
            let produced = (decompressor.total_out() - before_out) as usize;
            hasher.feed(&out_buffer[..produced]);
            match status {
                Status::StreamEnd => {
                    ended = true;
                    break;
                }
                Status::Ok if produced > 0 => continue,
                _ => break,
            }
        }
    }
    if !ended {
        bail!("deflate stream is truncated");
    }
    Ok(())
}

/// Copy `size` already-compressed bytes from `file` into `out` verbatim.
fn copy_raw(
    file: &mut BufReader<File>,
    offset: u64,
    size: u64,
    out: &mut OutputZip,
) -> Result<()> {
    file.seek(SeekFrom::Start(offset))?;
    let mut remaining = size;
    let mut buffer = vec![0u8; CHUNK_SIZE];
    while remaining > 0 {
        let want = remaining.min(buffer.len() as u64) as usize;
        file.read_exact(&mut buffer[..want])?;
        out.write_bytes(&buffer[..want])?;
        remaining -= want as u64;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Writing a new archive
// ---------------------------------------------------------------------------

/// Everything the writer needs to emit a local header and a central directory
/// record for one member.
#[derive(Debug, Clone)]
struct EntryMeta {
    name: Vec<u8>,
    comment: Vec<u8>,
    flags: u16,
    method: u16,
    mod_time: u16,
    mod_date: u16,
    version_made_by: u16,
    version_needed: u16,
    crc32: u32,
    comp_size: u64,
    uncomp_size: u64,
    internal_attrs: u16,
    external_attrs: u32,
}

impl EntryMeta {
    fn from_entry(entry: &Entry) -> Self {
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

struct OutputZip {
    out: BufWriter<File>,
    pos: u64,
    records: Vec<CdRecord>,
}

impl OutputZip {
    fn create(path: &Path) -> Result<Self> {
        let file = File::create(path).with_context(|| format!("create {}", path.display()))?;
        Ok(Self {
            out: BufWriter::with_capacity(CHUNK_SIZE, file),
            pos: 0,
            records: Vec::new(),
        })
    }

    fn write_bytes(&mut self, bytes: &[u8]) -> Result<()> {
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
    fn write_local_header(&mut self, meta: &EntryMeta, align: Option<u32>) -> Result<u64> {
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
            bail!("member {:?}: extra field would exceed 65535 bytes", String::from_utf8_lossy(&meta.name));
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
        self.write_u32(if comp_sentinel { u32::MAX } else { meta.comp_size as u32 })?;
        self.write_u32(if uncomp_sentinel { u32::MAX } else { meta.uncomp_size as u32 })?;
        self.write_u16(meta.name.len() as u16)?;
        self.write_u16(extra.len() as u16)?;
        self.write_u16(meta.comment.len() as u16)?;
        self.write_u16(0)?; // disk number start
        self.write_u16(meta.internal_attrs)?;
        self.write_u32(meta.external_attrs)?;
        self.write_u32(if offset_sentinel { u32::MAX } else { record.local_offset as u32 })?;
        self.write_bytes(&meta.name)?;
        self.write_bytes(&extra)?;
        self.write_bytes(&meta.comment)?;
        Ok(())
    }

    /// Emit the central directory and end-of-central-directory records.
    fn finish(&mut self, archive_comment: &[u8]) -> Result<()> {
        if archive_comment.len() > u16::MAX as usize {
            bail!("archive comment is too long ({} bytes)", archive_comment.len());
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

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

/// Drop rules for the previous (invalidated) APK signature.
///
/// `build.py` removes the JAR manifest and the signature block files; other
/// `META-INF/` content (licenses, installer scripts) is kept untouched.
fn is_signature_member(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper == "META-INF/MANIFEST.MF"
        || (upper.starts_with("META-INF/")
            && [".SF", ".RSA", ".DSA", ".EC"]
                .iter()
                .any(|suffix| upper.ends_with(suffix)))
}

fn encode_payload(method: u16, payload: &[u8]) -> Result<(Vec<u8>, u32)> {
    let mut crc = Crc32Hasher::new();
    crc.update(payload);
    let crc32 = crc.finalize();
    let encoded = match method {
        0 => payload.to_vec(),
        8 => deflate_to_vec(payload)?,
        other => bail!(
            "cannot write a member using unsupported compression method {other} (only stored and deflate are supported)"
        ),
    };
    Ok((encoded, crc32))
}

fn deflate_to_vec(payload: &[u8]) -> Result<Vec<u8>> {
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(payload)?;
    Ok(encoder.finish()?)
}

fn sha256_hex(payload: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(payload);
    hex::encode(hasher.finalize())
}

/// Write `dst` through a sibling temporary file so a failed build never leaves
/// a half-written APK at the destination path.
fn write_atomically<T>(dst: &Path, write: impl FnOnce(&Path) -> Result<T>) -> Result<T> {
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
            fs::rename(&temp, dst).with_context(|| {
                format!("rename {} to {}", temp.display(), dst.display())
            })?;
            Ok(value)
        }
        Err(err) => {
            let _ = fs::remove_file(&temp);
            Err(err)
        }
    }
}

fn usize_of(value: u64, what: &str) -> Result<usize> {
    usize::try_from(value).map_err(|_| anyhow!("{what} {value} does not fit into usize"))
}

fn u16_at(buffer: &[u8], offset: usize) -> Option<u16> {
    buffer
        .get(offset..offset + 2)
        .map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn u32_at(buffer: &[u8], offset: usize) -> Option<u32> {
    buffer
        .get(offset..offset + 4)
        .map(|bytes| u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn u64_at(buffer: &[u8], offset: usize) -> Option<u64> {
    buffer.get(offset..offset + 8).map(|bytes| {
        u64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ])
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

    /// A uniquely named file under the system temp directory, deleted on drop.
    struct TempFile {
        path: PathBuf,
    }

    impl TempFile {
        fn new(tag: &str) -> Self {
            let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::SeqCst);
            let path = std::env::temp_dir().join(format!(
                "apk-build-zip-{}-{}-{sequence}.apk",
                std::process::id(),
                tag
            ));
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }

        fn write(&self, bytes: &[u8]) {
            std::fs::write(&self.path, bytes).expect("write temp fixture");
        }

        fn bytes(&self) -> Vec<u8> {
            std::fs::read(&self.path).expect("read temp fixture")
        }
    }

    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }

    fn push_u16(buffer: &mut Vec<u8>, value: u16) {
        buffer.extend_from_slice(&value.to_le_bytes());
    }

    fn push_u32(buffer: &mut Vec<u8>, value: u32) {
        buffer.extend_from_slice(&value.to_le_bytes());
    }

    fn push_u64(buffer: &mut Vec<u8>, value: u64) {
        buffer.extend_from_slice(&value.to_le_bytes());
    }

    fn crc32_of(bytes: &[u8]) -> u32 {
        let mut hasher = Crc32Hasher::new();
        hasher.update(bytes);
        hasher.finalize()
    }

    /// Build a minimal, deterministic zip without extra fields or descriptors.
    /// The tuple is `(name, payload, deflate)`.
    fn raw_zip(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, payload, deflate) in entries {
            let method = if *deflate { 8u16 } else { 0u16 };
            let encoded = if *deflate {
                deflate_to_vec(payload).unwrap()
            } else {
                (*payload).to_vec()
            };
            let crc32 = crc32_of(payload);
            let local_offset = out.len() as u64;

            push_u32(&mut out, LOCAL_HEADER_SIG);
            push_u16(&mut out, if *deflate { 20 } else { 10 });
            push_u16(&mut out, 0);
            push_u16(&mut out, method);
            push_u16(&mut out, 0);
            push_u16(&mut out, DEFAULT_MOD_DATE);
            push_u32(&mut out, crc32);
            push_u32(&mut out, encoded.len() as u32);
            push_u32(&mut out, payload.len() as u32);
            push_u16(&mut out, name.len() as u16);
            push_u16(&mut out, 0);
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&encoded);

            push_u32(&mut central, CENTRAL_HEADER_SIG);
            push_u16(&mut central, DEFAULT_VERSION_MADE_BY);
            push_u16(&mut central, if *deflate { 20 } else { 10 });
            push_u16(&mut central, 0);
            push_u16(&mut central, method);
            push_u16(&mut central, 0);
            push_u16(&mut central, DEFAULT_MOD_DATE);
            push_u32(&mut central, crc32);
            push_u32(&mut central, encoded.len() as u32);
            push_u32(&mut central, payload.len() as u32);
            push_u16(&mut central, name.len() as u16);
            push_u16(&mut central, 0);
            push_u16(&mut central, 0);
            push_u16(&mut central, 0);
            push_u16(&mut central, 0);
            push_u32(&mut central, 0);
            push_u32(&mut central, local_offset as u32);
            central.extend_from_slice(name.as_bytes());
        }
        let count = entries.len() as u16;
        let cd_offset = out.len() as u32;
        let cd_size = central.len() as u32;
        out.extend_from_slice(&central);

        push_u32(&mut out, EOCD_SIG);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u16(&mut out, count);
        push_u16(&mut out, count);
        push_u32(&mut out, cd_size);
        push_u32(&mut out, cd_offset);
        push_u16(&mut out, 0);
        out
    }

    /// Build a single-deflated-member zip whose local header uses a data
    /// descriptor (flag bit 3) instead of sizes, like many real-world writers.
    fn raw_zip_with_data_descriptor(name: &str, payload: &[u8]) -> Vec<u8> {
        let encoded = deflate_to_vec(payload).unwrap();
        let crc32 = crc32_of(payload);
        let mut out = Vec::new();

        push_u32(&mut out, LOCAL_HEADER_SIG);
        push_u16(&mut out, 20);
        push_u16(&mut out, FLAG_DATA_DESCRIPTOR);
        push_u16(&mut out, 8);
        push_u16(&mut out, 0);
        push_u16(&mut out, DEFAULT_MOD_DATE);
        push_u32(&mut out, 0);
        push_u32(&mut out, 0);
        push_u32(&mut out, 0);
        push_u16(&mut out, name.len() as u16);
        push_u16(&mut out, 0);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&encoded);
        push_u32(&mut out, crc32);
        push_u32(&mut out, encoded.len() as u32);
        push_u32(&mut out, payload.len() as u32);

        let cd_offset = out.len() as u32;
        let mut central = Vec::new();
        push_u32(&mut central, CENTRAL_HEADER_SIG);
        push_u16(&mut central, DEFAULT_VERSION_MADE_BY);
        push_u16(&mut central, 20);
        push_u16(&mut central, FLAG_DATA_DESCRIPTOR);
        push_u16(&mut central, 8);
        push_u16(&mut central, 0);
        push_u16(&mut central, DEFAULT_MOD_DATE);
        push_u32(&mut central, crc32);
        push_u32(&mut central, encoded.len() as u32);
        push_u32(&mut central, payload.len() as u32);
        push_u16(&mut central, name.len() as u16);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u32(&mut central, 0);
        push_u32(&mut central, 0);
        central.extend_from_slice(name.as_bytes());
        let cd_size = central.len() as u32;
        out.extend_from_slice(&central);

        push_u32(&mut out, EOCD_SIG);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u16(&mut out, 1);
        push_u16(&mut out, 1);
        push_u32(&mut out, cd_size);
        push_u32(&mut out, cd_offset);
        push_u16(&mut out, 0);
        out
    }

    /// Build a zip whose sizes and central-directory offset use ZIP64 records,
    /// including the ZIP64 end-of-central-directory record and locator.
    fn zip64_stored_zip() -> Vec<u8> {
        let name = b"hello.txt";
        let payload = b"hi there";
        let crc32 = crc32_of(payload);
        let mut extra = Vec::new();
        extra.extend_from_slice(&ZIP64_EXTRA_ID.to_le_bytes());
        extra.extend_from_slice(&16u16.to_le_bytes());
        extra.extend_from_slice(&(payload.len() as u64).to_le_bytes());
        extra.extend_from_slice(&(payload.len() as u64).to_le_bytes());

        let mut out = Vec::new();
        push_u32(&mut out, LOCAL_HEADER_SIG);
        push_u16(&mut out, 45);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u16(&mut out, DEFAULT_MOD_DATE);
        push_u32(&mut out, crc32);
        push_u32(&mut out, u32::MAX);
        push_u32(&mut out, u32::MAX);
        push_u16(&mut out, name.len() as u16);
        push_u16(&mut out, extra.len() as u16);
        out.extend_from_slice(name);
        out.extend_from_slice(&extra);
        out.extend_from_slice(payload);

        let cd_offset = out.len() as u64;
        let mut central = Vec::new();
        push_u32(&mut central, CENTRAL_HEADER_SIG);
        push_u16(&mut central, DEFAULT_VERSION_MADE_BY);
        push_u16(&mut central, 45);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, DEFAULT_MOD_DATE);
        push_u32(&mut central, crc32);
        push_u32(&mut central, u32::MAX);
        push_u32(&mut central, u32::MAX);
        push_u16(&mut central, name.len() as u16);
        push_u16(&mut central, extra.len() as u16);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u16(&mut central, 0);
        push_u32(&mut central, 0);
        push_u32(&mut central, 0);
        central.extend_from_slice(name);
        central.extend_from_slice(&extra);
        let cd_size = central.len() as u64;
        out.extend_from_slice(&central);

        let zip64_eocd_offset = out.len() as u64;
        push_u32(&mut out, ZIP64_EOCD_SIG);
        push_u64(&mut out, 44);
        push_u16(&mut out, DEFAULT_VERSION_MADE_BY);
        push_u16(&mut out, 45);
        push_u32(&mut out, 0);
        push_u32(&mut out, 0);
        push_u64(&mut out, 1);
        push_u64(&mut out, 1);
        push_u64(&mut out, cd_size);
        push_u64(&mut out, cd_offset);

        push_u32(&mut out, ZIP64_EOCD_LOCATOR_SIG);
        push_u32(&mut out, 0);
        push_u64(&mut out, zip64_eocd_offset);
        push_u32(&mut out, 1);

        push_u32(&mut out, EOCD_SIG);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u16(&mut out, u16::MAX);
        push_u16(&mut out, u16::MAX);
        push_u32(&mut out, u32::MAX);
        push_u32(&mut out, u32::MAX);
        push_u16(&mut out, 0);
        out
    }

    fn digest_of(name: &str, payload: &[u8], stored: bool) -> MemberDigest {
        MemberDigest {
            name: name.to_string(),
            sha256: sha256_hex(payload),
            size: payload.len() as u64,
            stored,
        }
    }

    #[test]
    fn sha256_file_matches_known_vectors() {
        let empty = TempFile::new("sha-empty");
        empty.write(b"");
        assert_eq!(
            sha256_file(empty.path()).unwrap(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );

        let abc = TempFile::new("sha-abc");
        abc.write(b"abc");
        assert_eq!(
            sha256_file(abc.path()).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        // Larger than one read chunk, to exercise the streaming loop.
        let payload = vec![0x61u8; CHUNK_SIZE * 2 + 17];
        let large = TempFile::new("sha-large");
        large.write(&payload);
        assert_eq!(sha256_file(large.path()).unwrap(), sha256_hex(&payload));
    }

    #[test]
    fn rewrite_copies_replaces_drops_and_appends() {
        let source_payloads: Vec<(&str, &[u8], bool)> = vec![
            ("AndroidManifest.xml", b"old-manifest-payload", true),
            ("assets/data.bin", &[0u8; 1024], false),
            ("META-INF/MANIFEST.MF", b"Manifest-Version: 1.0\r\n\r\n", false),
            ("META-INF/CERT.SF", b"Signature-Version: 1.0\r\n\r\n", false),
            ("META-INF/CERT.RSA", b"not-really-a-certificate", false),
            (
                "META-INF/com/google/android/updater-script",
                b"keep this member",
                false,
            ),
            ("classes.dex", b"\x64\x65\x78\x0a\x30\x33\x35\x00", true),
        ];
        let source = TempFile::new("rewrite-src");
        source.write(&raw_zip(&source_payloads));

        let new_manifest = b"NEW MANIFEST - deliberately a different length".to_vec();
        let stored_payload = b"stored test payload".to_vec();
        let deflated_payload = b"deflated test payload".to_vec();

        let mut replacements = BTreeMap::new();
        replacements.insert("AndroidManifest.xml".to_string(), new_manifest.clone());

        let spec = RewriteSpec {
            drop_signatures: true,
            replacements,
            additions: vec![
                AddEntry::Stored {
                    name: "assets/test.bin".to_string(),
                    data: stored_payload.clone(),
                },
                AddEntry::Deflated {
                    name: "assets/test.txt".to_string(),
                    data: deflated_payload.clone(),
                },
            ],
        };

        let output = TempFile::new("rewrite-out");
        let digests = rewrite(source.path(), output.path(), &spec).unwrap();

        let expected = vec![
            "AndroidManifest.xml",
            "assets/data.bin",
            "META-INF/com/google/android/updater-script",
            "classes.dex",
            "assets/test.bin",
            "assets/test.txt",
        ];
        let names: Vec<&str> = digests.iter().map(|digest| digest.name.as_str()).collect();
        assert_eq!(names, expected);
        assert_eq!(list_members(output.path()).unwrap(), expected);

        // Signature members are gone, unrelated META-INF members survive.
        let listed = list_members(output.path()).unwrap();
        assert!(!listed.iter().any(|name| name == "META-INF/MANIFEST.MF"));
        assert!(!listed.iter().any(|name| name == "META-INF/CERT.SF"));
        assert!(!listed.iter().any(|name| name == "META-INF/CERT.RSA"));

        assert_eq!(
            read_member(output.path(), "AndroidManifest.xml").unwrap(),
            new_manifest
        );
        assert_eq!(read_member(output.path(), "assets/data.bin").unwrap(), vec![0u8; 1024]);
        assert_eq!(
            read_member(output.path(), "META-INF/com/google/android/updater-script").unwrap(),
            b"keep this member"
        );
        assert_eq!(
            read_member(output.path(), "classes.dex").unwrap(),
            b"\x64\x65\x78\x0a\x30\x33\x35\x00"
        );
        assert_eq!(
            read_member(output.path(), "assets/test.bin").unwrap(),
            stored_payload
        );
        assert_eq!(
            read_member(output.path(), "assets/test.txt").unwrap(),
            deflated_payload
        );

        let stored_flags: Vec<(&str, bool)> = digests
            .iter()
            .map(|digest| (digest.name.as_str(), digest.stored))
            .collect();
        assert_eq!(
            stored_flags,
            vec![
                ("AndroidManifest.xml", false),
                ("assets/data.bin", true),
                ("META-INF/com/google/android/updater-script", true),
                ("classes.dex", false),
                ("assets/test.bin", true),
                ("assets/test.txt", false),
            ]
        );
        assert_eq!(
            digests[0].sha256,
            sha256_hex(b"NEW MANIFEST - deliberately a different length")
        );
        assert_eq!(digests[4].size, stored_payload.len() as u64);
        assert_eq!(digests[5].size, deflated_payload.len() as u64);

        verify_members(output.path(), &digests).unwrap();

        // Independent check with the `zip` crate, which is not used by this
        // module: a member written with method 0 must be readable as Stored.
        let mut archive = ::zip::ZipArchive::new(File::open(output.path()).unwrap()).unwrap();
        assert_eq!(archive.len(), 6);
        {
            let mut entry = archive.by_name("assets/test.bin").unwrap();
            assert_eq!(entry.compression(), ::zip::CompressionMethod::Stored);
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            assert_eq!(bytes, stored_payload);
        }
        {
            let mut entry = archive.by_name("assets/test.txt").unwrap();
            assert_eq!(entry.compression(), ::zip::CompressionMethod::Deflated);
            let mut text = String::new();
            entry.read_to_string(&mut text).unwrap();
            assert_eq!(text, "deflated test payload");
        }
        {
            let mut entry = archive.by_name("classes.dex").unwrap();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            assert_eq!(bytes, b"\x64\x65\x78\x0a\x30\x33\x35\x00");
        }
    }

    #[test]
    fn rewrite_with_empty_spec_preserves_payloads_and_order() {
        let payloads: Vec<(&str, &[u8], bool)> = vec![
            ("alpha.txt", b"alpha payload", false),
            ("beta.bin", &[1u8, 2, 3, 4, 5], true),
            ("gamma.dat", &[7u8; 5000], false),
        ];
        let source = TempFile::new("empty-spec-src");
        source.write(&raw_zip(&payloads));
        let output = TempFile::new("empty-spec-out");
        let digests = rewrite(source.path(), output.path(), &RewriteSpec::default()).unwrap();

        let expected: Vec<&str> = payloads.iter().map(|(name, _, _)| *name).collect();
        let names: Vec<&str> = digests.iter().map(|digest| digest.name.as_str()).collect();
        assert_eq!(names, expected);
        assert_eq!(digests.len(), payloads.len());
        for (name, payload, _) in &payloads {
            assert_eq!(read_member(output.path(), name).unwrap(), *payload);
        }
        verify_members(output.path(), &digests).unwrap();
    }

    #[test]
    fn rewrite_rejects_missing_replacement() {
        let source = TempFile::new("missing-replacement-src");
        source.write(&raw_zip(&[("a.txt", b"a", false)]));
        let output = TempFile::new("missing-replacement-out");

        let mut replacements = BTreeMap::new();
        replacements.insert("does-not-exist.txt".to_string(), b"payload".to_vec());
        let spec = RewriteSpec {
            drop_signatures: false,
            replacements,
            additions: Vec::new(),
        };
        let error = rewrite(source.path(), output.path(), &spec).unwrap_err();
        assert!(
            error.to_string().contains("does not exist"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn rewrite_rejects_replacement_of_dropped_signature_member() {
        let source = TempFile::new("dropped-replacement-src");
        source.write(&raw_zip(&[("META-INF/MANIFEST.MF", b"Manifest-Version: 1.0\r\n", false)]));
        let output = TempFile::new("dropped-replacement-out");

        let mut replacements = BTreeMap::new();
        replacements.insert(
            "META-INF/MANIFEST.MF".to_string(),
            b"Manifest-Version: 1.0\r\n".to_vec(),
        );
        let spec = RewriteSpec {
            drop_signatures: true,
            replacements,
            additions: Vec::new(),
        };
        let error = rewrite(source.path(), output.path(), &spec).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("would be removed by drop_signatures"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn rewrite_rejects_addition_colliding_with_source_member() {
        let source = TempFile::new("collision-src");
        source.write(&raw_zip(&[("assets/keep.txt", b"keep", false)]));
        let output = TempFile::new("collision-out");

        let spec = RewriteSpec {
            drop_signatures: false,
            replacements: BTreeMap::new(),
            additions: vec![AddEntry::Stored {
                name: "assets/keep.txt".to_string(),
                data: b"clobber".to_vec(),
            }],
        };
        let error = rewrite(source.path(), output.path(), &spec).unwrap_err();
        assert!(
            error.to_string().contains("collides with an existing member"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn rewrite_rejects_duplicate_additions() {
        let source = TempFile::new("duplicate-additions-src");
        source.write(&raw_zip(&[("a.txt", b"a", false)]));
        let output = TempFile::new("duplicate-additions-out");

        let spec = RewriteSpec {
            drop_signatures: false,
            replacements: BTreeMap::new(),
            additions: vec![
                AddEntry::Deflated {
                    name: "dup.txt".to_string(),
                    data: b"first".to_vec(),
                },
                AddEntry::Stored {
                    name: "dup.txt".to_string(),
                    data: b"second".to_vec(),
                },
            ],
        };
        let error = rewrite(source.path(), output.path(), &spec).unwrap_err();
        assert!(
            error.to_string().contains("duplicate addition"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn read_member_reports_unknown_members() {
        let archive = TempFile::new("read-missing");
        archive.write(&raw_zip(&[("only.txt", b"payload", false)]));
        let error = read_member(archive.path(), "other.txt").unwrap_err();
        assert!(
            error.to_string().contains("not found"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn verify_members_detects_tampering_and_missing_members() {
        let good = TempFile::new("verify-good");
        good.write(&raw_zip(&[("assets/payload.bin", b"original payload", false)]));
        let digests = vec![digest_of("assets/payload.bin", b"original payload", true)];
        verify_members(good.path(), &digests).unwrap();

        let tampered = TempFile::new("verify-tampered");
        tampered.write(&raw_zip(&[
            ("assets/payload.bin", b"tampered payload", false),
        ]));
        let error = verify_members(tampered.path(), &digests).unwrap_err();
        assert!(error.to_string().contains("sha256"), "unexpected error: {error}");

        let wrong_size = TempFile::new("verify-wrong-size");
        wrong_size.write(&raw_zip(&[("assets/payload.bin", b"short", false)]));
        let error = verify_members(wrong_size.path(), &digests).unwrap_err();
        assert!(
            error.to_string().contains("uncompressed size"),
            "unexpected error: {error}"
        );

        let missing = vec![digest_of("assets/absent.bin", b"x", true)];
        let error = verify_members(good.path(), &missing).unwrap_err();
        assert!(
            error.to_string().contains("missing from"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn align_writes_aligned_data_offsets_and_preserves_payloads() {
        let payloads: Vec<(&str, &[u8], bool)> = vec![
            ("x", b"payload of entry x", false),
            ("deflated.txt", b"hello deflate world, hello deflate world", true),
            ("stored.bin", &[9u8; 777], false),
        ];
        let source = TempFile::new("align-src");
        source.write(&raw_zip(&payloads));
        // A hand-built zip starts its first payload at 30 + name length, so it
        // must not pass the alignment check.
        assert!(check_alignment(source.path(), 4).is_err());

        let aligned = TempFile::new("align-out");
        align(source.path(), aligned.path(), 4).unwrap();
        check_alignment(aligned.path(), 4).unwrap();

        // Verify data offsets by parsing the local headers directly, exactly
        // like `zipalign -c` does.
        let mut archive = Archive::open(aligned.path()).unwrap();
        assert_eq!(archive.entries.len(), payloads.len());
        for index in 0..archive.entries.len() {
            let entry = archive.entries[index].clone();
            let offset = archive.data_offset(&entry).unwrap();
            assert_eq!(
                offset % 4,
                0,
                "member {:?} data starts at unaligned offset {offset}",
                entry.name
            );
        }

        for (name, payload, _) in &payloads {
            assert_eq!(read_member(aligned.path(), name).unwrap(), *payload);
        }

        // Independent reader agrees the aligned archive is still valid.
        let mut archive = ::zip::ZipArchive::new(File::open(aligned.path()).unwrap()).unwrap();
        let mut entry = archive.by_name("deflated.txt").unwrap();
        let mut text = String::new();
        entry.read_to_string(&mut text).unwrap();
        assert_eq!(text, "hello deflate world, hello deflate world");

        // `align` is a second pass and must not need a prior rewrite; a second
        // alignment of already aligned output is a no-op payload-wise.
        let realigned = TempFile::new("align-out-again");
        align(aligned.path(), realigned.path(), 4).unwrap();
        check_alignment(realigned.path(), 4).unwrap();
        assert_eq!(
            read_member(realigned.path(), "stored.bin").unwrap(),
            vec![9u8; 777]
        );
    }

    #[test]
    fn alignment_rejects_zero() {
        let archive = TempFile::new("align-zero");
        archive.write(&raw_zip(&[("a.txt", b"a", false)]));
        assert!(align(archive.path(), archive.path(), 0).is_err());
        assert!(check_alignment(archive.path(), 0).is_err());
    }

    #[test]
    fn signature_member_classification() {
        for name in [
            "META-INF/MANIFEST.MF",
            "META-INF/CERT.SF",
            "META-INF/CERT.RSA",
            "META-INF/CERT.DSA",
            "META-INF/CERT.EC",
            "meta-inf/cert.sf",
        ] {
            assert!(is_signature_member(name), "{name} should be a signature member");
        }
        for name in [
            "META-INF/com/google/android/updater-script",
            "META-INF/services/foo",
            "assets/META-INF/MANIFEST.MF",
            "META-INF/MANIFEST.MFx",
        ] {
            assert!(
                !is_signature_member(name),
                "{name} should not be a signature member"
            );
        }
    }

    #[test]
    fn rewrite_handles_source_data_descriptors() {
        let source = TempFile::new("descriptor-src");
        source.write(&raw_zip_with_data_descriptor(
            "descriptor.txt",
            b"descriptor data",
        ));
        let output = TempFile::new("descriptor-out");
        let digests = rewrite(source.path(), output.path(), &RewriteSpec::default()).unwrap();
        assert_eq!(digests, vec![digest_of("descriptor.txt", b"descriptor data", false)]);
        assert_eq!(
            read_member(output.path(), "descriptor.txt").unwrap(),
            b"descriptor data"
        );
        verify_members(output.path(), &digests).unwrap();

        // The rewritten member must not advertise a data descriptor anymore.
        let bytes = output.bytes();
        let flags = u16::from_le_bytes([bytes[6], bytes[7]]);
        assert_eq!(flags & FLAG_DATA_DESCRIPTOR, 0);
    }

    #[test]
    fn zip64_central_directory_is_parsed() {
        let archive = TempFile::new("zip64-parse");
        archive.write(&zip64_stored_zip());
        assert_eq!(list_members(archive.path()).unwrap(), vec!["hello.txt"]);
        assert_eq!(
            read_member(archive.path(), "hello.txt").unwrap(),
            b"hi there"
        );
        verify_members(
            archive.path(),
            &[digest_of("hello.txt", b"hi there", true)],
        )
        .unwrap();
    }

    #[test]
    fn zip64_local_extra_is_written_for_large_members() {
        let archive = TempFile::new("zip64-write");
        {
            let mut out = OutputZip::create(archive.path()).unwrap();
            let meta = EntryMeta {
                name: b"big.bin".to_vec(),
                comment: Vec::new(),
                flags: 0,
                method: 0,
                mod_time: 0,
                mod_date: DEFAULT_MOD_DATE,
                version_made_by: DEFAULT_VERSION_MADE_BY,
                version_needed: 10,
                crc32: 0,
                comp_size: 5 * 1024 * 1024 * 1024,
                uncomp_size: 5 * 1024 * 1024 * 1024,
                internal_attrs: 0,
                external_attrs: 0,
            };
            out.write_local_header(&meta, None).unwrap();
            out.finish(b"zip64 test comment").unwrap();
        }

        let parsed = Archive::open(archive.path()).unwrap();
        assert_eq!(parsed.comment, b"zip64 test comment");
        assert_eq!(parsed.entries.len(), 1);
        assert_eq!(parsed.entries[0].name, "big.bin");
        assert_eq!(parsed.entries[0].comp_size, 5 * 1024 * 1024 * 1024);
        assert_eq!(parsed.entries[0].uncomp_size, 5 * 1024 * 1024 * 1024);

        // The local header must carry a ZIP64 extra field (id 0x0001, len 16).
        let bytes = archive.bytes();
        let name_len = u16::from_le_bytes([bytes[26], bytes[27]]) as usize;
        let extra_len = u16::from_le_bytes([bytes[28], bytes[29]]) as usize;
        assert_eq!(name_len, 7);
        assert_eq!(extra_len, 20);
        let extra_start = 30 + name_len;
        assert_eq!(
            &bytes[extra_start..extra_start + 4],
            &[0x01, 0x00, 0x10, 0x00]
        );
    }
}
