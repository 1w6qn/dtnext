//! Copy compressed payloads verbatim. Alignment may change local headers and offsets only.

mod members;
mod payload;
mod reader;
mod writer;

pub use members::{check_alignment, list_members, read_member, sha256_file, verify_members};
use payload::{copy_raw, encode_payload, sha256_hex};
use reader::Archive;
use writer::{EntryMeta, OutputZip, write_atomically};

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddEntry {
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

#[derive(Debug, Default, Clone)]
pub struct RewriteSpec {
    pub drop_signatures: bool,
    pub replacements: BTreeMap<String, Vec<u8>>,
    pub additions: Vec<AddEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberDigest {
    pub name: String,
    pub sha256: String,
    pub size: u64,
    pub stored: bool,
}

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
            copy_raw(&mut archive.file, data_offset, entry.comp_size, &mut out)?;
        }
        out.finish(&archive_comment)
    })
}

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
